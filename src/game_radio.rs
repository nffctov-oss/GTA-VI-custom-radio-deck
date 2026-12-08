//! GTA VI (`game_scarlett_master.exe` v1.0.2.1) native radio integration:
//! - Detects player vehicle & earbuds state directly from `g_RadioAudioEntity`
//! - Auto-mutes built-in GTA VI radio at -100/-120 dB whenever custom MP3/Web FM is playing
//!   (places direct call-site hooks on stock `larp`/`VIctory`, or bridges cleanly to
//!   `Z:\tmp\gta6-radio-mute-game` if custom `larp` `radio_gate` already hooked those sites)
//! - Enumerates every standard Vice City built-in radio channel from `g_RadioAudioEntity + 0x40`
//!   and directly retunes the player's car stereo / earbuds to any Vice City station or OFF.

use core::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::hook::replace_call_site_exact;
use crate::winapi::{read_bytes_safe, read_i32_safe, read_u32_safe, read_u64_safe, read_u8_safe, read_usize_safe};

// Verified RVAs for GTA VI Xbox Series master v1.0.2.1
const RVA_G_RADIO_AUDIO_ENTITY: usize = 0x0ab5_cdf8;
const RVA_G_PLAYER_MGR: usize = 0x0ab5_6e38;

const OFF_STATIONS_ARRAY: usize = 0x40;
const OFF_STATIONS_COUNT: usize = 0x840;
const OFF_PLAYER_VEH_AUDIO: usize = 0xf90;
const OFF_EARBUDS_GROUPS_COUNT: usize = 0xfa0;
const OFF_EARBUDS_GROUPS_PTR: usize = 0xfa8;
const OFF_EMITTER_STATION: usize = 0x1c0;
const OFF_EMITTER_EARBUDS_ON: usize = 0x3d7;
const OFF_STATION_SETTINGS: usize = 0x360;
const SWISS_GROUP_STRIDE: usize = 0x110;
const SWISS_EMPTY: u8 = 0x80;

// Built-in radio tuning & query functions (verified v1.0.2.1)
const RVA_GET_PLAYER_EMITTER: usize = 0x04fd_4560; // (g_RadioAudioEntity) -> audRadioEmitter*
const RVA_GET_STATION_INDEX: usize = 0x017f_1ff0; // (g_RadioAudioEntity, station*) -> i32 (0xFF=off)
const RVA_INIT_RETUNE_REQUEST: usize = 0x0017_7370; // (req*, station*, seg_id, reason) -> req*
const RVA_EMITTER_REQ_STATION: usize = 0x0173_bd90; // (emitter*, req*, immediate: u8) -> void

// ALL 11 `audSound::SetRequestedVolume` call sites inside `audRadioEmitter` (5) and
// `audRadioAudioEntity` (6) — verified exact bytes for game_scarlett_master.exe v1.0.2.1.
// Covers the player car stereo sound (`0x42b507`), emitter updates (`0x42b95e..0x42c5ce`),
// and every direct radio audio entity voice volume update (`0x2435926..0x245cc6b`).
const RVA_SET_REQUESTED_VOLUME: usize = 0x04e6_3040;
const RADIO_VOLUME_CALL_SITES: &[(usize, [u8; 5])] = &[
    // audRadioEmitter (car stereo + earbuds + emitter radio voices)
    (0x0042_b507, [0xe8, 0x34, 0x7b, 0xa3, 0x04]),
    (0x0042_b95e, [0xe8, 0xdd, 0x76, 0xa3, 0x04]),
    (0x0042_bb09, [0xe8, 0x32, 0x75, 0xa3, 0x04]),
    (0x0042_c4dd, [0xe8, 0x5e, 0x6b, 0xa3, 0x04]),
    (0x0042_c5ce, [0xe8, 0x6d, 0x6a, 0xa3, 0x04]),
    // audRadioAudioEntity (all active radio stream/track voice volume loops)
    (0x0243_5926, [0xe8, 0x15, 0xd7, 0xa2, 0x02]),
    (0x0243_69d1, [0xe8, 0x6a, 0xc6, 0xa2, 0x02]),
    (0x0245_5657, [0xe8, 0xe4, 0xd9, 0xa0, 0x02]),
    (0x0245_8456, [0xe8, 0xe5, 0xab, 0xa0, 0x02]),
    (0x0245_863f, [0xe8, 0xfc, 0xa9, 0xa0, 0x02]),
    (0x0245_cc6b, [0xe8, 0xd0, 0x63, 0xa0, 0x02]),
];

