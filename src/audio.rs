//! Pure-Rust self-contained audio playback engine for Vice Deck (`gta6_radio.dll`).
//!
//! - Decodes local MP3 / WAV / OGG / FLAC / M4A / AAC files AND live HTTPS MP3/AAC internet
//!   radio streams using `symphonia` (zero external binaries, no mpv/ffmpeg required).
//! - Streams HTTP/HTTPS live radio via native Windows `wininet.dll` with full redirect support
//!   and Shoutcast/Icecast `Icy-MetaData` stripping + live `StreamTitle` extraction.
//! - Outputs 48 kHz 16-bit stereo PCM via `winmm.dll` (`waveOut`) using a 6-buffer ring
//!   (zero COM conflicts, rock-solid on both native Windows 10/11 and Wine/Proton).
//! - Feeds real-time 16-band VU / equalizer bars and track position back to the car-radio UI.

use core::ptr::{null, null_mut};
use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::winapi::{
    to_wide, waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
    waveOutWrite, HttpQueryInfoW, InternetCloseHandle, InternetOpenUrlW, InternetOpenW,
    InternetReadFile, InternetSetOptionW, CALLBACK_NULL, DWORD, HINTERNET, HTTP_QUERY_CONTENT_TYPE,
    HTTP_QUERY_CUSTOM, HWAVEOUT, INTERNET_FLAG_IGNORE_CERT_CN_INVALID,
    INTERNET_FLAG_IGNORE_CERT_DATE_INVALID, INTERNET_FLAG_NO_CACHE_WRITE, INTERNET_FLAG_NO_UI,
    INTERNET_FLAG_PRAGMA_NOCACHE, INTERNET_FLAG_RELOAD, INTERNET_OPEN_TYPE_PRECONFIG,
    INTERNET_OPTION_CONNECT_TIMEOUT, INTERNET_OPTION_RECEIVE_TIMEOUT, MMSYSERR_NOERROR,
    WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER, WHDR_DONE,
};

pub const OUT_RATE: u32 = 48_000;
const OUT_CHANNELS: usize = 2;
const RING_BUFFERS: usize = 6;
const BUF_FRAMES: usize = 2048; // ~42.6 ms per buffer (~256 ms total smooth ring)
const BUF_SAMPLES: usize = BUF_FRAMES * OUT_CHANNELS;

#[derive(Clone, Debug)]
pub enum AudioCommand {
    PlayFile {
        path: PathBuf,
        generation: u64,
    },
    PlayStream {
        url: String,
        generation: u64,
    },
    Stop {
        generation: u64,
    },
}

#[derive(Clone, Debug, Default)]
pub struct AudioTelemetry {
    pub is_buffering: bool,
    pub is_playing: bool,
    pub stream_title: String,
    pub last_error: String,
    pub pos_secs: u32,
    pub dur_secs: u32,
    pub eq_bars: [u8; 16], // 0..100 amplitude per bar
    pub finished_gen: u64, // incremented when a local file finishes naturally
}

pub struct AudioEngine {
    tx: mpsc::Sender<AudioCommand>,
    generation: Arc<AtomicU64>,
    volume: Arc<AtomicU8>,     // 0..=100
    paused: Arc<AtomicBool>,   // user pause
    gated_off: Arc<AtomicBool>, // car/earbuds gate pause
    telemetry: Arc<Mutex<AudioTelemetry>>,
}

impl AudioEngine {
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel::<AudioCommand>();
        let generation = Arc::new(AtomicU64::new(0));
        let volume = Arc::new(AtomicU8::new(75));
        let paused = Arc::new(AtomicBool::new(false));
        let gated_off = Arc::new(AtomicBool::new(false));
        let telemetry = Arc::new(Mutex::new(AudioTelemetry::default()));

        let gen_bg = Arc::clone(&generation);
        let vol_bg = Arc::clone(&volume);
        let pause_bg = Arc::clone(&paused);
        let gate_bg = Arc::clone(&gated_off);
        let tel_bg = Arc::clone(&telemetry);

