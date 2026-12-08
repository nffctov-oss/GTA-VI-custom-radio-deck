//! Vice Deck DX-6 (`gta6_radio.dll`) — Standalone Car Radio, Live Internet FM & MP3 Player
//! mod for GTA VI (`larp` / `VIctory`).
//!
//! Features:
//! - Car stereo Double-DIN faceplate UI with real-time 16-band spectrum analyzer & volume knob
//! - 3 Seamless Source Bands (`Tab` or `LB`/`RB`):
//!   1. **USB MP3**: plays bundled + user-added `.mp3/.wav/.ogg/.flac/.m4a` files from
//!      `mods/gta6_radio/mp3/` with track selector, Play/Pause, Prev/Next, Shuffle, progress bar
//!   2. **WEB FM**: live HTTPS internet radio streams (`stations.conf`) with live ICY song titles
//!   3. **VICE FM**: native GTA VI Vice City built-in radio channels — unmutes game radio and
//!      retunes car/earbuds directly between every standard Vice City station or OFF
//! - Easy in-game track adding:
//!   - Drop files into `mods/gta6_radio/mp3/` (auto-detected live while playing — zero restart!)
//!   - OR press `[+ADD]` in-game to open a multi-file Windows file picker that copies tracks
//!     straight into `mods/gta6_radio/mp3/` and starts playing!
//! - Smart Car / Earbuds Auto-Gate (`GATE:CAR` vs `GATE:ON`) + built-in radio auto-mute hook
//! - Chain-safe `StartFrame` hook (coexists cleanly with `gta6_realestate.dll` and other mods)

mod audio;
mod game_radio;
mod hook;
mod overlay;
mod winapi;

use core::mem::zeroed;
use core::ptr::{null, null_mut};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use crate::audio::AudioEngine;
use crate::game_radio::{
    get_current_vice_station, install_mute_hooks, mute_hook_hits, read_gate_state,
    read_vice_stations, retune_vice_station, set_game_radio_muted, GateState, ViceStation,
};
use crate::overlay::{
    DeckControl, FocusZone, ListRow, RadioSnapshot, RadioSource, DECK_CONTROLS, VISIBLE_LIST_ROWS,
};
use crate::winapi::{
    get_pe_size_of_image, is_readable, list_modules, module_path, to_wide,
    DisableThreadLibraryCalls, GetAsyncKeyState, GetOpenFileNameW, ShellExecuteW, BOOL,
    DLL_PROCESS_ATTACH, DLL_PROCESS_DETACH, DWORD, HMODULE, LPVOID, OFN_ALLOWMULTISELECT,
    OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    SW_SHOWNORMAL,
};

// Verified game_scarlett_master.exe v1.0.2.1 RVAs
const MAIN_TICK_CALL_RVA: usize = 0x0224_694f;
const MAIN_TICK_EXPECTED: [u8; 5] = [0xe8, 0xcc, 0x6a, 0x59, 0xfe];
const VERIFY_FPS_FN_RVA: usize = 0x03ea_f5d0;
const VERIFY_FPS_FN_BYTES: [u8; 6] = [0x8b, 0x05, 0xd6, 0x8e, 0xa4, 0x05];

// larp `LARP_TRAINER=1` shared controller page (`0x5A52_4F58_0000`)
const TRAINER_PAGE_ADDR: usize = 0x5A52_4F58_0000;
const TRAINER_MAGIC: u32 = 0x5A52_4F58;
const PAD_A: u32 = 0x0004;
const PAD_B: u32 = 0x0008;
const PAD_UP: u32 = 0x0040;
const PAD_DOWN: u32 = 0x0080;
const PAD_LEFT: u32 = 0x0100;
const PAD_RIGHT: u32 = 0x0200;
const PAD_LB: u32 = 0x0400;
const PAD_RB: u32 = 0x0800;

#[repr(C)]
struct TrainerPage {
    magic: AtomicU32,
    version: AtomicU32,
    buttons: AtomicU32,
    menu_open: AtomicU32,
    heartbeat: AtomicU32,
}

// Keyboard virtual keys
const VK_BACK: i32 = 0x08;
const VK_TAB: i32 = 0x09;
const VK_RETURN: i32 = 0x0d;
const VK_ESCAPE: i32 = 0x1b;
const VK_SPACE: i32 = 0x20;
const VK_PRIOR: i32 = 0x21; // Page Up (Vol+)
const VK_NEXT: i32 = 0x22; // Page Down (Vol-)
const VK_LEFT: i32 = 0x25;
const VK_UP: i32 = 0x26;
const VK_RIGHT: i32 = 0x27;
const VK_DOWN: i32 = 0x28;
const VK_F6: i32 = 0x75; // Quick Prev
const VK_F7: i32 = 0x76; // Quick Play/Pause
const VK_F8: i32 = 0x77; // Quick Next
const VK_F10: i32 = 0x79; // Toggle Car Radio Menu (alt — avoids larp's F9 perf HUD)
const VK_OEM_4: i32 = 0xdb; // '[' Toggle Car Radio Menu
const VK_OEM_5: i32 = 0xdc; // '\' Quick Switch Source (MP3/WEB/VICE)

const AUDIO_EXTS: &[&str] = &["mp3", "wav", "ogg", "flac", "m4a", "aac"];

const DEFAULT_STATIONS_CONF: &str = "\
# Vice Deck — GTA VI Custom Car Radio Live Stations
# Format: Frequency | Station Name | Genre | Stream URL
# Add any MP3 or AAC live stream URL and press [RESCAN] in-game!

105.9 FM|Power 106 LA (Live)|Hip-Hop / West Coast|https://playerservices.streamtheworld.com/api/livestream-redirect/KPWR.mp3
103.5 FM|Vice City Synthwave|Vaporwave / 80s Synth|https://ice1.somafm.com/vaporwaves-128-mp3
98.3 FM|Groove Salad Chill|Downtempo / Ambient|https://ice1.somafm.com/groovesalad-128-mp3
94.7 FM|Beat Blender|Deep House / Lounge|https://ice1.somafm.com/beatblender-128-mp3
101.1 FM|Lush Vice Lounge|Dream Pop / Vocal Chill|https://ice1.somafm.com/lush-128-mp3
";

#[derive(Clone, Debug)]
struct Mp3Track {
    path: PathBuf,
    display_name: String,
    ext_tag: String,
}

#[derive(Clone, Debug)]
struct WebStation {
    freq: String,
    name: String,
    genre: String,
    url: String,
}

struct RadioModState {
    mp3_dir: PathBuf,
    stations_conf: PathBuf,
    last_mp3_mtime: Option<SystemTime>,

    tracks: Vec<Mp3Track>,
    web_stations: Vec<WebStation>,
    vice_stations: Vec<ViceStation>,

    source: RadioSource,
    mp3_idx: usize,
    web_idx: usize,
    vice_cur_engine_idx: Option<usize>,
    vice_manual_mute: bool,
    pending_vice_retune: Option<usize>,
    last_logged_mute: bool,
    last_activate_ms: u64,

    active_gen: u64,
    last_handled_finish_gen: u64,
    user_paused: bool,
    shuffle: bool,
    auto_gate: bool,
    volume: u8,
    gate: GateState,

