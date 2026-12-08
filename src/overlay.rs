//! Vice Deck DX-6 — Double-DIN Car Radio Faceplate GDI Overlay for GTA VI.
//!
//! Renders a non-activating, double-buffered Win32 GDI car stereo head unit centered near
//! the bottom of the game window (dashboard position), plus a compact mini-HUD toast when
//! using quick driving hotkeys while the faceplate is closed.

use core::mem::zeroed;
use core::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::winapi::{
    rgb, to_wide, BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreatePen, CreateSolidBrush, CreateWindowExW, DefWindowProcW, DeleteDC, DeleteObject,
    DestroyWindow, DispatchMessageW, DrawTextW, Ellipse, EndPaint, EnumWindows, FillRect,
    FrameRect, GetCurrentProcessId, GetLastError, GetModuleHandleW, GetWindowRect,
    GetWindowThreadProcessId, InvalidateRect, IsWindowVisible, PeekMessageW, RegisterClassExW,
    RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    TranslateMessage, BOOL, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, COLORREF, DEFAULT_CHARSET,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DWORD,
    FF_MODERN, FF_SWISS, FIXED_PITCH, FW_BOLD, FW_NORMAL, FW_SEMIBOLD, GWLP_HWNDPARENT, HDC, HFONT,
    HWND, HWND_TOPMOST, HTTRANSPARENT, LPARAM, LRESULT, MSG, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
    PM_REMOVE, PS_SOLID, RECT, SRCCOPY, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOZORDER,
    SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TRANSPARENT_BK, UINT, VARIABLE_PITCH, WM_DESTROY,
    WM_ERASEBKGND, WM_NCHITTEST, WM_PAINT, WNDCLASSEXW, WPARAM, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

const DECK_W: i32 = 660;
const DECK_H: i32 = 478;
const TOAST_W: i32 = 430;
const TOAST_H: i32 = 62;
pub const VISIBLE_LIST_ROWS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum RadioSource {
    #[default]
    Mp3,
    WebFm,
    ViceFm,
}

impl RadioSource {
    pub fn next(self) -> Self {
        match self {
            Self::Mp3 => Self::WebFm,
            Self::WebFm => Self::ViceFm,
            Self::ViceFm => Self::Mp3,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Mp3 => Self::ViceFm,
            Self::WebFm => Self::Mp3,
            Self::ViceFm => Self::WebFm,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Mp3 => "USB MP3",
            Self::WebFm => "WEB FM",
            Self::ViceFm => "VICE FM",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FocusZone {
    #[default]
    Controls,
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeckControl {
    Prev,
    PlayPause,
    Next,
    Source,
    Shuffle,
    GateMode,
    VolDown,
    VolUp,
    AddTracks,
}

pub const DECK_CONTROLS: &[DeckControl] = &[
    DeckControl::Prev,
    DeckControl::PlayPause,
    DeckControl::Next,
    DeckControl::Source,
    DeckControl::Shuffle,
    DeckControl::GateMode,
    DeckControl::VolDown,
    DeckControl::VolUp,
    DeckControl::AddTracks,
];

#[derive(Clone, Debug)]
pub struct ListRow {
    pub badge: String,
    pub title: String,
    pub detail: String,
    pub is_active: bool,
    pub is_action: bool,
}

#[derive(Clone, Debug)]
pub struct RadioSnapshot {
    pub source: RadioSource,
    pub is_playing: bool,
    pub is_paused: bool,
    pub is_buffering: bool,
    pub is_gated_paused: bool,
    pub in_vehicle: bool,
    pub earbuds: bool,
    pub auto_gate: bool,
    pub shuffle: bool,
    pub volume: u8,
    pub big_readout: String,    // e.g. "105.9 FM" or "USB 03/08" or "VICE CH 04"
    pub now_playing: String,    // scrolling main title
    pub sub_info: String,       // genre / ICY stream title / status
    pub pos_secs: u32,
    pub dur_secs: u32,
    pub is_live_stream: bool,
    pub eq_bars: [u8; 16],
    pub focus_zone: FocusZone,
    pub ctrl_idx: usize,
    pub list_rows: Vec<ListRow>,
    pub list_cursor: usize,
    pub list_scroll: usize,
    pub status_line: String,
    pub controller_active: bool,
    pub scroll_tick: u32,
}

impl Default for RadioSnapshot {
    fn default() -> Self {
        Self {
            source: RadioSource::Mp3,
            is_playing: false,
            is_paused: true,
            is_buffering: false,
            is_gated_paused: false,
            in_vehicle: false,
            earbuds: false,
            auto_gate: true,
            shuffle: false,
            volume: 75,
            big_readout: "USB MP3".to_string(),
            now_playing: "VICE DECK DX-6 READY".to_string(),
            sub_info: "Press [ or F10 or LB+Down to open car radio".to_string(),
            pos_secs: 0,
            dur_secs: 0,
            is_live_stream: false,
            eq_bars: [0; 16],
            focus_zone: FocusZone::Controls,
            ctrl_idx: 1, // Play/Pause
            list_rows: Vec::new(),
            list_cursor: 0,
            list_scroll: 0,
            status_line: "Drop MP3s into mods/gta6_radio/mp3/ or hit [+ADD]".to_string(),
            controller_active: false,
            scroll_tick: 0,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct ToastState {
    badge: String,
    title: String,
    sub: String,
    until: Option<Instant>,
}

static OVERLAY_VISIBLE: AtomicBool = AtomicBool::new(false);
static OVERLAY_DIRTY: AtomicBool = AtomicBool::new(true);
static OVERLAY_STARTED: AtomicBool = AtomicBool::new(false);
static OVERLAY_STATE: OnceLock<Mutex<RadioSnapshot>> = OnceLock::new();
static TOAST_STATE: OnceLock<Mutex<ToastState>> = OnceLock::new();

fn state_lock() -> &'static Mutex<RadioSnapshot> {
    OVERLAY_STATE.get_or_init(|| Mutex::new(RadioSnapshot::default()))
}

fn toast_lock() -> &'static Mutex<ToastState> {
    TOAST_STATE.get_or_init(|| Mutex::new(ToastState::default()))
}

pub fn start_overlay_thread() {
    if OVERLAY_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = state_lock();
    let _ = toast_lock();
    let _ = std::thread::Builder::new()
        .name("gta6-radio-overlay".to_string())
        .spawn(overlay_thread_main);
}

pub fn set_visible(vis: bool) {
    OVERLAY_VISIBLE.store(vis, Ordering::SeqCst);
    OVERLAY_DIRTY.store(true, Ordering::SeqCst);
}

pub fn toggle_visible() -> bool {
    let next = !OVERLAY_VISIBLE.load(Ordering::SeqCst);
    OVERLAY_VISIBLE.store(next, Ordering::SeqCst);
    OVERLAY_DIRTY.store(true, Ordering::SeqCst);
    next
}

pub fn is_visible() -> bool {
    OVERLAY_VISIBLE.load(Ordering::Relaxed)
}

pub fn update_snapshot(snap: RadioSnapshot) {
    if let Ok(mut g) = state_lock().try_lock() {
        *g = snap;
        OVERLAY_DIRTY.store(true, Ordering::Relaxed);
    }
}

pub fn show_toast(badge: impl Into<String>, title: impl Into<String>, sub: impl Into<String>) {
    if let Ok(mut t) = toast_lock().lock() {
        t.badge = badge.into();
        t.title = title.into();
        t.sub = sub.into();
        t.until = Some(Instant::now() + Duration::from_millis(3200));
        OVERLAY_DIRTY.store(true, Ordering::Relaxed);
    }
}

fn is_toast_active() -> bool {
    toast_lock()
        .lock()
        .ok()
        .and_then(|t| t.until)
        .is_some_and(|u| Instant::now() < u)
}

// ---------------------------------------------------------------------------
// GDI Drawing Helpers
// ---------------------------------------------------------------------------

fn fill_solid(hdc: HDC, l: i32, t: i32, r: i32, b: i32, color: COLORREF) {
    let rc = RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    unsafe {
        let br = CreateSolidBrush(color);
        if !br.is_null() {
            FillRect(hdc, &rc, br);
            DeleteObject(br);
        }
    }
}

fn frame_solid(hdc: HDC, l: i32, t: i32, r: i32, b: i32, color: COLORREF) {
    let rc = RECT {
        left: l,
        top: t,
        right: r,
        bottom: b,
    };
    unsafe {
        let br = CreateSolidBrush(color);
        if !br.is_null() {
            FrameRect(hdc, &rc, br);
            DeleteObject(br);
        }
    }
}

fn round_box(
    hdc: HDC,
    l: i32,
    t: i32,
    r: i32,
    b: i32,
    rad: i32,
    fill: COLORREF,
    border: COLORREF,
    border_w: i32,
) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, border_w, border);
        let old_br = SelectObject(hdc, br);
        let old_pen = SelectObject(hdc, pen);
        RoundRect(hdc, l, t, r, b, rad, rad);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        DeleteObject(br);
        DeleteObject(pen);
    }
}

fn draw_circle(hdc: HDC, cx: i32, cy: i32, r: i32, fill: COLORREF, border: COLORREF) {
    unsafe {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_br = SelectObject(hdc, br);
        let old_pen = SelectObject(hdc, pen);
        Ellipse(hdc, cx - r, cy - r, cx + r, cy + r);
        SelectObject(hdc, old_br);
        SelectObject(hdc, old_pen);
        DeleteObject(br);
        DeleteObject(pen);
    }
}

fn draw_text(
    hdc: HDC,
    font: HFONT,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    color: COLORREF,
    flags: UINT,
    text: &str,
) {
    let wide = to_wide(text);
    let mut rc = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    unsafe {
        let old = SelectObject(hdc, font);
        SetTextColor(hdc, color);
        DrawTextW(
            hdc,
            wide.as_ptr(),
            (wide.len().saturating_sub(1)) as i32,
            &mut rc,
            flags | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        SelectObject(hdc, old);
    }
}

fn make_mono_font(height: i32, bold: bool) -> HFONT {
    let face = to_wide("Consolas");
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            if bold { FW_BOLD } else { FW_NORMAL },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            FIXED_PITCH | FF_MODERN,
            face.as_ptr(),
        )
    }
}

fn make_ui_font(height: i32, weight: i32) -> HFONT {
    let face = to_wide("Segoe UI");
    unsafe {
        CreateFontW(
            height,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            VARIABLE_PITCH | FF_SWISS,
            face.as_ptr(),
        )
    }
}

fn fmt_mmss(secs: u32) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn marquee_slice(s: &str, max_chars: usize, tick: u32) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        return s.to_string();
    }
    let gap = "   ***   ";
    let padded: Vec<char> = format!("{s}{gap}").chars().collect();
    let offset = ((tick / 3) as usize) % padded.len();
    let mut out = String::with_capacity(max_chars + 4);
    for i in 0..max_chars {
        out.push(padded[(offset + i) % padded.len()]);
    }
    out
}