        let _ = thread::Builder::new()
            .name("gta6-radio-audio".to_string())
            .spawn(move || {
                audio_worker(rx, gen_bg, vol_bg, pause_bg, gate_bg, tel_bg);
            });

        Self {
            tx,
            generation,
            volume,
            paused,
            gated_off,
            telemetry,
        }
    }

    pub fn play_file(&self, path: PathBuf) -> u64 {
        let g = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(AudioCommand::PlayFile { path, generation: g });
        g
    }

    pub fn play_stream(&self, url: String) -> u64 {
        let g = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(AudioCommand::PlayStream { url, generation: g });
        g
    }

    pub fn stop(&self) -> u64 {
        let g = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(AudioCommand::Stop { generation: g });
        g
    }

    pub fn set_volume(&self, vol: u8) {
        self.volume.store(vol.min(100), Ordering::Relaxed);
    }

    pub fn set_paused(&self, p: bool) {
        self.paused.store(p, Ordering::Relaxed);
    }

    pub fn set_gated_off(&self, gated: bool) {
        self.gated_off.store(gated, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> AudioTelemetry {
        self.telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------
// Win32 waveOut 6-buffer stereo 48kHz sink
// ---------------------------------------------------------------------------

struct WaveOutSink {
    handle: HWAVEOUT,
    headers: Vec<Box<WAVEHDR>>,
    buffers: Vec<Box<[i16; BUF_SAMPLES]>>,
    prepared: Vec<bool>,
    cursor: usize,
}

impl WaveOutSink {
    fn open() -> Result<Self, String> {
        let fmt = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM,
            nChannels: OUT_CHANNELS as u16,
            nSamplesPerSec: OUT_RATE,
            nAvgBytesPerSec: OUT_RATE * (OUT_CHANNELS as u32) * 2,
            nBlockAlign: (OUT_CHANNELS * 2) as u16,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut handle: HWAVEOUT = null_mut();
        let res = unsafe { waveOutOpen(&mut handle, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) };
        if res != MMSYSERR_NOERROR || handle.is_null() {
            return Err(format!("waveOutOpen failed (mmresult={res})"));
        }

        let mut headers = Vec::with_capacity(RING_BUFFERS);
        let mut buffers = Vec::with_capacity(RING_BUFFERS);
        let mut prepared = Vec::with_capacity(RING_BUFFERS);

        for _ in 0..RING_BUFFERS {
            let mut buf = Box::new([0i16; BUF_SAMPLES]);
            let hdr = Box::new(WAVEHDR {
                lpData: buf.as_mut_ptr() as *mut u8,
                dwBufferLength: (BUF_SAMPLES * 2) as DWORD,
                dwBytesRecorded: 0,
                dwUser: 0,
                dwFlags: WHDR_DONE,
                dwLoops: 0,
                lpNext: null_mut(),
                reserved: 0,
            });
            buffers.push(buf);
            headers.push(hdr);
            prepared.push(false);
        }

        Ok(Self {
            handle,
            headers,
            buffers,
            prepared,
            cursor: 0,
        })
    }

    fn reset(&mut self) {
        unsafe {
            waveOutReset(self.handle);
        }
        for i in 0..RING_BUFFERS {
            if self.prepared[i] {
                unsafe {
                    waveOutUnprepareHeader(
                        self.handle,
                        self.headers[i].as_mut(),
                        core::mem::size_of::<WAVEHDR>() as u32,
                    );
                }
                self.prepared[i] = false;
            }
            self.headers[i].dwFlags = WHDR_DONE;
        }
        self.cursor = 0;
    }

    /// Writes `samples` (up to `BUF_SAMPLES` interleaved stereo i16) to the next free ring slot.
    /// Returns `false` if interrupted by a newer generation.
    fn write_chunk(&mut self, samples: &[i16], gen_ref: &AtomicU64, my_gen: u64) -> bool {
        if samples.is_empty() {
            return true;
        }
        let idx = self.cursor;
        // Wait until slot finishes playback
        while self.prepared[idx] && (self.headers[idx].dwFlags & WHDR_DONE) == 0 {
            if gen_ref.load(Ordering::Relaxed) != my_gen {
                return false;
            }
            thread::sleep(Duration::from_millis(4));
        }

        if self.prepared[idx] {
            unsafe {
                waveOutUnprepareHeader(
                    self.handle,
                    self.headers[idx].as_mut(),
                    core::mem::size_of::<WAVEHDR>() as u32,
                );
            }
            self.prepared[idx] = false;
        }

        let n = samples.len().min(BUF_SAMPLES);
        self.buffers[idx][..n].copy_from_slice(&samples[..n]);
        let hdr = self.headers[idx].as_mut();
        hdr.lpData = self.buffers[idx].as_mut_ptr() as *mut u8;
        hdr.dwBufferLength = (n * 2) as DWORD;
        hdr.dwFlags = 0;

        let p_res = unsafe {
            waveOutPrepareHeader(self.handle, hdr, core::mem::size_of::<WAVEHDR>() as u32)
        };
        if p_res != MMSYSERR_NOERROR {
            return true;
        }
        self.prepared[idx] = true;

        let w_res = unsafe {
            waveOutWrite(self.handle, hdr, core::mem::size_of::<WAVEHDR>() as u32)
        };
        if w_res != MMSYSERR_NOERROR {
            unsafe {
                waveOutUnprepareHeader(self.handle, hdr, core::mem::size_of::<WAVEHDR>() as u32);
            }
            self.prepared[idx] = false;
            return true;
        }

        self.cursor = (idx + 1) % RING_BUFFERS;
        true
    }

    fn drain(&mut self, gen_ref: &AtomicU64, my_gen: u64) {
        for i in 0..RING_BUFFERS {
            while self.prepared[i] && (self.headers[i].dwFlags & WHDR_DONE) == 0 {
                if gen_ref.load(Ordering::Relaxed) != my_gen {
                    self.reset();
                    return;
                }
                thread::sleep(Duration::from_millis(8));
            }
        }
    }
}

impl Drop for WaveOutSink {
    fn drop(&mut self) {
        self.reset();
        unsafe {
            waveOutClose(self.handle);
        }
    }
}

// ---------------------------------------------------------------------------
// WinINet HTTP/HTTPS Live Radio Stream with Shoutcast/Icecast ICY Metadata
// ---------------------------------------------------------------------------

struct WinInetStream {
    h_inet: HINTERNET,
    h_url: HINTERNET,
    gen_ref: Arc<AtomicU64>,
    my_gen: u64,
    icy_metaint: usize,
    bytes_until_meta: usize,
    telemetry: Arc<Mutex<AudioTelemetry>>,
    content_type: String,
}

unsafe impl Send for WinInetStream {}
unsafe impl Sync for WinInetStream {}

impl WinInetStream {
    fn open(
        url: &str,
        gen_ref: Arc<AtomicU64>,
        my_gen: u64,
        telemetry: Arc<Mutex<AudioTelemetry>>,
    ) -> Result<Self, String> {
        let agent = to_wide("ViceDeckGTA6/1.0 (WinINet)");
        let h_inet = unsafe {
            InternetOpenW(
                agent.as_ptr(),
                INTERNET_OPEN_TYPE_PRECONFIG,
                null(),
                null(),
                0,
            )
        };
        if h_inet.is_null() {
            return Err("InternetOpenW failed".to_string());
        }

        let mut timeout_ms: DWORD = 10_000;
        unsafe {
            InternetSetOptionW(
                h_inet,
                INTERNET_OPTION_CONNECT_TIMEOUT,
                (&mut timeout_ms as *mut DWORD) as *mut _,
                4,
            );
            InternetSetOptionW(
                h_inet,
                INTERNET_OPTION_RECEIVE_TIMEOUT,
                (&mut timeout_ms as *mut DWORD) as *mut _,
                4,
            );
        }

        let url_w = to_wide(url);
        let headers_w = to_wide("Icy-MetaData: 1\r\nAccept: */*\r\n");
        let flags = INTERNET_FLAG_RELOAD
            | INTERNET_FLAG_NO_CACHE_WRITE
            | INTERNET_FLAG_NO_UI
            | INTERNET_FLAG_PRAGMA_NOCACHE
            | INTERNET_FLAG_IGNORE_CERT_CN_INVALID
            | INTERNET_FLAG_IGNORE_CERT_DATE_INVALID;

        let h_url = unsafe {
            InternetOpenUrlW(
                h_inet,
                url_w.as_ptr(),
                headers_w.as_ptr(),
                (headers_w.len().saturating_sub(1)) as DWORD,
                flags,
                0,
            )
        };
        if h_url.is_null() {
            unsafe { InternetCloseHandle(h_inet) };
            return Err(format!("Failed to connect to stream: {url}"));
        }

        // Query optional icy-metaint header
        let icy_metaint = query_custom_header(h_url, "icy-metaint")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let content_type = query_header(h_url, HTTP_QUERY_CONTENT_TYPE).unwrap_or_default();

        Ok(Self {
            h_inet,
            h_url,
            gen_ref,
            my_gen,
            icy_metaint,
            bytes_until_meta: icy_metaint,
            telemetry,
            content_type,
        })
    }

    fn read_raw(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.gen_ref.load(Ordering::Relaxed) != self.my_gen {
            return Ok(0);
        }
        let mut got: DWORD = 0;
        let ok = unsafe {
            InternetReadFile(
                self.h_url,
                buf.as_mut_ptr() as *mut _,
                buf.len() as DWORD,
                &mut got,
            )
        };
        if ok == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "InternetReadFile failed",
            ));
        }
        Ok(got as usize)
    }

    fn read_exact_raw(&mut self, mut buf: &mut [u8]) -> io::Result<bool> {
        while !buf.is_empty() {
            let n = self.read_raw(buf)?;
            if n == 0 {
                return Ok(false);
            }
            buf = &mut buf[n..];
        }
        Ok(true)
    }

    fn consume_icy_metadata(&mut self) -> io::Result<bool> {
        let mut len_b = [0u8; 1];
        if !self.read_exact_raw(&mut len_b)? {
            return Ok(false);
        }
        let meta_len = (len_b[0] as usize) * 16;
        if meta_len > 0 {
            let mut meta_buf = vec![0u8; meta_len];
            if !self.read_exact_raw(&mut meta_buf)? {
                return Ok(false);
            }
            let text = String::from_utf8_lossy(&meta_buf);
            if let Some(title) = parse_icy_stream_title(&text) {
                if let Ok(mut t) = self.telemetry.lock() {
                    t.stream_title = title;
                }
            }
        }
        self.bytes_until_meta = self.icy_metaint;
        Ok(true)
    }
}