    focus_zone: FocusZone,
    ctrl_idx: usize,
    list_cursor: usize,
    list_scroll: usize,
    was_visible: bool,
    scroll_tick: u32,
    status_line: String,

    prev_pad: u32,
    prev_keys: [bool; 17],
    heartbeat_seq: u32,
    rng_state: u64,
}

static SELF_MODULE: AtomicUsize = AtomicUsize::new(0);
static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);
static FRAME_COUNT: AtomicU64 = AtomicU64::new(0);
static LAST_UI_MS: AtomicU64 = AtomicU64::new(0);
static LAST_POLL_MS: AtomicU64 = AtomicU64::new(0);
static LAST_SCAN_MS: AtomicU64 = AtomicU64::new(0);
static START_TIME: OnceLock<Instant> = OnceLock::new();
static LOG_FILE: OnceLock<Mutex<File>> = OnceLock::new();
static AUDIO: OnceLock<AudioEngine> = OnceLock::new();
static STATE: OnceLock<Mutex<RadioModState>> = OnceLock::new();
static OVERLAY_BOOTED: AtomicBool = AtomicBool::new(false);
static PICKER_OPEN: AtomicBool = AtomicBool::new(false);
static PENDING_IMPORT_MSG: OnceLock<Mutex<Option<(String, bool)>>> = OnceLock::new();
static ORIG_GET_ASYNC_KEY_STATE: AtomicUsize = AtomicUsize::new(0);
static SUPPRESS_KEYS_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn raw_async_key_state(vk: i32) -> i16 {
    let orig = ORIG_GET_ASYNC_KEY_STATE.load(Ordering::Relaxed);
    if orig != 0 {
        let f: unsafe extern "system" fn(i32) -> i16 = unsafe { core::mem::transmute(orig) };
        unsafe { f(vk) }
    } else {
        unsafe { GetAsyncKeyState(vk) }
    }
}

/// Host `user32.dll!GetAsyncKeyState` IAT hook.
/// Suppresses menu navigation keys (`Arrows`, `Enter`, `Space`, `Tab`, `Backspace`, `Esc`)
/// from reaching GTA VI while Vice Deck is open (plus a 280 ms release grace window on close),
/// and always suppresses our dedicated radio hotkeys (`[`, `\`, `F6`..`F8`, `F10`, `PgUp`/`PgDn`).
unsafe extern "system" fn hooked_get_async_key_state(vk: i32) -> i16 {
    let is_dedicated_hotkey = matches!(
        vk,
        VK_OEM_4 | VK_OEM_5 | VK_F6 | VK_F7 | VK_F8 | VK_F10 | VK_PRIOR | VK_NEXT
    );
    if is_dedicated_hotkey {
        return 0;
    }

    let menu_blocking = overlay::is_visible()
        || now_ms() < SUPPRESS_KEYS_UNTIL_MS.load(Ordering::Relaxed);
    if menu_blocking {
        let is_menu_key = matches!(
            vk,
            VK_UP
                | VK_DOWN
                | VK_LEFT
                | VK_RIGHT
                | VK_RETURN
                | VK_SPACE
                | VK_TAB
                | VK_BACK
                | VK_ESCAPE
        );
        if is_menu_key {
            return 0;
        }
    }

    raw_async_key_state(vk)
}

fn now_ms() -> u64 {
    START_TIME
        .get()
        .map(|t| t.elapsed().as_millis() as u64)
        .unwrap_or(0)
}

pub(crate) fn log_line(msg: &str) {
    let ms = now_ms();
    let line = format!("[+{ms:7}ms] {msg}\n");
    if let Some(mtx) = LOG_FILE.get() {
        if let Ok(mut f) = mtx.lock() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
    }
}

fn next_rand(st: &mut RadioModState) -> u64 {
    let mut x = st.rng_state ^ now_ms().wrapping_mul(0x9e37_79b9_7f4a_7c15);
    if x == 0 {
        x = 0x6c62_272e_07bb_0142;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    st.rng_state = x;
    x
}

fn trainer_page() -> Option<&'static TrainerPage> {
    if !is_readable(TRAINER_PAGE_ADDR, core::mem::size_of::<TrainerPage>()) {
        return None;
    }
    let page = unsafe { &*(TRAINER_PAGE_ADDR as *const TrainerPage) };
    if page.magic.load(Ordering::Acquire) == TRAINER_MAGIC {
        Some(page)
    } else {
        None
    }
}

/// Resolves `mods/gta6_radio/` right next to `gta6_radio.dll`.
fn resolve_mod_dir() -> PathBuf {
    let hmod = SELF_MODULE.load(Ordering::Relaxed) as HMODULE;
    if let Some(dll_str) = module_path(hmod) {
        let p = PathBuf::from(&dll_str);
        if let Some(mods_dir) = p.parent() {
            let d = mods_dir.join("gta6_radio");
            if std::fs::create_dir_all(d.join("mp3")).is_ok() {
                return d;
            }
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let d = PathBuf::from(local).join("larp").join("mods").join("gta6_radio");
        let _ = std::fs::create_dir_all(d.join("mp3"));
        return d;
    }
    let d = PathBuf::from("gta6_radio");
    let _ = std::fs::create_dir_all(d.join("mp3"));
    d
}

fn clean_track_name(stem: &str) -> String {
    let mut s = stem.trim().to_string();
    for prefix in ["Y2Mate.is - ", "y2mate.com - ", "yt1s.com - "] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim().to_string();
        }
    }
    for suffix in [
        " (Official Music Video)",
        " (Official Video)",
        " Official Music Video",
        " Official Video",
        " (1)",
    ] {
        if let Some(rest) = s.strip_suffix(suffix) {
            s = rest.trim().to_string();
        }
    }
    s.replace("  ", " ")
}

fn scan_mp3_folder(mp3_dir: &Path) -> Vec<Mp3Track> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(mp3_dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            continue;
        };
        let ext_low = ext.to_ascii_lowercase();
        if !AUDIO_EXTS.contains(&ext_low.as_str()) {
            continue;
        }
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Track".to_string());
        out.push(Mp3Track {
            path,
            display_name: clean_track_name(&stem),
            ext_tag: ext_low.to_ascii_uppercase(),
        });
    }
    out.sort_by(|a, b| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
    });
    out
}

fn load_stations_conf(path: &Path) -> Vec<WebStation> {
    if !path.exists() {
        let _ = std::fs::write(path, DEFAULT_STATIONS_CONF);
    }
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| DEFAULT_STATIONS_CONF.to_string());
    let mut out = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split('|').map(|s| s.trim()).collect();
        if parts.len() >= 4 {
            out.push(WebStation {
                freq: parts[0].to_string(),
                name: parts[1].to_string(),
                genre: parts[2].to_string(),
                url: parts[3].to_string(),
            });
        } else if parts.len() == 3 && parts[1].eq_ignore_ascii_case("stream") {
            // Backward-compatible with legacy `Name|stream|URL` format
            let f = 911 + (idx * 24) % 160;
            out.push(WebStation {
                freq: format!("{}.{} FM", f / 10, f % 10),
                name: parts[0].to_string(),
                genre: "Live Internet FM".to_string(),
                url: parts[2].to_string(),
            });
        }
    }
    out
}