// ---------------------------------------------------------------------------
// Double-DIN Car Radio Faceplate Painter
// ---------------------------------------------------------------------------

fn paint_deck(screen_hdc: HDC) {
    let snap = state_lock().lock().map(|g| g.clone()).unwrap_or_default();

    let mem_dc = unsafe { CreateCompatibleDC(screen_hdc) };
    let bmp = unsafe { CreateCompatibleBitmap(screen_hdc, DECK_W, DECK_H) };
    let old_bmp = if !mem_dc.is_null() && !bmp.is_null() {
        unsafe { SelectObject(mem_dc, bmp) }
    } else {
        null_mut()
    };
    let hdc = if !mem_dc.is_null() && !bmp.is_null() {
        mem_dc
    } else {
        screen_hdc
    };

    // Vice City Neon + Brushed Gunmetal Car Stereo Palette
    let chassis_outer = rgb(58, 66, 82);
    let chassis_bg = rgb(18, 21, 28);
    let bezel_dark = rgb(12, 14, 20);
    let oled_bg = rgb(7, 11, 19);
    let oled_border = rgb(40, 140, 185);
    let cyan = rgb(52, 232, 255);
    let magenta = rgb(255, 78, 178);
    let gold = rgb(255, 204, 72);
    let green = rgb(74, 236, 138);
    let red = rgb(246, 82, 92);
    let text_hi = rgb(242, 246, 255);
    let text_mid = rgb(164, 178, 202);
    let text_dim = rgb(98, 110, 132);
    let btn_bg = rgb(28, 33, 44);
    let btn_border = rgb(56, 65, 84);
    let btn_focus = rgb(36, 82, 128);
    let row_bg = rgb(15, 19, 28);
    let row_alt = rgb(19, 24, 34);
    let row_sel = rgb(28, 60, 96);

    let source_accent = match snap.source {
        RadioSource::Mp3 => cyan,
        RadioSource::WebFm => magenta,
        RadioSource::ViceFm => gold,
    };

    unsafe {
        SetBkMode(hdc, TRANSPARENT_BK);
    }

    // Outer gunmetal chassis + neon Vice City top accent bar
    fill_solid(hdc, 0, 0, DECK_W, DECK_H, chassis_outer);
    fill_solid(hdc, 2, 2, DECK_W - 2, DECK_H - 2, chassis_bg);
    fill_solid(hdc, 2, 2, DECK_W / 2, 5, cyan);
    fill_solid(hdc, DECK_W / 2, 2, DECK_W - 2, 5, magenta);

    // 4 subtle car-stereo mounting screws in corners
    for &(sx, sy) in &[
        (11, 13),
        (DECK_W - 11, 13),
        (11, DECK_H - 11),
        (DECK_W - 11, DECK_H - 11),
    ] {
        draw_circle(hdc, sx, sy, 4, rgb(42, 48, 60), rgb(84, 94, 112));
    }

    let f_brand = make_ui_font(15, FW_BOLD);
    let f_big = make_mono_font(26, true);
    let f_title = make_ui_font(17, FW_BOLD);
    let f_btn = make_mono_font(13, true);
    let f_row = make_ui_font(14, FW_SEMIBOLD);
    let f_small = make_mono_font(12, false);
    let f_tiny = make_mono_font(11, true);

    // -----------------------------------------------------------------------
    // 1. TOP FACEPLATE BAR (Brand + Power LED + 3 Source Band Pills + Car/Buds LED)
    // -----------------------------------------------------------------------
    let led_col = if snap.is_playing {
        green
    } else if snap.is_buffering || snap.is_gated_paused {
        gold
    } else {
        red
    };
    draw_circle(hdc, 28, 22, 5, led_col, rgb(255, 255, 255));
    draw_text(hdc, f_brand, 38, 13, 145, 20, text_hi, DT_LEFT, "VICE DECK DX-6");

    // 3 Source Mode Pills: [MP3] [WEB FM] [VICE FM]
    let pills = [
        (RadioSource::Mp3, "USB MP3", cyan),
        (RadioSource::WebFm, "WEB FM", magenta),
        (RadioSource::ViceFm, "VICE FM", gold),
    ];
    let mut px = 194;
    for &(src, label, col) in &pills {
        let active = snap.source == src;
        let pw = 88;
        round_box(
            hdc,
            px,
            11,
            px + pw,
            34,
            6,
            if active { rgb(26, 42, 64) } else { bezel_dark },
            if active { col } else { btn_border },
            if active { 2 } else { 1 },
        );
        draw_text(
            hdc,
            f_tiny,
            px,
            15,
            pw,
            16,
            if active { col } else { text_dim },
            DT_CENTER,
            label,
        );
        px += pw + 6;
    }

    // Car / Earbuds & Gate status badge (top right)
    let env_txt = if snap.in_vehicle {
        "IN CAR"
    } else if snap.earbuds {
        "EARBUDS"
    } else {
        "ON FOOT"
    };
    let env_col = if snap.in_vehicle || snap.earbuds {
        green
    } else if !snap.auto_gate {
        cyan
    } else {
        text_dim
    };
    let gate_txt = if snap.auto_gate { "AUTO" } else { "FREE" };
    round_box(hdc, 488, 11, DECK_W - 22, 34, 6, bezel_dark, btn_border, 1);
    draw_text(
        hdc,
        f_tiny,
        494,
        15,
        82,
        16,
        env_col,
        DT_LEFT,
        &format!("● {env_txt}"),
    );
    draw_text(
        hdc,
        f_tiny,
        578,
        15,
        54,
        16,
        if snap.auto_gate { gold } else { cyan },
        DT_RIGHT,
        gate_txt,
    );

    // -----------------------------------------------------------------------
    // 2. RECESSED OLED / VFD HEAD-UNIT DISPLAY SCREEN
    // -----------------------------------------------------------------------
    let scr_l = 16;
    let scr_t = 42;
    let scr_r = DECK_W - 16;
    let scr_b = 172;
    round_box(hdc, scr_l, scr_t, scr_r, scr_b, 8, oled_bg, oled_border, 1);
    // Subtle top glow line inside OLED
    fill_solid(hdc, scr_l + 6, scr_t + 2, scr_r - 6, scr_t + 4, source_accent);

    // Left panel of OLED: Frequency/Mode + Scrolling Track + Subtitle + Progress/Live bar
    draw_text(
        hdc,
        f_big,
        scr_l + 14,
        scr_t + 10,
        240,
        30,
        source_accent,
        DT_LEFT,
        &snap.big_readout,
    );

    // Playback state pill next to big readout
    let state_txt = if snap.is_buffering {
        "TUNING..."
    } else if snap.is_gated_paused {
        "GATE PAUSE"
    } else if snap.is_paused && snap.source != RadioSource::ViceFm {
        "PAUSED"
    } else if snap.is_playing || snap.source == RadioSource::ViceFm {
        if snap.is_live_stream { "LIVE ON AIR" } else { "PLAYING" }
    } else {
        "STANDBY"
    };
    let state_col = if snap.is_playing || snap.source == RadioSource::ViceFm {
        green
    } else if snap.is_buffering || snap.is_gated_paused {
        gold
    } else {
        text_mid
    };
    draw_text(
        hdc,
        f_tiny,
        scr_l + 258,
        scr_t + 18,
        120,
        16,
        state_col,
        DT_RIGHT,
        state_txt,
    );

    // Scrolling Now Playing title
    let display_title = marquee_slice(&snap.now_playing, 37, snap.scroll_tick);
    draw_text(
        hdc,
        f_title,
        scr_l + 14,
        scr_t + 46,
        368,
        24,
        text_hi,
        DT_LEFT,
        &display_title,
    );

    // Subtitle / ICY stream title / artist info
    draw_text(
        hdc,
        f_small,
        scr_l + 14,
        scr_t + 72,
        368,
        18,
        text_mid,
        DT_LEFT,
        &snap.sub_info,
    );

    // Progress scrubber (MP3) or Signal / Stereo bar (WEB FM / VICE FM)
    let bar_l = scr_l + 14;
    let bar_r = scr_l + 378;
    let bar_y = scr_t + 104;
    if !snap.is_live_stream && snap.source == RadioSource::Mp3 {
        let pos_s = fmt_mmss(snap.pos_secs);
        let dur_s = if snap.dur_secs > 0 {
            fmt_mmss(snap.dur_secs)
        } else {
            "--:--".to_string()
        };
        draw_text(hdc, f_small, bar_l, bar_y - 3, 44, 16, cyan, DT_LEFT, &pos_s);
        draw_text(hdc, f_small, bar_r - 44, bar_y - 3, 44, 16, text_mid, DT_RIGHT, &dur_s);
        let track_l = bar_l + 48;
        let track_r = bar_r - 48;
        fill_solid(hdc, track_l, bar_y + 2, track_r, bar_y + 8, rgb(28, 36, 52));
        let frac = if snap.dur_secs > 0 {
            (snap.pos_secs as f32 / snap.dur_secs as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_x = track_l + (((track_r - track_l) as f32) * frac) as i32;
        if fill_x > track_l {
            fill_solid(hdc, track_l, bar_y + 2, fill_x, bar_y + 8, cyan);
        }
        draw_circle(hdc, fill_x.clamp(track_l, track_r), bar_y + 5, 5, text_hi, cyan);
    } else {
        // Stereo FM Signal Indicator
        let sig_txt = if snap.source == RadioSource::ViceFm {
            "STEREO  |  VICE CITY FM BAND  |  DIRECT TUNER"
        } else if snap.is_buffering {
            "SEEKING SIGNAL...  |  INTERNET FM STREAM"
        } else {
            "STEREO  |  HD STREAM  |  ICY LIVE METADATA"
        };
        draw_text(hdc, f_tiny, bar_l, bar_y - 1, bar_r - bar_l, 16, source_accent, DT_LEFT, sig_txt);
    }

    // Divider inside OLED between text and EQ+Knob
    fill_solid(hdc, scr_l + 392, scr_t + 12, scr_l + 394, scr_b - 12, rgb(28, 42, 62));

    // Right panel of OLED: 16-Bar Live Spectrum Equalizer
    let eq_l = scr_l + 404;
    let eq_b = scr_b - 18;
    let eq_h = 84;
    let bar_w = 6;
    let bar_gap = 3;
    draw_text(hdc, f_tiny, eq_l, scr_t + 10, 144, 14, text_dim, DT_LEFT, "SPECTRUM ANALYZER");

    for (i, &val) in snap.eq_bars.iter().enumerate() {
        let bx = eq_l + (i as i32) * (bar_w + bar_gap);
        // Draw 10 discrete LED segments per bar
        let active_segs = ((val as i32) * 10 + 50) / 100;
        for seg in 0..10 {
            let sy_b = eq_b - seg * 8;
            let sy_t = sy_b - 5;
            let lit = seg < active_segs;
            let col = if !lit {
                rgb(18, 25, 38)
            } else if seg >= 8 {
                gold
            } else if seg >= 5 {
                magenta
            } else {
                cyan
            };
            fill_solid(hdc, bx, sy_t, bx + bar_w, sy_b, col);
        }
        let _ = eq_h;
    }

    // Rotary Volume Knob on far right of OLED
    let knob_cx = scr_r - 40;
    let knob_cy = scr_t + 62;
    draw_circle(hdc, knob_cx, knob_cy, 26, rgb(32, 38, 52), source_accent);
    draw_circle(hdc, knob_cx, knob_cy, 19, rgb(18, 22, 30), rgb(70, 82, 104));
    // Glowing pointer dot around the knob rim based on volume (0..100 -> -135°..+135°)
    let angle_deg = -135.0f32 + (snap.volume as f32 / 100.0) * 270.0;
    let rad = (angle_deg - 90.0).to_radians();
    let dot_x = knob_cx + (rad.cos() * 13.0) as i32;
    let dot_y = knob_cy + (rad.sin() * 13.0) as i32;
    draw_circle(hdc, dot_x, dot_y, 3, source_accent, text_hi);
    draw_text(
        hdc,
        f_tiny,
        knob_cx - 32,
        scr_t + 96,
        64,
        16,
        text_hi,
        DT_CENTER,
        &format!("VOL {}%", snap.volume),
    );

    // -----------------------------------------------------------------------
    // 3. TACTILE CAR-STEREO TRANSPORT CONTROL DECK
    // -----------------------------------------------------------------------
    let ctrl_y = 182;
    let ctrl_h = 34;
    let controls_meta: [(DeckControl, &str, i32, bool); 9] = [
        (DeckControl::Prev, "|<<", 56, false),
        (
            DeckControl::PlayPause,
            if snap.is_paused { "> PLAY" } else { "|| PAUSE" },
            86,
            snap.is_playing,
        ),
        (DeckControl::Next, ">>|", 56, false),
        (DeckControl::Source, "SRC", 58, false),
        (
            DeckControl::Shuffle,
            if snap.shuffle { "SHUF*" } else { "SHUF" },
            64,
            snap.shuffle,
        ),
        (
            DeckControl::GateMode,
            if snap.auto_gate { "GATE:CAR" } else { "GATE:ON" },
            84,
            !snap.auto_gate,
        ),
        (DeckControl::VolDown, "VOL-", 58, false),
        (DeckControl::VolUp, "VOL+", 58, false),
        (DeckControl::AddTracks, "+ADD", 66, false),
    ];

    let mut cx = 16;
    for (idx, &(_ctl, label, w, lit)) in controls_meta.iter().enumerate() {
        let focused = snap.focus_zone == FocusZone::Controls && snap.ctrl_idx == idx;
        let bg_c = if focused {
            btn_focus
        } else if lit {
            rgb(24, 44, 58)
        } else {
            btn_bg
        };
        let bd_c = if focused {
            source_accent
        } else if lit {
            cyan
        } else {
            btn_border
        };
        round_box(
            hdc,
            cx,
            ctrl_y,
            cx + w,
            ctrl_y + ctrl_h,
            6,
            bg_c,
            bd_c,
            if focused { 2 } else { 1 },
        );
        draw_text(
            hdc,
            f_btn,
            cx,
            ctrl_y + 9,
            w,
            18,
            if focused {
                text_hi
            } else if lit {
                cyan
            } else {
                text_mid
            },
            DT_CENTER,
            label,
        );
        cx += w + 5;
    }

    // -----------------------------------------------------------------------
    // 4. TRACK / STATION SELECTOR DRAWER
    // -----------------------------------------------------------------------
    let list_l = 16;
    let list_t = 224;
    let list_r = DECK_W - 16;
    let list_b = 420;
    round_box(
        hdc,
        list_l,
        list_t,
        list_r,
        list_b,
        6,
        bezel_dark,
        if snap.focus_zone == FocusZone::List {
            source_accent
        } else {
            btn_border
        },
        1,
    );

    let drawer_hdr = match snap.source {
        RadioSource::Mp3 => format!(
            "USB MP3 LIBRARY  ({} TRACKS)  —  mods/gta6_radio/mp3/",
            snap.list_rows.iter().filter(|r| !r.is_action).count()
        ),
        RadioSource::WebFm => format!(
            "LIVE INTERNET RADIO  ({} STATIONS)  —  mods/gta6_radio/stations.conf",
            snap.list_rows.iter().filter(|r| !r.is_action).count()
        ),
        RadioSource::ViceFm => format!(
            "STANDARD VICE CITY RADIO  ({} CHANNELS)  —  NATIVE GAME TUNER",
            snap.list_rows.len().saturating_sub(1)
        ),
    };
    draw_text(
        hdc,
        f_tiny,
        list_l + 10,
        list_t + 6,
        list_r - list_l - 20,
        14,
        source_accent,
        DT_LEFT,
        &drawer_hdr,
    );

    let row_y0 = list_t + 24;
    let row_h = 27;
    let total = snap.list_rows.len();
    let start = snap.list_scroll.min(total.saturating_sub(1));
    let end = (start + VISIBLE_LIST_ROWS).min(total);

    if total == 0 {
        draw_text(
            hdc,
            f_row,
            list_l + 16,
            row_y0 + 36,
            list_r - list_l - 32,
            24,
            text_dim,
            DT_CENTER,
            "No tracks or stations found — hit [+ADD] or drop MP3s into mods/gta6_radio/mp3/",
        );
    } else {
        for (vis_i, row_idx) in (start..end).enumerate() {
            let row = &snap.list_rows[row_idx];
            let ry = row_y0 + (vis_i as i32) * (row_h + 1);
            let selected = snap.focus_zone == FocusZone::List && snap.list_cursor == row_idx;

            let bg_c = if selected {
                row_sel
            } else if vis_i % 2 == 0 {
                row_bg
            } else {
                row_alt
            };
            fill_solid(hdc, list_l + 6, ry, list_r - 16, ry + row_h, bg_c);
            if selected {
                fill_solid(hdc, list_l + 6, ry, list_l + 10, ry + row_h, source_accent);
            } else if row.is_active {
                fill_solid(hdc, list_l + 6, ry, list_l + 10, ry + row_h, green);
            }

            let badge_col = if row.is_active {
                green
            } else if row.is_action {
                gold
            } else if selected {
                source_accent
            } else {
                text_dim
            };
            let title_col = if selected {
                text_hi
            } else if row.is_active {
                green
            } else if row.is_action {
                gold
            } else {
                text_mid
            };

            let prefix = if row.is_active { "▶ " } else { "  " };
            draw_text(
                hdc,
                f_tiny,
                list_l + 14,
                ry + 7,
                84,
                16,
                badge_col,
                DT_LEFT,
                &format!("{prefix}{}", row.badge),
            );
            draw_text(
                hdc,
                f_row,
                list_l + 102,
                ry + 4,
                365,
                20,
                title_col,
                DT_LEFT,
                &row.title,
            );
            draw_text(
                hdc,
                f_small,
                list_l + 472,
                ry + 6,
                136,
                16,
                if selected { text_hi } else { text_dim },
                DT_RIGHT,
                &row.detail,
            );
        }

        // Scrollbar on right edge of drawer when list > VISIBLE_LIST_ROWS
        if total > VISIBLE_LIST_ROWS {
            let sb_x = list_r - 11;
            let sb_t = row_y0;
            let sb_h = (VISIBLE_LIST_ROWS as i32) * (row_h + 1) - 2;
            fill_solid(hdc, sb_x, sb_t, sb_x + 5, sb_t + sb_h, rgb(24, 30, 42));
            let thumb_h = ((sb_h * VISIBLE_LIST_ROWS as i32) / total as i32).max(18);
            let max_scroll = total - VISIBLE_LIST_ROWS;
            let thumb_y = sb_t + ((sb_h - thumb_h) * start as i32) / (max_scroll.max(1) as i32);
            fill_solid(hdc, sb_x, thumb_y, sb_x + 5, thumb_y + thumb_h, source_accent);
        }
    }

    // -----------------------------------------------------------------------
    // 5. FOOTER STATUS & CONTROLS BEZEL
    // -----------------------------------------------------------------------
    let foot_y = 426;
    fill_solid(hdc, 16, foot_y, DECK_W - 16, DECK_H - 12, bezel_dark);
    frame_solid(hdc, 16, foot_y, DECK_W - 16, DECK_H - 12, rgb(36, 44, 60));
    draw_text(
        hdc,
        f_small,
        24,
        foot_y + 5,
        DECK_W - 48,
        16,
        gold,
        DT_LEFT,
        &snap.status_line,
    );
    let hint = if snap.controller_active {
        "LB/RB: Source | D-Pad: Controls/Tracks | A: Select | B: Close | LB+Down: Toggle"
    } else {
        "Tab: Source | Arrows: Controls/Tracks | Enter: Select | F6/F7/F8: Prev/Play/Next | [ or F10: Close"
    };
    draw_text(
        hdc,
        f_tiny,
        24,
        foot_y + 22,
        DECK_W - 48,
        14,
        cyan,
        DT_LEFT,
        hint,
    );

    unsafe {
        DeleteObject(f_brand);
        DeleteObject(f_big);
        DeleteObject(f_title);
        DeleteObject(f_btn);
        DeleteObject(f_row);
        DeleteObject(f_small);
        DeleteObject(f_tiny);
        if !mem_dc.is_null() && !bmp.is_null() {
            BitBlt(screen_hdc, 0, 0, DECK_W, DECK_H, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
        }
    }
}

// ---------------------------------------------------------------------------
// Compact Driving Toast Painter (when deck is closed & quick hotkeys are used)
// ---------------------------------------------------------------------------

fn paint_toast(screen_hdc: HDC) {
    let toast = toast_lock().lock().map(|t| t.clone()).unwrap_or_default();

    let mem_dc = unsafe { CreateCompatibleDC(screen_hdc) };
    let bmp = unsafe { CreateCompatibleBitmap(screen_hdc, TOAST_W, TOAST_H) };
    let old_bmp = if !mem_dc.is_null() && !bmp.is_null() {
        unsafe { SelectObject(mem_dc, bmp) }
    } else {
        null_mut()
    };
    let hdc = if !mem_dc.is_null() && !bmp.is_null() {
        mem_dc
    } else {
        screen_hdc
    };

    let bg = rgb(14, 18, 26);
    let cyan = rgb(52, 232, 255);
    let magenta = rgb(255, 78, 178);
    let text_hi = rgb(242, 246, 255);
    let text_mid = rgb(164, 178, 202);

    unsafe {
        SetBkMode(hdc, TRANSPARENT_BK);
    }
    fill_solid(hdc, 0, 0, TOAST_W, TOAST_H, cyan);
    fill_solid(hdc, 2, 2, TOAST_W - 2, TOAST_H - 2, bg);
    fill_solid(hdc, 2, 2, 6, TOAST_H - 2, magenta);

    let f_badge = make_mono_font(12, true);
    let f_title = make_ui_font(16, FW_BOLD);
    let f_sub = make_mono_font(12, false);

    draw_text(hdc, f_badge, 14, 6, 120, 16, cyan, DT_LEFT, &toast.badge);
    draw_text(
        hdc,
        f_sub,
        140,
        6,
        TOAST_W - 154,
        16,
        text_mid,
        DT_RIGHT,
        &toast.sub,
    );
    draw_text(
        hdc,
        f_title,
        14,
        26,
        TOAST_W - 28,
        24,
        text_hi,
        DT_LEFT | DT_VCENTER,
        &toast.title,
    );

    unsafe {
        DeleteObject(f_badge);
        DeleteObject(f_title);
        DeleteObject(f_sub);
        if !mem_dc.is_null() && !bmp.is_null() {
            BitBlt(screen_hdc, 0, 0, TOAST_W, TOAST_H, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bmp);
            DeleteObject(bmp);
            DeleteDC(mem_dc);
        }
    }
}

// ---------------------------------------------------------------------------
// Win32 Overlay Window Lifecycle
// ---------------------------------------------------------------------------

struct EnumCtx {
    pid: DWORD,
    skip: HWND,
    found: HWND,
    best_area: i64,
}

unsafe extern "system" fn enum_game_win_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam as *mut EnumCtx) };
    if hwnd == ctx.skip {
        return 1;
    }
    let mut pid: DWORD = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    if pid != ctx.pid || unsafe { IsWindowVisible(hwnd) } == 0 {
        return 1;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc) } != 0 {
        let area = ((rc.right - rc.left) as i64) * ((rc.bottom - rc.top) as i64);
        if area > ctx.best_area && area >= 640 * 360 {
            ctx.best_area = area;
            ctx.found = hwnd;
        }
    }
    1
}