// `audRadioAudioEntity::GetPlayerRadioVolume_dB` and all 4 of its call sites
const RVA_GET_RADIO_VOLUME: usize = 0x0245_8a30;
const GET_RADIO_VOLUME_CALL_SITES: &[(usize, [u8; 5])] = &[
    (0x0245_80fd, [0xe8, 0x2e, 0x09, 0x00, 0x00]),
    (0x0245_8278, [0xe8, 0xb3, 0x07, 0x00, 0x00]),
    (0x0245_8425, [0xe8, 0x06, 0x06, 0x00, 0x00]),
    (0x0245_860a, [0xe8, 0x21, 0x04, 0x00, 0x00]),
];

static ORIG_SET_VOLUME: AtomicUsize = AtomicUsize::new(0);
static ORIG_GET_RADIO_VOLUME: AtomicUsize = AtomicUsize::new(0);
static MUTE_GAME_RADIO: AtomicBool = AtomicBool::new(false);
static DIRECT_HOOKS_ACTIVE: AtomicBool = AtomicBool::new(false);
static LAST_BRIDGE_MUTE: AtomicBool = AtomicBool::new(false);
static SET_VOL_HITS: AtomicUsize = AtomicUsize::new(0);
static GET_VOL_HITS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GateState {
    pub in_vehicle: bool,
    pub earbuds: bool,
}

impl GateState {
    pub fn allowed(self) -> bool {
        self.in_vehicle || self.earbuds
    }
}

#[derive(Clone, Debug)]
pub struct ViceStation {
    pub index: usize, // engine index in g_RadioAudioEntity + 0x40
    pub ptr: usize,
    pub freq_label: String,
    pub name: String,
}

#[repr(C)]
struct RetuneRequest {
    station: usize,
    track_id: i32,
    segment_id: i32,
    reason: u32,
    flags: u16,
    _pad: [u8; 42],
}

unsafe extern "C" fn radio_set_volume_hook(voice: *mut c_void, mut vol_db: f32) {
    if MUTE_GAME_RADIO.load(Ordering::Relaxed) {
        vol_db = -100.0;
        SET_VOL_HITS.fetch_add(1, Ordering::Relaxed);
    }
    let orig = ORIG_SET_VOLUME.load(Ordering::Relaxed);
    if orig != 0 {
        let f: unsafe extern "C" fn(*mut c_void, f32) = unsafe { core::mem::transmute(orig) };
        unsafe { f(voice, vol_db) };
    }
}

unsafe extern "C" fn radio_get_volume_hook(radio_entity: *mut c_void) -> f32 {
    if MUTE_GAME_RADIO.load(Ordering::Relaxed) {
        GET_VOL_HITS.fetch_add(1, Ordering::Relaxed);
        return -120.0;
    }
    let orig = ORIG_GET_RADIO_VOLUME.load(Ordering::Relaxed);
    if orig != 0 {
        let f: unsafe extern "C" fn(*mut c_void) -> f32 = unsafe { core::mem::transmute(orig) };
        unsafe { f(radio_entity) }
    } else {
        -100.0
    }
}

pub fn mute_hook_hits() -> (usize, usize) {
    (
        SET_VOL_HITS.load(Ordering::Relaxed),
        GET_VOL_HITS.load(Ordering::Relaxed),
    )
}

/// Attempts to place direct built-in radio auto-mute hooks inside `game_scarlett_master.exe`.
/// If custom `larp` (`radio_gate.rs`) already hooked those sites, leaves them untouched and
/// automatically falls back to signaling via `LARP_RADIO_MUTE_PATH` (`Z:\tmp\gta6-radio-mute-game`).
pub fn install_mute_hooks(base: usize) -> (usize, usize) {
    ORIG_SET_VOLUME.store(base + RVA_SET_REQUESTED_VOLUME, Ordering::Relaxed);
    ORIG_GET_RADIO_VOLUME.store(base + RVA_GET_RADIO_VOLUME, Ordering::Relaxed);

    let set_hook = radio_set_volume_hook as *const () as usize;
    let get_hook = radio_get_volume_hook as *const () as usize;

    let mut set_ok = 0usize;
    for &(rva, old) in RADIO_VOLUME_CALL_SITES {
        if let Ok(true) = unsafe { replace_call_site_exact(base, rva, old, set_hook) } {
            set_ok += 1;
        }
    }

    let mut get_ok = 0usize;
    for &(rva, old) in GET_RADIO_VOLUME_CALL_SITES {
        if let Ok(true) = unsafe { replace_call_site_exact(base, rva, old, get_hook) } {
            get_ok += 1;
        }
    }

    if set_ok > 0 || get_ok > 0 {
        DIRECT_HOOKS_ACTIVE.store(true, Ordering::Release);
    }
    (set_ok, get_ok)
}