fn folder_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).ok()?.modified().ok()
}

fn init_state() {
    let _ = START_TIME.set(Instant::now());
    let _ = PENDING_IMPORT_MSG.set(Mutex::new(None));
    let mod_dir = resolve_mod_dir();
    let mp3_dir = mod_dir.join("mp3");
    let stations_conf = mod_dir.join("stations.conf");
    let _ = std::fs::create_dir_all(&mp3_dir);

    let log_path = mod_dir.join("gta6-radio.log");
    if let Ok(f) = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&log_path)
    {
        let _ = LOG_FILE.set(Mutex::new(f));
    }

    let tracks = scan_mp3_folder(&mp3_dir);
    let web_stations = load_stations_conf(&stations_conf);
    let last_mp3_mtime = folder_mtime(&mp3_dir);

    let audio = AudioEngine::start();
    audio.set_volume(75);
    audio.set_paused(true);
    let _ = AUDIO.set(audio);

    let status_line = format!(
        "Loaded {} MP3(s) & {} Web FM stations — press [ or F10 or LB+Down",
        tracks.len(),
        web_stations.len()
    );

    log_line(&format!(
        "Vice Deck DX-6 v1.0.2 ready | mod_dir={} | tracks={} | web_stations={}",
        mod_dir.display(),
        tracks.len(),
        web_stations.len()
    ));

    let st = RadioModState {
        mp3_dir,
        stations_conf,
        last_mp3_mtime,
        tracks,
        web_stations,
        vice_stations: Vec::new(),
        source: RadioSource::Mp3,
        mp3_idx: 0,
        web_idx: 0,
        vice_cur_engine_idx: None,
        vice_manual_mute: false,
        pending_vice_retune: None,
        last_logged_mute: false,
        last_activate_ms: 0,
        active_gen: 0,
        last_handled_finish_gen: 0,
        user_paused: true,
        shuffle: false,
        auto_gate: true,
        volume: 75,
        gate: GateState::default(),
        focus_zone: FocusZone::Controls,
        ctrl_idx: 1, // Play/Pause
        list_cursor: 0,
        list_scroll: 0,
        was_visible: false,
        scroll_tick: 0,
        status_line,
        prev_pad: 0,
        prev_keys: [false; 17],
        heartbeat_seq: 0,
        rng_state: 0x243f_6a88_85a3_08d3,
    };
    let _ = STATE.set(Mutex::new(st));
}

// ---------------------------------------------------------------------------
// Playback & Source Control
// ---------------------------------------------------------------------------

fn sync_gate_and_game_mute(st: &mut RadioModState) {
    let Some(audio) = AUDIO.get() else { return };
    let custom_active = st.source != RadioSource::ViceFm && !st.user_paused;
    let gated_off = st.auto_gate && !st.gate.allowed();

    audio.set_paused(st.user_paused || st.source == RadioSource::ViceFm);
    audio.set_gated_off(gated_off);

    // Mute GTA VI's built-in radio cleanly via all 15 radio volume hooks whenever:
    //  - custom MP3 / Web FM is actively playing (and not gated off on foot), OR
    //  - the user explicitly chose "RADIO OFF (Mute Built-In)" in the VICE FM tab.
    // Never touches the radio wheel state, so manual OFF stays OFF and Vice FM restores instantly!
    let should_mute_game = (custom_active && (!st.auto_gate || st.gate.allowed()))
        || (st.source == RadioSource::ViceFm && st.vice_manual_mute);
    set_game_radio_muted(should_mute_game);

    if st.last_logged_mute != should_mute_game {
        st.last_logged_mute = should_mute_game;
        let (sh, gh) = mute_hook_hits();
        log_line(&format!(
            "[MUTE] game_radio_muted={should_mute_game} (source={:?}, in_car={}, hits={sh}/{gh})",
            st.source, st.gate.in_vehicle
        ));
    }
}

fn start_current_source(st: &mut RadioModState, show_mini_toast: bool) {
    let Some(audio) = AUDIO.get() else { return };
    match st.source {
        RadioSource::Mp3 => {
            if st.tracks.is_empty() {
                st.user_paused = true;
                st.active_gen = audio.stop();
                st.status_line = "No MP3s in mods/gta6_radio/mp3/ — hit [+ADD] to import".to_string();
                sync_gate_and_game_mute(st);
                return;
            }
            if st.mp3_idx >= st.tracks.len() {
                st.mp3_idx = 0;
            }
            let track = st.tracks[st.mp3_idx].clone();
            st.user_paused = false;
            st.active_gen = audio.play_file(track.path);
            st.status_line = format!(
                "Playing [{}/{}]: {}",
                st.mp3_idx + 1,
                st.tracks.len(),
                track.display_name
            );
            log_line(&format!("[MP3] Play idx={} '{}'", st.mp3_idx, track.display_name));
            if show_mini_toast && !overlay::is_visible() {
                overlay::show_toast(
                    format!("USB MP3 {}/{}", st.mp3_idx + 1, st.tracks.len()),
                    track.display_name,
                    format!("VOL {}%", st.volume),
                );
            }
            sync_gate_and_game_mute(st);
        }
        RadioSource::WebFm => {
            if st.web_stations.is_empty() {
                st.user_paused = true;
                st.active_gen = audio.stop();
                st.status_line = "No stations in stations.conf".to_string();
                sync_gate_and_game_mute(st);
                return;
            }
            if st.web_idx >= st.web_stations.len() {
                st.web_idx = 0;
            }
            let station = st.web_stations[st.web_idx].clone();
            st.user_paused = false;
            st.active_gen = audio.play_stream(station.url.clone());
            st.status_line = format!("Tuning {} — {}", station.freq, station.name);
            log_line(&format!("[WEB] Tune idx={} '{}' ({})", st.web_idx, station.name, station.url));
            if show_mini_toast && !overlay::is_visible() {
                overlay::show_toast(
                    format!("WEB FM  {}", station.freq),
                    station.name,
                    format!("VOL {}%", st.volume),
                );
            }
            sync_gate_and_game_mute(st);
        }
        RadioSource::ViceFm => {
            // Stop custom audio and immediately unmute GTA VI's standard Vice City radio!
            st.user_paused = true;
            st.vice_manual_mute = false;
            st.active_gen = audio.stop();
            sync_gate_and_game_mute(st);
            st.status_line = "Standard Vice City FM active — built-in GTA VI radio unmuted".to_string();
            log_line("[VICE] Switched to standard Vice City built-in radio");
            if show_mini_toast && !overlay::is_visible() {
                overlay::show_toast("VICE CITY FM", "Standard Built-In Radio", "Game Radio Unmuted");
            }
        }
    }
}