impl Read for WinInetStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.gen_ref.load(Ordering::Relaxed) != self.my_gen {
            return Ok(0);
        }
        if self.icy_metaint == 0 {
            return self.read_raw(buf);
        }
        if self.bytes_until_meta == 0 && !self.consume_icy_metadata()? {
            return Ok(0);
        }
        let max_read = buf.len().min(self.bytes_until_meta);
        let n = self.read_raw(&mut buf[..max_read])?;
        self.bytes_until_meta = self.bytes_until_meta.saturating_sub(n);
        Ok(n)
    }
}

impl Drop for WinInetStream {
    fn drop(&mut self) {
        unsafe {
            if !self.h_url.is_null() {
                InternetCloseHandle(self.h_url);
            }
            if !self.h_inet.is_null() {
                InternetCloseHandle(self.h_inet);
            }
        }
    }
}

fn query_header(h_url: HINTERNET, level: DWORD) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut byte_len: DWORD = (buf.len() * 2) as DWORD;
    let mut idx: DWORD = 0;
    let ok = unsafe {
        HttpQueryInfoW(
            h_url,
            level,
            buf.as_mut_ptr() as *mut _,
            &mut byte_len,
            &mut idx,
        )
    };
    if ok == 0 || byte_len == 0 {
        return None;
    }
    let chars = (byte_len as usize / 2).min(buf.len());
    Some(
        String::from_utf16_lossy(&buf[..chars])
            .trim_end_matches('\0')
            .to_string(),
    )
}