fn find_game_hwnd(skip: HWND) -> HWND {
    let mut ctx = EnumCtx {
        pid: unsafe { GetCurrentProcessId() },
        skip,
        found: null_mut(),
        best_area: 0,
    };
    unsafe { EnumWindows(enum_game_win_cb, (&mut ctx as *mut EnumCtx) as LPARAM) };
    ctx.found
}

fn compute_window_pos(game_hwnd: HWND, w: i32, h: i32) -> (i32, i32) {
    let mut rc = RECT::default();
    if !game_hwnd.is_null() && unsafe { GetWindowRect(game_hwnd, &mut rc) } != 0 {
        let gw = (rc.right - rc.left).max(w);
        let gh = (rc.bottom - rc.top).max(h);
        // Dashboard position: horizontally centered, sitting cleanly near the bottom
        let x = rc.left + (gw - w) / 2;
        let y = rc.top + gh - h - 26;
        return (x.max(8), y.max(8));
    }
    (630, 560)
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: UINT,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = unsafe { zeroed() };
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !hdc.is_null() {
                if OVERLAY_VISIBLE.load(Ordering::Relaxed) {
                    paint_deck(hdc);
                } else {
                    paint_toast(hdc);
                }
            }
            unsafe { EndPaint(hwnd, &ps) };
            0
        }
        WM_DESTROY => 0,
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn create_overlay_window(
    hinst: crate::winapi::HINSTANCE,
    class_name: &[u16],
    title: &[u16],
    w: i32,
    h: i32,
) -> HWND {
    unsafe {
        let game_hwnd = find_game_hwnd(null_mut());
        let (x, y) = compute_window_pos(game_hwnd, w, h);
        let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex_style,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            x,
            y,
            w,
            h,
            game_hwnd,
            null_mut(),
            hinst,
            null_mut(),
        );
        if hwnd.is_null() {
            crate::log_line(&format!(
                "[UI] CreateWindowExW failed (err={})",
                GetLastError()
            ));
            return null_mut();
        }
        if !game_hwnd.is_null() {
            SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, game_hwnd as isize);
        }
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(hwnd, null(), 0);
        hwnd
    }
}