fn toggle_play_pause(st: &mut RadioModState, show_mini_toast: bool) {
    if st.source == RadioSource::ViceFm {
        // In Vice FM mode, Play/Pause cleanly mutes/unmutes the built-in Vice City radio
        st.vice_manual_mute = !st.vice_manual_mute;
        sync_gate_and_game_mute(st);
        if st.vice_manual_mute {
            st.status_line = "Vice City FM -> MUTED".to_string();
            if show_mini_toast && !overlay::is_visible() {
                overlay::show_toast("VICE CITY FM", "Radio Muted", "Press F7 to Unmute");
            }
        } else {
            st.status_line = "Vice City FM -> UNMUTED".to_string();
            if show_mini_toast && !overlay::is_visible() {
                overlay::show_toast("VICE CITY FM", current_title_brief(st), "Unmuted");
            }
        }
        return;
    }

    if st.user_paused {
        // If nothing has been started yet on this source, start playing!
        if st.active_gen == 0 {
            start_current_source(st, show_mini_toast);
        } else {
            st.user_paused = false;
            sync_gate_and_game_mute(st);
            st.status_line = "Playback resumed".to_string();
            if show_mini_toast && !overlay::is_visible() {
                let title = current_title_brief(st);
                overlay::show_toast(st.source.short_label(), title, format!("PLAY  VOL {}%", st.volume));
            }
        }
    } else {
        st.user_paused = true;
        sync_gate_and_game_mute(st);
        st.status_line = "Playback paused (built-in game radio unmuted)".to_string();
        if show_mini_toast && !overlay::is_visible() {
            overlay::show_toast(st.source.short_label(), "Paused", "Game Radio Active");
        }
    }
}

fn skip_track_or_station(st: &mut RadioModState, forward: bool, show_mini_toast: bool) {
    match st.source {
        RadioSource::Mp3 => {
            let n = st.tracks.len();
            if n == 0 {
                st.status_line = "No MP3s to skip — add files to mods/gta6_radio/mp3/".to_string();
                return;
            }
            if st.shuffle && n > 1 {
                let mut next = (next_rand(st) as usize) % n;
                if next == st.mp3_idx {
                    next = (next + 1) % n;
                }
                st.mp3_idx = next;
            } else if forward {
                st.mp3_idx = (st.mp3_idx + 1) % n;
            } else {
                st.mp3_idx = (st.mp3_idx + n - 1) % n;
            }
            start_current_source(st, show_mini_toast);
        }
        RadioSource::WebFm => {
            let n = st.web_stations.len();
            if n == 0 {
                return;
            }
            if forward {
                st.web_idx = (st.web_idx + 1) % n;
            } else {
                st.web_idx = (st.web_idx + n - 1) % n;
            }
            start_current_source(st, show_mini_toast);
        }
        RadioSource::ViceFm => {
            let n = st.vice_stations.len();
            if n == 0 {
                st.status_line = "Enter a vehicle or put on earbuds to tune Vice City FM".to_string();
                return;
            }
            let cur_pos = st
                .vice_cur_engine_idx
                .and_then(|ei| st.vice_stations.iter().position(|s| s.index == ei));
            let next_pos = match (cur_pos, forward) {
                (Some(p), true) => (p + 1) % n,
                (Some(p), false) => (p + n - 1) % n,
                (None, _) => 0,
            };
            let target = st.vice_stations[next_pos].clone();
            st.vice_manual_mute = false;
            sync_gate_and_game_mute(st);
            st.pending_vice_retune = Some(target.ptr);
            st.status_line = format!("Tuning Vice City FM -> {}", target.name);
            if show_mini_toast && !overlay::is_visible() {
                overlay::show_toast("VICE CITY FM", target.name, target.freq_label);
            }
        }
    }
}

fn switch_source(st: &mut RadioModState, next_src: RadioSource, show_mini_toast: bool) {
    if st.source == next_src {
        return;
    }
    st.source = next_src;
    st.list_cursor = 0;
    st.list_scroll = 0;
    start_current_source(st, show_mini_toast);
}

fn adjust_volume(st: &mut RadioModState, delta: i32, show_mini_toast: bool) {
    let nv = (st.volume as i32 + delta).clamp(5, 100) as u8;
    st.volume = nv;
    if let Some(audio) = AUDIO.get() {
        audio.set_volume(nv);
    }
    st.status_line = format!("Master Volume: {nv}%");
    if show_mini_toast && !overlay::is_visible() {
        overlay::show_toast(
            format!("{}  VOL {}%", st.source.short_label(), nv),
            current_title_brief(st),
            if st.user_paused { "PAUSED" } else { "PLAYING" },
        );
    }
}

fn rescan_media(st: &mut RadioModState, quiet: bool) {
    let cur_path = st.tracks.get(st.mp3_idx).map(|t| t.path.clone());
    st.tracks = scan_mp3_folder(&st.mp3_dir);
    st.web_stations = load_stations_conf(&st.stations_conf);
    st.last_mp3_mtime = folder_mtime(&st.mp3_dir);

    if let Some(cp) = cur_path {
        if let Some(pos) = st.tracks.iter().position(|t| t.path == cp) {
            st.mp3_idx = pos;
        } else if st.mp3_idx >= st.tracks.len() {
            st.mp3_idx = 0;
        }
    }
    if st.web_idx >= st.web_stations.len() {
        st.web_idx = 0;
    }
    if !quiet {
        st.status_line = format!(
            "Rescanned: {} track(s) in mp3/ | {} live stations",
            st.tracks.len(),
            st.web_stations.len()
        );
        log_line(&format!("[SCAN] {}", st.status_line));
    }
}

fn current_title_brief(st: &RadioModState) -> String {
    match st.source {
        RadioSource::Mp3 => st
            .tracks
            .get(st.mp3_idx)
            .map(|t| t.display_name.clone())
            .unwrap_or_else(|| "No MP3s Loaded".to_string()),
        RadioSource::WebFm => st
            .web_stations
            .get(st.web_idx)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "No Web Stations".to_string()),
        RadioSource::ViceFm => st
            .vice_cur_engine_idx
            .and_then(|ei| st.vice_stations.iter().find(|s| s.index == ei))
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Vice City Radio OFF".to_string()),
    }
}

// ---------------------------------------------------------------------------
// In-Game Multi-File MP3 Importer (Non-blocking Windows File Picker)
// ---------------------------------------------------------------------------

fn launch_in_game_track_picker(mp3_dir: PathBuf) {
    if PICKER_OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("gta6-radio-picker".to_string())
        .spawn(move || {
            let result = run_file_picker_and_copy(&mp3_dir);
            if let Some(mtx) = PENDING_IMPORT_MSG.get() {
                if let Ok(mut slot) = mtx.lock() {
                    *slot = Some(result);
                }
            }
            PICKER_OPEN.store(false, Ordering::SeqCst);
        });
}