fn query_custom_header(h_url: HINTERNET, name: &str) -> Option<String> {
    let mut buf = [0u16; 256];
    let name_w = to_wide(name);
    let copy_n = name_w.len().min(buf.len());
    buf[..copy_n].copy_from_slice(&name_w[..copy_n]);
    let mut byte_len: DWORD = (buf.len() * 2) as DWORD;
    let mut idx: DWORD = 0;
    let ok = unsafe {
        HttpQueryInfoW(
            h_url,
            HTTP_QUERY_CUSTOM,
            buf.as_mut_ptr() as *mut _,
            &mut byte_len,
            &mut idx,
        )
    };
    if ok == 0 || byte_len == 0 {
        return None;
    }
    let chars = (byte_len as usize / 2).min(buf.len());
    Some(
        String::from_utf16_lossy(&buf[..chars])
            .trim_end_matches('\0')
            .to_string(),
    )
}

fn parse_icy_stream_title(meta: &str) -> Option<String> {
    let marker = "StreamTitle='";
    let start = meta.find(marker)? + marker.len();
    let rest = &meta[start..];
    let end = rest.find("';").or_else(|| rest.find('\''))?;
    let title = rest[..end].trim();
    if title.is_empty() {
        None
    } else {
        Some(title.to_string())
    }
}