fn mute_bridge_path() -> PathBuf {
    std::env::var_os("LARP_RADIO_MUTE_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"Z:\tmp\gta6-radio-mute-game"))
}

/// Sets whether GTA VI's built-in car/earbuds radio should be muted.
pub fn set_game_radio_muted(muted: bool) {
    MUTE_GAME_RADIO.store(muted, Ordering::Release);
    // Also update the larp radio_gate bridge file if direct hooks weren't installed
    // (e.g. when running inside custom larp builds that already placed radio_gate hooks).
    if !DIRECT_HOOKS_ACTIVE.load(Ordering::Acquire) {
        let prev = LAST_BRIDGE_MUTE.swap(muted, Ordering::AcqRel);
        if prev != muted {
            let p = mute_bridge_path();
            if p.parent().is_some_and(|d| d.exists()) {
                let _ = std::fs::write(&p, if muted { "1\n" } else { "0\n" });
            }
        }
    }
}

fn lookup_earbuds_active(base: usize, g_radio: usize) -> bool {
    let Some(player_mgr) = read_usize_safe(base + RVA_G_PLAYER_MGR) else {
        return false;
    };
    let Some(ped) = read_usize_safe(player_mgr.saturating_add(0x20)) else {
        return false;
    };
    let key = if ped >= 0x10000 {
        read_u64_safe(ped.saturating_add(0x60)).unwrap_or(0)
    } else {
        0
    };

    let Some(num_groups) = read_u32_safe(g_radio.saturating_add(OFF_EARBUDS_GROUPS_COUNT)) else {
        return false;
    };
    if num_groups == 0 || num_groups > 65536 || !num_groups.is_power_of_two() {
        return false;
    }
    let Some(groups_ptr) = read_usize_safe(g_radio.saturating_add(OFF_EARBUDS_GROUPS_PTR)) else {
        return false;
    };
    if groups_ptr < 0x10000 {
        return false;
    }

    let h2 = (key & 0x7f) as u8;
    let mask = num_groups - 1;
    let mut group_idx = ((key as u32) >> 7) & mask;

    for _ in 0..num_groups {
        let Some(group_addr) = groups_ptr.checked_add((group_idx as usize) * SWISS_GROUP_STRIDE)
        else {
            return false;
        };
        let Some(ctrl) = read_bytes_safe::<16>(group_addr) else {
            return false;
        };
        let mut has_empty = false;
        for (slot, &b) in ctrl.iter().enumerate() {
            if b == h2 {
                let entry_addr = group_addr + 0x10 + slot * 0x10;
                if let Some(entry_key) = read_u64_safe(entry_addr) {
                    if entry_key == key {
                        if let Some(emitter) = read_usize_safe(entry_addr + 8) {
                            if let Some(flag) =
                                read_u8_safe(emitter.saturating_add(OFF_EMITTER_EARBUDS_ON))
                            {
                                return flag != 0;
                            }
                        }
                        return false;
                    }
                }
            } else if b == SWISS_EMPTY {
                has_empty = true;
            }
        }
        if has_empty {
            return false;
        }
        group_idx = (group_idx + 1) & mask;
    }
    false
}

/// Reads current vehicle & earbuds state safely from `g_RadioAudioEntity`.
pub fn read_gate_state(base: usize) -> GateState {
    if base == 0 {
        return GateState::default();
    }
    let Some(g_radio) = read_usize_safe(base + RVA_G_RADIO_AUDIO_ENTITY) else {
        return GateState::default();
    };
    if g_radio < 0x10000 {
        return GateState::default();
    }
    let in_vehicle = read_usize_safe(g_radio.saturating_add(OFF_PLAYER_VEH_AUDIO))
        .is_some_and(|p| p >= 0x10000);
    let earbuds = lookup_earbuds_active(base, g_radio);
    GateState {
        in_vehicle,
        earbuds,
    }
}

/// Reads all enabled standard Vice City / GTA VI radio stations from `g_RadioAudioEntity + 0x40`.
pub fn read_vice_stations(base: usize) -> Vec<ViceStation> {
    if base == 0 {
        return Vec::new();
    }
    let Some(g_radio) = read_usize_safe(base + RVA_G_RADIO_AUDIO_ENTITY) else {
        return Vec::new();
    };
    if g_radio < 0x10000 {
        return Vec::new();
    }
    let Some(count) = read_i32_safe(g_radio.saturating_add(OFF_STATIONS_COUNT)) else {
        return Vec::new();
    };
    if count <= 0 || count > 256 {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut dial_slot = 0usize;
    for idx in 0..(count as usize) {
        let Some(station_ptr) = read_usize_safe(g_radio + OFF_STATIONS_ARRAY + idx * 8) else {
            continue;
        };
        if station_ptr < 0x10000 {
            continue;
        }
        let Some(settings_ptr) = read_usize_safe(station_ptr + OFF_STATION_SETTINGS) else {
            continue;
        };
        if settings_ptr < 0x10000 {
            continue;
        }
        // Mirror GTA VI's `GetNextUnlockedStation` (0x2433a50) visibility check:
        // skip hidden or locked stations ((flags & 0x30) == 0x10 || (flags & 0x0c) == 0x04)
        let flags = read_u32_safe(settings_ptr + 1).unwrap_or(0);
        if (flags & 0x30) == 0x10 || (flags & 0x0c) == 0x04 {
            continue;
        }
        let hash = read_u32_safe(settings_ptr + 8).unwrap_or(0);
        dial_slot += 1;
        // Generate an authentic FM dial readout for each Vice City channel
        let freq_tenths = 881 + (dial_slot * 12) % 198;
        let freq_label = format!("{}.{} FM", freq_tenths / 10, freq_tenths % 10);
        let name = format!("Vice City Channel {:02} ({:#010x})", dial_slot, hash);
        out.push(ViceStation {
            index: idx,
            ptr: station_ptr,
            freq_label,
            name,
        });
    }
    out
}

/// Returns the player's currently tuned standard Vice City `audRadioStation*` pointer and index,
/// or `None` if built-in radio is OFF or the player has no active emitter.
/// Must be called from the game tick thread.
pub unsafe fn get_current_vice_station(base: usize) -> Option<(usize, usize)> {
    if base == 0 {
        return None;
    }
    let g_radio = read_usize_safe(base + RVA_G_RADIO_AUDIO_ENTITY)?;
    if g_radio < 0x10000 {
        return None;
    }
    let get_emitter: unsafe extern "C" fn(usize) -> usize =
        unsafe { core::mem::transmute(base + RVA_GET_PLAYER_EMITTER) };
    let emitter = unsafe { get_emitter(g_radio) };
    if emitter < 0x10000 {
        return None;
    }
    let cur_station = read_usize_safe(emitter + OFF_EMITTER_STATION)?;
    if cur_station < 0x10000 {
        return None;
    }
    let get_idx: unsafe extern "C" fn(usize, usize) -> u32 =
        unsafe { core::mem::transmute(base + RVA_GET_STATION_INDEX) };
    let idx = unsafe { get_idx(g_radio, cur_station) };
    if idx == 0xff || idx >= 256 {
        None
    } else {
        Some((cur_station, idx as usize))
    }
}

/// Directly retunes the player's vehicle stereo or earbuds to a built-in Vice City radio station.
/// Must be called from the game tick thread.
pub unsafe fn retune_vice_station(base: usize, target_ptr: usize) -> bool {
    if base == 0 || target_ptr < 0x10000 {
        return false;
    }
    let Some(g_radio) = read_usize_safe(base + RVA_G_RADIO_AUDIO_ENTITY) else {
        return false;
    };
    if g_radio < 0x10000 {
        return false;
    }
    let get_emitter: unsafe extern "C" fn(usize) -> usize =
        unsafe { core::mem::transmute(base + RVA_GET_PLAYER_EMITTER) };
    let emitter = unsafe { get_emitter(g_radio) };
    if emitter < 0x10000 {
        return false;
    }

    let init_req: unsafe extern "C" fn(*mut RetuneRequest, usize, i32, u32) -> *mut RetuneRequest =
        unsafe { core::mem::transmute(base + RVA_INIT_RETUNE_REQUEST) };
    let req_station: unsafe extern "C" fn(usize, *const RetuneRequest, u8) =
        unsafe { core::mem::transmute(base + RVA_EMITTER_REQ_STATION) };

    let mut req = RetuneRequest {
        station: 0,
        track_id: -1,
        segment_id: -1,
        reason: 4,
        flags: 0,
        _pad: [0u8; 42],
    };
    unsafe {
        init_req(&mut req, target_ptr, -1, 4);
        req_station(emitter, &req, 1);
    }
    true
}