fn run_file_picker_and_copy(mp3_dir: &Path) -> (String, bool) {
    let filter_str = "Audio Files (*.mp3;*.wav;*.ogg;*.flac;*.m4a;*.aac)\0*.mp3;*.wav;*.ogg;*.flac;*.m4a;*.aac\0All Files (*.*)\0*.*\0\0";
    let filter_w: Vec<u16> = filter_str.encode_utf16().collect();
    let title_w = to_wide("Vice Deck — Select MP3 / Audio Tracks to Add");
    let mut file_buf = vec![0u16; 32768];

    let mut ofn: OPENFILENAMEW = unsafe { zeroed() };
    ofn.lStructSize = core::mem::size_of::<OPENFILENAMEW>() as DWORD;
    ofn.hwndOwner = null_mut();
    ofn.lpstrFilter = filter_w.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as DWORD;
    ofn.lpstrTitle = title_w.as_ptr();
    ofn.Flags = OFN_EXPLORER
        | OFN_ALLOWMULTISELECT
        | OFN_FILEMUSTEXIST
        | OFN_PATHMUSTEXIST
        | OFN_NOCHANGEDIR;

    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return (
            "Import cancelled — or drop files directly into mods/gta6_radio/mp3/".to_string(),
            false,
        );
    }

    // Parse single-file or multi-file double-NUL buffer
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < file_buf.len() && file_buf[i] != 0 {
        let start = i;
        while i < file_buf.len() && file_buf[i] != 0 {
            i += 1;
        }
        parts.push(String::from_utf16_lossy(&file_buf[start..i]));
        i += 1;
    }

    let mut src_paths: Vec<PathBuf> = Vec::new();
    if parts.len() == 1 {
        src_paths.push(PathBuf::from(&parts[0]));
    } else if parts.len() > 1 {
        let base_dir = PathBuf::from(&parts[0]);
        for name in &parts[1..] {
            src_paths.push(base_dir.join(name));
        }
    }

    let mut copied = 0usize;
    for src in src_paths {
        let Some(fname) = src.file_name() else {
            continue;
        };
        let dst = mp3_dir.join(fname);
        if std::fs::copy(&src, &dst).is_ok() {
            copied += 1;
        }
    }

    if copied > 0 {
        log_line(&format!("[ADD] Imported {copied} track(s) into {}", mp3_dir.display()));
        (format!("Added {copied} new track(s) to mods/gta6_radio/mp3/!"), true)
    } else {
        ("No audio files were copied".to_string(), false)
    }
}