// ---------------------------------------------------------------------------
// Linear Resampler + 16-Band Real-Time Car-Radio Spectrum Analyzer
// ---------------------------------------------------------------------------

struct StereoResampler {
    in_rate: u32,
    phase: f64,
    prev_l: f32,
    prev_r: f32,
    eq_smooth: [f32; 16],
    band_phase: u32,
}

impl StereoResampler {
    fn new(in_rate: u32) -> Self {
        Self {
            in_rate: in_rate.max(8000),
            phase: 0.0,
            prev_l: 0.0,
            prev_r: 0.0,
            eq_smooth: [0.0; 16],
            band_phase: 0,
        }
    }

    fn process(
        &mut self,
        in_samples: &[f32],
        in_channels: usize,
        volume: f32,
        out: &mut Vec<i16>,
    ) -> [u8; 16] {
        let ch = in_channels.max(1);
        let frames = in_samples.len() / ch;
        if frames == 0 {
            return self.current_bars();
        }

        let step = (self.in_rate as f64) / (OUT_RATE as f64);
        let mut energy = [0.0f32; 16];
        let mut counts = [0u32; 16];

        let mut pos = self.phase;
        let mut frame_idx = 0usize;
        while pos < (frames as f64) {
            let idx = pos as usize;
            let frac = (pos - (idx as f64)) as f32;

            let (l0, r0) = if idx == 0 {
                (self.prev_l, self.prev_r)
            } else {
                let b = (idx - 1) * ch;
                let l = in_samples[b];
                let r = if ch >= 2 { in_samples[b + 1] } else { l };
                (l, r)
            };
            let b1 = idx * ch;
            let l1 = in_samples[b1];
            let r1 = if ch >= 2 { in_samples[b1 + 1] } else { l1 };

            let l = (l0 + (l1 - l0) * frac) * volume;
            let r = (r0 + (r1 - r0) * frac) * volume;

            let li = (l.clamp(-1.0, 1.0) * 32767.0) as i16;
            let ri = (r.clamp(-1.0, 1.0) * 32767.0) as i16;
            out.push(li);
            out.push(ri);

            // Fast lightweight pseudo-bandpass energy across 16 visual EQ columns
            let mono = (l.abs() + r.abs()) * 0.5;
            let diff = (l1 - l0).abs() + (r1 - r0).abs();
            let bin = (frame_idx + self.band_phase as usize) & 15;
            let weight = if bin < 5 {
                mono * 1.45
            } else if bin < 11 {
                mono * 0.85 + diff * 0.75
            } else {
                mono * 0.55 + diff * 1.35
            };
            energy[bin] += weight;
            counts[bin] += 1;

            pos += step;
            frame_idx += 1;
        }

        let last_base = (frames - 1) * ch;
        self.prev_l = in_samples[last_base];
        self.prev_r = if ch >= 2 {
            in_samples[last_base + 1]
        } else {
            self.prev_l
        };
        self.phase = pos - (frames as f64);
        self.band_phase = self.band_phase.wrapping_add(1);

        for i in 0..16 {
            let avg = if counts[i] > 0 {
                (energy[i] / (counts[i] as f32)) * 2.6
            } else {
                0.0
            };
            let target = (avg.sqrt() * 100.0).clamp(0.0, 100.0);
            if target > self.eq_smooth[i] {
                self.eq_smooth[i] = self.eq_smooth[i] * 0.35 + target * 0.65;
            } else {
                self.eq_smooth[i] = (self.eq_smooth[i] * 0.78).max(0.0);
            }
        }
        self.current_bars()
    }

