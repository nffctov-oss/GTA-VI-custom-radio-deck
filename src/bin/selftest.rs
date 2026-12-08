//! Standalone Windows/Wine smoke test for Vice Deck audio engine (local MP3 + live HTTPS Web FM).
#![allow(dead_code)]

#[path = "../audio.rs"]
mod audio;
#[path = "../hook.rs"]
mod hook;
#[path = "../winapi.rs"]
mod winapi;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

static IAT_CALLED: AtomicBool = AtomicBool::new(false);
static ORIG_GAKS: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn test_gaks(vk: i32) -> i16 {
    IAT_CALLED.store(true, Ordering::SeqCst);
    if vk == 0x26 {
        return 0; // simulated block on VK_UP
    }
    let orig = ORIG_GAKS.load(Ordering::Relaxed);
    let f: unsafe extern "system" fn(i32) -> i16 = unsafe { core::mem::transmute(orig) };
    unsafe { f(vk) }
}

pub(crate) fn log_line(msg: &str) {
    println!("{msg}");
}

fn main() {
    // 0. Test PE IAT hook on user32.dll!GetAsyncKeyState
    let _ = unsafe { winapi::GetAsyncKeyState(0x26) }; // ensure import is referenced
    let orig = unsafe {
        hook::hook_host_iat("user32.dll", "GetAsyncKeyState", test_gaks as *const () as usize)
    }
    .expect("hook_host_iat failed");
    ORIG_GAKS.store(orig, Ordering::SeqCst);
    let res = unsafe { winapi::GetAsyncKeyState(0x26) };
    assert!(IAT_CALLED.load(Ordering::SeqCst), "IAT hook was not invoked!");
    assert_eq!(res, 0);
    println!("[TEST 0] PE IAT hook user32.dll!GetAsyncKeyState PASSED (orig={orig:#x})");
    let engine = audio::AudioEngine::start();
    engine.set_volume(35);
    engine.set_paused(false);
    engine.set_gated_off(false);

    // 1. Test local MP3 decoding + waveOut + EQ bars + duration
    let mp3 = PathBuf::from(r"Z:\home\nffctov\gta6-setup\gta6-radio\assets\mp3\G-Unit - Stunt 101.mp3");
    println!("[TEST 1] Playing local MP3: {}", mp3.display());
    engine.play_file(mp3);
    thread::sleep(Duration::from_millis(2200));
    let t1 = engine.snapshot();
    let eq_max1 = t1.eq_bars.iter().copied().max().unwrap_or(0);
    println!(
        "[TEST 1] playing={} buffering={} pos={}s dur={}s eq_max={} err='{}'",
        t1.is_playing, t1.is_buffering, t1.pos_secs, t1.dur_secs, eq_max1, t1.last_error
    );
    assert!(t1.is_playing && t1.last_error.is_empty(), "MP3 test failed: {t1:?}");

    // 2. Test live HTTPS SomaFM stream + ICY metadata + waveOut
    let soma = "https://ice1.somafm.com/vaporwaves-128-mp3";
    println!("[TEST 2] Streaming SomaFM Synthwave: {soma}");
    engine.play_stream(soma.to_string());
    thread::sleep(Duration::from_millis(3500));
    let t2 = engine.snapshot();
    let eq_max2 = t2.eq_bars.iter().copied().max().unwrap_or(0);
    println!(
        "[TEST 2] playing={} buffering={} icy_title='{}' eq_max={} err='{}'",
        t2.is_playing, t2.is_buffering, t2.stream_title, eq_max2, t2.last_error
    );
    assert!(t2.is_playing && t2.last_error.is_empty(), "SomaFM stream test failed: {t2:?}");

    // 3. Test live HTTPS Power 106 LA (redirecting StreamTheWorld MP3)
    let p106 = "https://playerservices.streamtheworld.com/api/livestream-redirect/KPWR.mp3";
    println!("[TEST 3] Streaming Power 106 LA: {p106}");
    engine.play_stream(p106.to_string());
    thread::sleep(Duration::from_millis(3500));
    let t3 = engine.snapshot();
    let eq_max3 = t3.eq_bars.iter().copied().max().unwrap_or(0);
    println!(
        "[TEST 3] playing={} buffering={} icy_title='{}' eq_max={} err='{}'",
        t3.is_playing, t3.is_buffering, t3.stream_title, eq_max3, t3.last_error
    );
    assert!(t3.is_playing && t3.last_error.is_empty(), "Power 106 stream test failed: {t3:?}");

    engine.stop();
    thread::sleep(Duration::from_millis(200));
    println!("[ALL TESTS PASSED]");
}