fn open_mp3_folder_in_explorer(mp3_dir: &Path) {
    let op = to_wide("open");
    let dir_w = to_wide(&mp3_dir.to_string_lossy());
    unsafe {
        ShellExecuteW(null_mut(), op.as_ptr(), dir_w.as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

// ---------------------------------------------------------------------------
// List Model & UI Snapshot Builder
// ---------------------------------------------------------------------------

fn list_len_for_source(st: &RadioModState) -> usize {
    match st.source {
        RadioSource::Mp3 => st.tracks.len() + 3, // tracks + [+Add] + [Open Folder] + [Rescan]
        RadioSource::WebFm => st.web_stations.len() + 1, // stations + [Reload stations.conf]
        RadioSource::ViceFm => st.vice_stations.len() + 1, // [RADIO OFF] + built-in stations
    }
}

fn build_list_rows(st: &RadioModState) -> Vec<ListRow> {
    let mut rows = Vec::new();
    match st.source {
        RadioSource::Mp3 => {
            for (i, t) in st.tracks.iter().enumerate() {
                rows.push(ListRow {
                    badge: format!("TRK {:02}", i + 1),
                    title: t.display_name.clone(),
                    detail: t.ext_tag.clone(),
                    is_active: i == st.mp3_idx && !st.user_paused,
                    is_action: false,
                });
            }
            rows.push(ListRow {
                badge: "+ IMPORT".to_string(),
                title: "Add MP3 / Audio Tracks from PC...".to_string(),
                detail: "FILE PICKER".to_string(),
                is_active: false,
                is_action: true,
            });
            rows.push(ListRow {
                badge: "FOLDER".to_string(),
                title: "Open mods/gta6_radio/mp3/ Folder".to_string(),
                detail: "DRAG & DROP".to_string(),
                is_active: false,
                is_action: true,
            });
            rows.push(ListRow {
                badge: "RESCAN".to_string(),
                title: "Rescan MP3 Folder & stations.conf".to_string(),
                detail: "REFRESH".to_string(),
                is_active: false,
                is_action: true,
            });
        }
        RadioSource::WebFm => {
            for (i, s) in st.web_stations.iter().enumerate() {
                rows.push(ListRow {
                    badge: s.freq.clone(),
                    title: s.name.clone(),
                    detail: s.genre.clone(),
                    is_active: i == st.web_idx && !st.user_paused,
                    is_action: false,
                });
            }
            rows.push(ListRow {
                badge: "RELOAD".to_string(),
                title: "Reload stations.conf".to_string(),
                detail: "REFRESH".to_string(),
                is_active: false,
                is_action: true,
            });
        }
        RadioSource::ViceFm => {
            rows.push(ListRow {
                badge: "OFF".to_string(),
                title: "Vice City Radio OFF (Mute Built-In Radio)".to_string(),
                detail: "MUTE".to_string(),
                is_active: st.vice_manual_mute || st.vice_cur_engine_idx.is_none(),
                is_action: false,
            });
            for s in &st.vice_stations {
                rows.push(ListRow {
                    badge: s.freq_label.clone(),
                    title: s.name.clone(),
                    detail: format!("CH {:02}", s.index + 1),
                    is_active: !st.vice_manual_mute && st.vice_cur_engine_idx == Some(s.index),
                    is_action: false,
                });
            }
        }
    }
    rows
}

fn clamp_list_scroll(st: &mut RadioModState) {
    let total = list_len_for_source(st);
    if total == 0 {
        st.list_cursor = 0;
        st.list_scroll = 0;
        return;
    }
    if st.list_cursor >= total {
        st.list_cursor = total - 1;
    }
    if st.list_cursor < st.list_scroll {
        st.list_scroll = st.list_cursor;
    } else if st.list_cursor >= st.list_scroll + VISIBLE_LIST_ROWS {
        st.list_scroll = st.list_cursor + 1 - VISIBLE_LIST_ROWS;
    }
    let max_scroll = total.saturating_sub(VISIBLE_LIST_ROWS);
    if st.list_scroll > max_scroll {
        st.list_scroll = max_scroll;
    }
}

fn push_ui_snapshot(st: &mut RadioModState, controller_active: bool) {
    clamp_list_scroll(st);
    let tel = AUDIO
        .get()
        .map(|a| a.snapshot())
        .unwrap_or_default();

    let gated_paused = st.source != RadioSource::ViceFm && !st.user_paused && st.auto_gate && !st.gate.allowed();

    let (big_readout, now_playing, sub_info, is_live_stream) = match st.source {
        RadioSource::Mp3 => {
            let n = st.tracks.len();
            let readout = if n > 0 {
                format!("USB {:02}/{:02}", (st.mp3_idx + 1).min(n), n)
            } else {
                "USB EMPTY".to_string()
            };
            let title = st
                .tracks
                .get(st.mp3_idx)
                .map(|t| t.display_name.clone())
                .unwrap_or_else(|| "Drop MP3s into mods/gta6_radio/mp3/".to_string());
            let sub = if !tel.last_error.is_empty() {
                tel.last_error.clone()
            } else if gated_paused {
                "Auto-paused on foot — enter car, wear earbuds, or toggle GATE:ON".to_string()
            } else if st.shuffle {
                "USB MP3 DECK  |  SHUFFLE ON  |  48kHz STEREO".to_string()
            } else {
                "USB MP3 DECK  |  SEQUENTIAL  |  48kHz STEREO".to_string()
            };
            (readout, title, sub, false)
        }
        RadioSource::WebFm => {
            let s = st.web_stations.get(st.web_idx);
            let readout = s.map(|x| x.freq.clone()).unwrap_or_else(|| "WEB FM".to_string());
            let title = s
                .map(|x| x.name.clone())
                .unwrap_or_else(|| "No stations in stations.conf".to_string());
            let sub = if !tel.last_error.is_empty() {
                tel.last_error.clone()
            } else if !tel.stream_title.is_empty() {
                format!("Now Playing: {}", tel.stream_title)
            } else if gated_paused {
                "Auto-muted on foot — enter car, wear earbuds, or toggle GATE:ON".to_string()
            } else {
                s.map(|x| x.genre.clone()).unwrap_or_default()
            };
            (readout, title, sub, true)
        }
        RadioSource::ViceFm => {
            let cur = st
                .vice_cur_engine_idx
                .and_then(|ei| st.vice_stations.iter().find(|s| s.index == ei));
            let readout = cur
                .map(|c| c.freq_label.clone())
                .unwrap_or_else(|| "VICE OFF".to_string());
            let title = cur
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "Standard Vice City Radio (Select Channel Below)".to_string());
            let sub = if st.gate.allowed() {
                "Built-in GTA VI radio UNMUTED — select any Vice City channel below".to_string()
            } else {
                "Built-in GTA VI radio UNMUTED — enter a vehicle or turn on earbuds".to_string()
            };
            (readout, title, sub, true)
        }
    };

    let eq_bars = if st.source == RadioSource::ViceFm && st.vice_cur_engine_idx.is_some() && st.gate.allowed() {
        // Gentle ambient wave animation on OLED when built-in Vice FM is live
        let mut bars = [0u8; 16];
        for (i, b) in bars.iter_mut().enumerate() {
            let phase = (st.scroll_tick as f32 * 0.25) + (i as f32 * 0.55);
            *b = (28.0 + phase.sin().abs() * 38.0) as u8;
        }
        bars
    } else if tel.is_playing && !gated_paused && !st.user_paused {
        tel.eq_bars
    } else {
        [0; 16]
    };

    let rows = build_list_rows(st);
    st.scroll_tick = st.scroll_tick.wrapping_add(1);

    overlay::update_snapshot(RadioSnapshot {
        source: st.source,
        is_playing: tel.is_playing && !gated_paused && !st.user_paused,
        is_paused: st.user_paused,
        is_buffering: tel.is_buffering,
        is_gated_paused: gated_paused,
        in_vehicle: st.gate.in_vehicle,
        earbuds: st.gate.earbuds,
        auto_gate: st.auto_gate,
        shuffle: st.shuffle,
        volume: st.volume,
        big_readout,
        now_playing,
        sub_info,
        pos_secs: tel.pos_secs,
        dur_secs: tel.dur_secs,
        is_live_stream,
        eq_bars,
        focus_zone: st.focus_zone,
        ctrl_idx: st.ctrl_idx % DECK_CONTROLS.len(),
        list_rows: rows,
        list_cursor: st.list_cursor,
        list_scroll: st.list_scroll,
        status_line: st.status_line.clone(),
        controller_active,
        scroll_tick: st.scroll_tick,
    });
}

// ---------------------------------------------------------------------------
// Input Handling & Menu Actions
// ---------------------------------------------------------------------------

fn key_edge(st: &mut RadioModState, vk: i32, slot: usize) -> bool {
    let down = (raw_async_key_state(vk) as u16 & 0x8000) != 0;
    let was = st.prev_keys[slot];
    st.prev_keys[slot] = down;
    down && !was
}

fn activate_focused(st: &mut RadioModState) {
    let t = now_ms();
    if t.saturating_sub(st.last_activate_ms) < 140 {
        return;
    }
    st.last_activate_ms = t;
    match st.focus_zone {
        FocusZone::Controls => {
            let ctl = DECK_CONTROLS[st.ctrl_idx % DECK_CONTROLS.len()];
            match ctl {
                DeckControl::Prev => skip_track_or_station(st, false, false),
                DeckControl::PlayPause => toggle_play_pause(st, false),
                DeckControl::Next => skip_track_or_station(st, true, false),
                DeckControl::Source => {
                    let next = st.source.next();
                    switch_source(st, next, false);
                }
                DeckControl::Shuffle => {
                    st.shuffle = !st.shuffle;
                    st.status_line = format!("MP3 Shuffle: {}", if st.shuffle { "ON" } else { "OFF" });
                }
                DeckControl::GateMode => {
                    st.auto_gate = !st.auto_gate;
                    sync_gate_and_game_mute(st);
                    st.status_line = if st.auto_gate {
                        "Car/Earbuds Auto-Gate: ON (pauses on foot)".to_string()
                    } else {
                        "Car/Earbuds Auto-Gate: OFF (plays anywhere!)".to_string()
                    };
                }
                DeckControl::VolDown => adjust_volume(st, -10, false),
                DeckControl::VolUp => adjust_volume(st, 10, false),
                DeckControl::AddTracks => {
                    st.status_line = "Opening file picker to import tracks into mods/gta6_radio/mp3/...".to_string();
                    launch_in_game_track_picker(st.mp3_dir.clone());
                }
            }
        }
        FocusZone::List => match st.source {
            RadioSource::Mp3 => {
                let n = st.tracks.len();
                if st.list_cursor < n {
                    st.mp3_idx = st.list_cursor;
                    start_current_source(st, false);
                } else if st.list_cursor == n {
                    st.status_line = "Opening Windows file picker — choose MP3/WAV/OGG/FLAC/M4A files...".to_string();
                    launch_in_game_track_picker(st.mp3_dir.clone());
                } else if st.list_cursor == n + 1 {
                    st.status_line = format!("Opening folder: {}", st.mp3_dir.display());
                    open_mp3_folder_in_explorer(&st.mp3_dir);
                } else {
                    rescan_media(st, false);
                }
            }
            RadioSource::WebFm => {
                let n = st.web_stations.len();
                if st.list_cursor < n {
                    st.web_idx = st.list_cursor;
                    start_current_source(st, false);
                } else {
                    rescan_media(st, false);
                }
            }
            RadioSource::ViceFm => {
                if st.list_cursor == 0 {
                    st.vice_manual_mute = true;
                    sync_gate_and_game_mute(st);
                    st.status_line = "Vice City FM -> MUTED".to_string();
                } else if let Some(s) = st.vice_stations.get(st.list_cursor - 1).cloned() {
                    st.vice_manual_mute = false;
                    sync_gate_and_game_mute(st);
                    st.pending_vice_retune = Some(s.ptr);
                    st.status_line = format!("Tuning Vice City FM -> {}", s.name);
                }
            }
        },
    }
}

extern "C" fn on_game_tick() {
    let base = IMAGE_BASE.load(Ordering::Relaxed);
    if base == 0 {
        return;
    }
    let frame = FRAME_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
    if frame == 1 && !OVERLAY_BOOTED.swap(true, Ordering::SeqCst) {
        overlay::start_overlay_thread();
        let has_pad = trainer_page().is_some();
        log_line(&format!(
            "[TICK] Vice Deck DX-6 active (controller_bridge={has_pad})"
        ));
    }

    let Some(mtx) = STATE.get() else {
        return;
    };
    let Ok(mut st) = mtx.try_lock() else {
        return;
    };

    let t_ms = now_ms();

    // Execute any pending native Vice City FM retune safely on the game tick thread
    if let Some(target_ptr) = st.pending_vice_retune.take() {
        let ok = unsafe { retune_vice_station(base, target_ptr) };
        if !ok {
            st.status_line = "Enter a vehicle or put on earbuds first to retune Vice City FM".to_string();
        }
    }

    // Check if background in-game file picker finished importing tracks
    if let Some(pmtx) = PENDING_IMPORT_MSG.get() {
        if let Ok(mut slot) = pmtx.try_lock() {
            if let Some((msg, did_copy)) = slot.take() {
                if did_copy {
                    rescan_media(&mut st, true);
                    st.source = RadioSource::Mp3;
                    if !st.tracks.is_empty() && st.user_paused {
                        start_current_source(&mut st, true);
                    }
                }
                st.status_line = msg;
            }
        }
    }

    // Auto-advance to next MP3 track when current file finishes naturally
    if st.source == RadioSource::Mp3 && !st.user_paused && st.active_gen != 0 {
        if let Some(audio) = AUDIO.get() {
            let fin = audio.snapshot().finished_gen;
            if fin == st.active_gen && fin != st.last_handled_finish_gen {
                st.last_handled_finish_gen = fin;
                skip_track_or_station(&mut st, true, true);
            }
        }
    }

    // Poll car/earbuds gate + built-in Vice City station list every 200ms
    if t_ms.saturating_sub(LAST_POLL_MS.load(Ordering::Relaxed)) >= 200 {
        LAST_POLL_MS.store(t_ms, Ordering::Relaxed);
        let new_gate = read_gate_state(base);
        if new_gate != st.gate {
            st.gate = new_gate;
            sync_gate_and_game_mute(&mut st);
            log_line(&format!(
                "[GATE] in_vehicle={} earbuds={} auto_gate={}",
                new_gate.in_vehicle, new_gate.earbuds, st.auto_gate
            ));
        }
        if st.vice_stations.is_empty() || st.source == RadioSource::ViceFm {
            let vs = read_vice_stations(base);
            if !vs.is_empty() {
                st.vice_stations = vs;
            }
        }
        st.vice_cur_engine_idx = unsafe { get_current_vice_station(base) }.map(|(_, idx)| idx);
    }

    // Auto-detect new MP3s dropped into `mods/gta6_radio/mp3/` every 2.5 seconds!
    if t_ms.saturating_sub(LAST_SCAN_MS.load(Ordering::Relaxed)) >= 2500 {
        LAST_SCAN_MS.store(t_ms, Ordering::Relaxed);
        let mtime = folder_mtime(&st.mp3_dir);
        if mtime != st.last_mp3_mtime {
            let before = st.tracks.len();
            rescan_media(&mut st, true);
            let after = st.tracks.len();
            if after != before {
                st.status_line = format!("Auto-detected folder change: {after} track(s) in mp3/");
                log_line(&format!("[WATCH] mp3/ changed: {before} -> {after} tracks"));
            }
        }
    }

    // Controller bridge (`LARP_TRAINER=1`)
    let tp = trainer_page();
    let pad_now = tp.map(|p| p.buttons.load(Ordering::Acquire)).unwrap_or(0);
    let pad_edge = pad_now & !st.prev_pad;
    st.prev_pad = pad_now;

    // Keyboard edges (read via saved original GetAsyncKeyState so our IAT blocker hides them from GTA VI)
    let k_toggle_br = key_edge(&mut st, VK_OEM_4, 0); // '['
    let k_toggle_f10 = key_edge(&mut st, VK_F10, 1); // F10
    let k_up = key_edge(&mut st, VK_UP, 2);
    let k_down = key_edge(&mut st, VK_DOWN, 3);
    let k_left = key_edge(&mut st, VK_LEFT, 4);
    let k_right = key_edge(&mut st, VK_RIGHT, 5);
    let k_enter = key_edge(&mut st, VK_RETURN, 6);
    let k_space = key_edge(&mut st, VK_SPACE, 7);
    let k_back = key_edge(&mut st, VK_BACK, 8);
    let k_esc = key_edge(&mut st, VK_ESCAPE, 9);
    let k_tab = key_edge(&mut st, VK_TAB, 10);
    let k_prev = key_edge(&mut st, VK_F6, 11);
    let k_play = key_edge(&mut st, VK_F7, 12);
    let k_next = key_edge(&mut st, VK_F8, 13);
    let k_src = key_edge(&mut st, VK_OEM_5, 14); // '\'
    let k_vdown = key_edge(&mut st, VK_NEXT, 15); // PageDown
    let k_vup = key_edge(&mut st, VK_PRIOR, 16); // PageUp

    // Open/Close Car Radio: '[' or F10 or LB + D-Pad Down (does NOT conflict with Real Estate's RB + Down / ']')
    let pad_toggle = ((pad_now & PAD_LB) != 0) && ((pad_edge & PAD_DOWN) != 0);
    let mut visible = overlay::is_visible();
    let mut interacted = false;

    if k_toggle_br || k_toggle_f10 || pad_toggle {
        visible = overlay::toggle_visible();
        if !visible {
            SUPPRESS_KEYS_UNTIL_MS.store(t_ms.saturating_add(280), Ordering::Release);
        }
        interacted = true;
        log_line(&format!("[UI] Car radio visible={visible}"));
    } else if visible {
        let close = k_back || k_esc || (pad_edge & PAD_B) != 0;
        let tab_next = k_tab || (pad_edge & PAD_RB) != 0;
        let tab_prev = (pad_edge & PAD_LB) != 0 && (pad_now & PAD_DOWN) == 0;
        let go_up = k_up || (pad_edge & PAD_UP) != 0;
        let go_down = k_down || (pad_edge & PAD_DOWN) != 0;
        let go_left = k_left || (pad_edge & PAD_LEFT) != 0;
        let go_right = k_right || (pad_edge & PAD_RIGHT) != 0;
        let select = k_enter || k_space || (pad_edge & PAD_A) != 0;

        if close {
            overlay::set_visible(false);
            SUPPRESS_KEYS_UNTIL_MS.store(t_ms.saturating_add(280), Ordering::Release);
            visible = false;
            interacted = true;
        } else if tab_next {
            let next = st.source.next();
            switch_source(&mut st, next, false);
            interacted = true;
        } else if tab_prev {
            let prev = st.source.prev();
            switch_source(&mut st, prev, false);
            interacted = true;
        } else if go_up {
            match st.focus_zone {
                FocusZone::Controls => {
                    let n = list_len_for_source(&st);
                    if n > 0 {
                        st.focus_zone = FocusZone::List;
                        st.list_cursor = n - 1;
                    }
                }
                FocusZone::List => {
                    if st.list_cursor == 0 {
                        st.focus_zone = FocusZone::Controls;
                    } else {
                        st.list_cursor -= 1;
                    }
                }
            }
            interacted = true;
        } else if go_down {
            match st.focus_zone {
                FocusZone::Controls => {
                    if list_len_for_source(&st) > 0 {
                        st.focus_zone = FocusZone::List;
                        st.list_cursor = 0;
                    }
                }
                FocusZone::List => {
                    let n = list_len_for_source(&st);
                    if st.list_cursor + 1 >= n {
                        st.focus_zone = FocusZone::Controls;
                    } else {
                        st.list_cursor += 1;
                    }
                }
            }
            interacted = true;
        } else if go_left {
            match st.focus_zone {
                FocusZone::Controls => {
                    let n = DECK_CONTROLS.len();
                    st.ctrl_idx = (st.ctrl_idx + n - 1) % n;
                }
                FocusZone::List => {
                    st.list_cursor = st.list_cursor.saturating_sub(VISIBLE_LIST_ROWS);
                }
            }
            interacted = true;
        } else if go_right {
            match st.focus_zone {
                FocusZone::Controls => {
                    let n = DECK_CONTROLS.len();
                    st.ctrl_idx = (st.ctrl_idx + 1) % n;
                }
                FocusZone::List => {
                    let max_i = list_len_for_source(&st).saturating_sub(1);
                    st.list_cursor = (st.list_cursor + VISIBLE_LIST_ROWS).min(max_i);
                }
            }
            interacted = true;
        } else if select {
            activate_focused(&mut st);
            interacted = true;
        }
    }

    // Quick driving hotkeys work whether menu is open or closed!
    if k_prev {
        skip_track_or_station(&mut st, false, true);
        interacted = true;
    } else if k_play {
        toggle_play_pause(&mut st, true);
        interacted = true;
    } else if k_next {
        skip_track_or_station(&mut st, true, true);
        interacted = true;
    } else if k_src {
        let next = st.source.next();
        switch_source(&mut st, next, true);
        interacted = true;
    } else if k_vdown {
        adjust_volume(&mut st, -10, true);
        interacted = true;
    } else if k_vup {
        adjust_volume(&mut st, 10, true);
        interacted = true;
    }

    // Coexistence-safe trainer controller hold:
    // Only assert menu_open=1 while OUR menu is visible, and only clear to 0 on close edge
    // so we never clobber another mod menu (like gta6_realestate.dll).
    if let Some(page) = tp {
        if visible {
            st.heartbeat_seq = st.heartbeat_seq.wrapping_add(1);
            page.heartbeat.store(st.heartbeat_seq, Ordering::Release);
            page.menu_open.store(1, Ordering::Release);
        } else if st.was_visible {
            page.menu_open.store(0, Ordering::Release);
        }
    }
    st.was_visible = visible;

    // Refresh faceplate OLED at ~12 Hz while visible (smooth animated EQ bars + marquee + scrubber!)
    if visible && (interacted || t_ms.saturating_sub(LAST_UI_MS.load(Ordering::Relaxed)) >= 80) {
        LAST_UI_MS.store(t_ms, Ordering::Relaxed);
        push_ui_snapshot(&mut st, tp.is_some());
    }
}

fn find_game_image() -> Option<(usize, String)> {
    for (base, path) in list_modules() {
        let matches_name = path.contains("larp-image-")
            || path.contains("victory-image-")
            || path.contains("game_scarlett_master");
        if !matches_name {
            continue;
        }
        let Some(sz) = get_pe_size_of_image(base) else {
            continue;
        };
        if sz < 0x0a00_0000 {
            continue;
        }
        if !is_readable(base + VERIFY_FPS_FN_RVA, VERIFY_FPS_FN_BYTES.len()) {
            continue;
        }
        let sig = unsafe {
            core::slice::from_raw_parts(
                (base + VERIFY_FPS_FN_RVA) as *const u8,
                VERIFY_FPS_FN_BYTES.len(),
            )
        };
        if sig == VERIFY_FPS_FN_BYTES {
            return Some((base, path));
        }
    }
    None
}

fn worker_main() {
    std::thread::sleep(Duration::from_millis(300));
    init_state();

    // Hook host executable's user32!GetAsyncKeyState IAT so menu navigation keys (Arrows, Enter,
    // Space, Tab, Backspace, Esc) NEVER leak into GTA VI while the car radio faceplate is open!
    match unsafe {
        hook::hook_host_iat(
            "user32.dll",
            "GetAsyncKeyState",
            hooked_get_async_key_state as *const () as usize,
        )
    } {
        Ok(orig) => {
            ORIG_GET_ASYNC_KEY_STATE.store(orig, Ordering::Release);
            log_line(&format!(
                "Installed host GetAsyncKeyState IAT input blocker (orig={orig:#x})"
            ));
        }
        Err(e) => {
            log_line(&format!("Host GetAsyncKeyState IAT hook skipped: {e}"));
        }
    }

    let mut found = None;
    for _ in 0..900 {
        if let Some(m) = find_game_image() {
            found = Some(m);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let Some((base, path)) = found else {
        log_line("TIMEOUT: GTA VI image not detected after 90s; idling safely.");
        return;
    };

    log_line(&format!("Detected GTA VI image: base={base:#x} path={path}"));
    IMAGE_BASE.store(base, Ordering::SeqCst);

    // Wait briefly so any earlier mod (e.g. gta6_realestate.dll) finishes its StartFrame patch
    // and we chain cleanly on top of it!
    std::thread::sleep(Duration::from_millis(2400));

    let (set_ok, get_ok) = install_mute_hooks(base);
    if set_ok > 0 || get_ok > 0 {
        log_line(&format!(
            "Installed direct built-in radio auto-mute hooks (radio_vol={set_ok}/11, player_vol={get_ok}/4)"
        ));
    } else {
        log_line("Built-in radio volume sites already hooked by host larp — using Z:\\tmp\\gta6-radio-mute-game bridge");
    }

    match unsafe {
        hook::install_chain_call_after_hook(base, MAIN_TICK_CALL_RVA, MAIN_TICK_EXPECTED, on_game_tick)
    } {
        Ok((tramp, chained)) => log_line(&format!(
            "Installed StartFrame hook at +{MAIN_TICK_CALL_RVA:#x} -> trampoline {tramp:#x} (chained={chained})"
        )),
        Err(e) => log_line(&format!("StartFrame hook skipped safely: {e}")),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn DllMain(hmodule: HMODULE, reason: DWORD, _reserved: LPVOID) -> BOOL {
    match reason {
        DLL_PROCESS_ATTACH => {
            SELF_MODULE.store(hmodule as usize, Ordering::SeqCst);
            unsafe {
                DisableThreadLibraryCalls(hmodule);
            }
            let _ = std::thread::Builder::new()
                .name("gta6-radio-init".to_string())
                .spawn(worker_main);
            1
        }
        DLL_PROCESS_DETACH => {
            set_game_radio_muted(false);
            if let Some(audio) = AUDIO.get() {
                audio.stop();
            }
            1
        }
        _ => 1,
    }
}