    fn current_bars(&self) -> [u8; 16] {
        let mut out = [0u8; 16];
        for i in 0..16 {
            out[i] = self.eq_smooth[i].clamp(0.0, 100.0) as u8;
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Background Audio Decode & Output Worker
// ---------------------------------------------------------------------------

fn audio_worker(
    rx: mpsc::Receiver<AudioCommand>,
    gen_ref: Arc<AtomicU64>,
    vol_ref: Arc<AtomicU8>,
    pause_ref: Arc<AtomicBool>,
    gate_ref: Arc<AtomicBool>,
    telemetry: Arc<Mutex<AudioTelemetry>>,
) {
    let mut sink: Option<WaveOutSink> = None;

    while let Ok(mut cmd) = rx.recv() {
        // Coalesce queued commands so rapid skipping jumps straight to the latest request
        while let Ok(newer) = rx.try_recv() {
            cmd = newer;
        }

        match cmd {
            AudioCommand::Stop { generation } => {
                if let Some(s) = sink.as_mut() {
                    s.reset();
                }
                if let Ok(mut t) = telemetry.lock() {
                    t.is_buffering = false;
                    t.is_playing = false;
                    t.stream_title.clear();
                    t.pos_secs = 0;
                    t.dur_secs = 0;
                    t.eq_bars = [0; 16];
                    t.last_error.clear();
                }
                let _ = generation;
            }
            AudioCommand::PlayFile { path, generation } => {
                if gen_ref.load(Ordering::Relaxed) != generation {
                    continue;
                }
                if sink.is_none() {
                    match WaveOutSink::open() {
                        Ok(s) => sink = Some(s),
                        Err(e) => {
                            if let Ok(mut t) = telemetry.lock() {
                                t.last_error = e;
                                t.is_playing = false;
                            }
                            continue;
                        }
                    }
                }
                let Some(s) = sink.as_mut() else { continue };
                s.reset();
                play_local_file(
                    s,
                    &path,
                    generation,
                    &gen_ref,
                    &vol_ref,
                    &pause_ref,
                    &gate_ref,
                    &telemetry,
                );
            }
            AudioCommand::PlayStream { url, generation } => {
                if gen_ref.load(Ordering::Relaxed) != generation {
                    continue;
                }
                if sink.is_none() {
                    match WaveOutSink::open() {
                        Ok(s) => sink = Some(s),
                        Err(e) => {
                            if let Ok(mut t) = telemetry.lock() {
                                t.last_error = e;
                                t.is_playing = false;
                            }
                            continue;
                        }
                    }
                }
                let Some(s) = sink.as_mut() else { continue };
                s.reset();
                play_live_stream(
                    s,
                    &url,
                    generation,
                    &gen_ref,
                    &vol_ref,
                    &pause_ref,
                    &gate_ref,
                    &telemetry,
                );
            }
        }
    }
}

fn play_local_file(
    sink: &mut WaveOutSink,
    path: &PathBuf,
    my_gen: u64,
    gen_ref: &Arc<AtomicU64>,
    vol_ref: &Arc<AtomicU8>,
    pause_ref: &Arc<AtomicBool>,
    gate_ref: &Arc<AtomicBool>,
    telemetry: &Arc<Mutex<AudioTelemetry>>,
) {
    if let Ok(mut t) = telemetry.lock() {
        t.is_buffering = true;
        t.is_playing = false;
        t.stream_title.clear();
        t.last_error.clear();
        t.pos_secs = 0;
        t.dur_secs = 0;
        t.eq_bars = [0; 16];
    }

    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) => {
            if let Ok(mut t) = telemetry.lock() {
                t.is_buffering = false;
                t.last_error = format!("Cannot open file: {e}");
            }
            return;
        }
    };

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = match symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions {
            enable_gapless: true,
            ..Default::default()
        },
        &MetadataOptions::default(),
    ) {
        Ok(p) => p,
        Err(e) => {
            if let Ok(mut t) = telemetry.lock() {
                t.is_buffering = false;
                t.last_error = format!("Unsupported audio: {e}");
            }
            return;
        }
    };