fn destroy_overlay_window(hwnd: HWND) {
    unsafe {
        ShowWindow(hwnd, SW_HIDE);
        SetWindowPos(
            hwnd,
            null_mut(),
            -32000,
            -32000,
            0,
            0,
            SWP_HIDEWINDOW | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        DestroyWindow(hwnd);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WinMode {
    Hidden,
    Deck,
    Toast,
}

fn overlay_thread_main() {
    let class_name = to_wide("GTA6ViceDeckCarRadioV1");
    let title = to_wide("Vice Deck DX-6 Car Radio");
    unsafe {
        let hinst = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: core::mem::size_of::<WNDCLASSEXW>() as UINT,
            style: 0,
            lpfnWndProc: Some(overlay_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        let _ = RegisterClassExW(&wc);

        let mut hwnd: HWND = null_mut();
        let mut cur_mode = WinMode::Hidden;
        let mut msg: MSG = zeroed();

        loop {
            let want_mode = if OVERLAY_VISIBLE.load(Ordering::Acquire) {
                WinMode::Deck
            } else if is_toast_active() {
                WinMode::Toast
            } else {
                WinMode::Hidden
            };

            if want_mode != cur_mode {
                if !hwnd.is_null() {
                    destroy_overlay_window(hwnd);
                    hwnd = null_mut();
                }
                match want_mode {
                    WinMode::Deck => {
                        hwnd = create_overlay_window(hinst, &class_name, &title, DECK_W, DECK_H);
                    }
                    WinMode::Toast => {
                        hwnd = create_overlay_window(hinst, &class_name, &title, TOAST_W, TOAST_H);
                    }
                    WinMode::Hidden => {}
                }
                cur_mode = want_mode;
                OVERLAY_DIRTY.store(false, Ordering::Relaxed);
            } else if cur_mode != WinMode::Hidden
                && !hwnd.is_null()
                && OVERLAY_DIRTY.swap(false, Ordering::Relaxed)
            {
                InvalidateRect(hwnd, null(), 0);
            }

            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            std::thread::sleep(Duration::from_millis(33));
        }
    }
}