    let finished_cleanly = pump_format_reader(
        sink,
        probed.format,
        false,
        my_gen,
        gen_ref,
        vol_ref,
        pause_ref,
        gate_ref,
        telemetry,
    );

    if finished_cleanly && gen_ref.load(Ordering::Relaxed) == my_gen {
        sink.drain(gen_ref, my_gen);
        if gen_ref.load(Ordering::Relaxed) == my_gen {
            if let Ok(mut t) = telemetry.lock() {
                t.is_playing = false;
                t.eq_bars = [0; 16];
                t.finished_gen = my_gen;
            }
        }
    }
}

fn play_live_stream(
    sink: &mut WaveOutSink,
    url: &str,
    my_gen: u64,
    gen_ref: &Arc<AtomicU64>,
    vol_ref: &Arc<AtomicU8>,
    pause_ref: &Arc<AtomicBool>,
    gate_ref: &Arc<AtomicBool>,
    telemetry: &Arc<Mutex<AudioTelemetry>>,
) {
    // Auto-reconnect loop for live streams if a drop occurs while still on same generation
    for attempt in 0..3 {
        if gen_ref.load(Ordering::Relaxed) != my_gen {
            return;
        }
        if let Ok(mut t) = telemetry.lock() {
            t.is_buffering = true;
            t.is_playing = false;
            t.pos_secs = 0;
            t.dur_secs = 0;
            t.eq_bars = [0; 16];
            if attempt == 0 {
                t.stream_title.clear();
                t.last_error.clear();
            }
        }

        let stream = match WinInetStream::open(
            url,
            Arc::clone(gen_ref),
            my_gen,
            Arc::clone(telemetry),
        ) {
            Ok(s) => s,
            Err(e) => {
                if let Ok(mut t) = telemetry.lock() {
                    t.is_buffering = false;
                    t.last_error = e;
                }
                thread::sleep(Duration::from_millis(800));
                continue;
            }
        };

        let mut hint = Hint::new();
        let ct = stream.content_type.to_ascii_lowercase();
        let url_low = url.to_ascii_lowercase();
        if ct.contains("aac") || url_low.contains(".aac") || url_low.contains("aac") {
            hint.with_extension("aac");
            hint.mime_type("audio/aac");
        } else if ct.contains("ogg") || url_low.contains(".ogg") {
            hint.with_extension("ogg");
        } else {
            hint.with_extension("mp3");
            hint.mime_type("audio/mpeg");
        }

        let ros = ReadOnlySource::new(stream);
        let mss = MediaSourceStream::new(Box::new(ros), Default::default());
        let probed = match symphonia::default::get_probe().format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        ) {
            Ok(p) => p,
            Err(e) => {
                if let Ok(mut t) = telemetry.lock() {
                    t.is_buffering = false;
                    t.last_error = format!("Stream probe error: {e}");
                }
                thread::sleep(Duration::from_millis(600));
                continue;
            }
        };

        pump_format_reader(
            sink,
            probed.format,
            true,
            my_gen,
            gen_ref,
            vol_ref,
            pause_ref,
            gate_ref,
            telemetry,
        );

        if gen_ref.load(Ordering::Relaxed) != my_gen {
            return;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

fn pump_format_reader(
    sink: &mut WaveOutSink,
    mut format: Box<dyn symphonia::core::formats::FormatReader>,
    is_live: bool,
    my_gen: u64,
    gen_ref: &Arc<AtomicU64>,
    vol_ref: &Arc<AtomicU8>,
    pause_ref: &Arc<AtomicBool>,
    gate_ref: &Arc<AtomicBool>,
    telemetry: &Arc<Mutex<AudioTelemetry>>,
) -> bool {
    let track = match format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
    {
        Some(t) => t.clone(),
        None => {
            if let Ok(mut t) = telemetry.lock() {
                t.is_buffering = false;
                t.last_error = "No audio track found".to_string();
            }
            return false;
        }
    };

    let track_id = track.id;
    let in_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let dur_secs = if !is_live {
        match (track.codec_params.n_frames, track.codec_params.sample_rate) {
            (Some(nf), Some(sr)) if sr > 0 => (nf / (sr as u64)) as u32,
            _ => 0,
        }
    } else {
        0
    };

    let mut decoder = match symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
    {
        Ok(d) => d,
        Err(e) => {
            if let Ok(mut t) = telemetry.lock() {
                t.is_buffering = false;
                t.last_error = format!("Decoder init failed: {e}");
            }
            return false;
        }
    };

    let mut resampler = StereoResampler::new(in_rate);
    let mut pcm_accum: Vec<i16> = Vec::with_capacity(BUF_SAMPLES * 2);
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut played_out_frames: u64 = 0;

    if let Ok(mut t) = telemetry.lock() {
        t.is_buffering = false;
        t.is_playing = true;
        t.dur_secs = dur_secs;
        t.pos_secs = 0;
        t.last_error.clear();
    }

    loop {
        if gen_ref.load(Ordering::Relaxed) != my_gen {
            sink.reset();
            return false;
        }

        let is_paused = pause_ref.load(Ordering::Relaxed) || gate_ref.load(Ordering::Relaxed);
        if is_paused && !is_live {
            // For local MP3s, truly hold position while paused/out-of-car!
            if let Ok(mut t) = telemetry.lock() {
                t.is_playing = false;
                t.eq_bars = [0; 16];
            }
            thread::sleep(Duration::from_millis(30));
            continue;
        }

        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(ref e)) if e.kind() == io::ErrorKind::UnexpectedEof => {
                // Flush remaining tail samples
                if !pcm_accum.is_empty() && !is_paused {
                    sink.write_chunk(&pcm_accum, gen_ref, my_gen);
                }
                return true;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => {
                if is_live {
                    return false;
                }
                return true;
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => {
                if is_live {
                    return false;
                }
                continue;
            }
        };

        let spec = *decoded.spec();
        if spec.rate != resampler.in_rate {
            resampler.in_rate = spec.rate.max(8000);
        }
        let ch = spec.channels.count().max(1);

        let sb = sample_buf.get_or_insert_with(|| {
            SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
        });
        sb.copy_interleaved_ref(decoded);

        // For live streams while paused/gated: keep draining packets silently so the live buffer
        // doesn't stall or fall minutes behind!
        if is_paused && is_live {
            if let Ok(mut t) = telemetry.lock() {
                t.is_playing = false;
                t.eq_bars = [0; 16];
            }
            continue;
        }

        let vol_pct = vol_ref.load(Ordering::Relaxed) as f32 / 100.0;
        // Perceptual volume curve (gentle square-ish curve feels right on car stereos)
        let gain = (vol_pct * vol_pct * 0.85 + vol_pct * 0.15).clamp(0.0, 1.0);
        let eq = resampler.process(sb.samples(), ch, gain, &mut pcm_accum);

        while pcm_accum.len() >= BUF_SAMPLES {
            if !sink.write_chunk(&pcm_accum[..BUF_SAMPLES], gen_ref, my_gen) {
                sink.reset();
                return false;
            }
            pcm_accum.drain(..BUF_SAMPLES);
            played_out_frames += BUF_FRAMES as u64;

            if let Ok(mut t) = telemetry.lock() {
                t.is_buffering = false;
                t.is_playing = true;
                t.eq_bars = eq;
                t.pos_secs = (played_out_frames / (OUT_RATE as u64)) as u32;
            }
        }
    }
}

// Keep MediaSource / AtomicU32 warnings quiet if unused directly
const _: Option<(&dyn MediaSource, AtomicU32)> = None;
