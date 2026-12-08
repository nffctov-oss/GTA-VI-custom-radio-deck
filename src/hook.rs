//! Chain-safe 5-byte `call rel32` site hooker with +/- 2 GiB trampoline allocation.
//!
//! Supports both:
//! - Chaining an existing `call rel32` site (so multiple mods like `gta6_realestate.dll` and
//!   `gta6_radio.dll` can both attach to `StartFrame` without stepping on each other).
//! - Direct replacement of a `call rel32` target (used for built-in radio volume auto-mute).

use core::ffi::c_void;
use core::ptr::null;

use crate::winapi::{
    is_readable, read_u32_safe, read_u64_safe, FlushInstructionCache, GetCurrentProcess,
    GetModuleHandleW, VirtualAlloc, VirtualProtect, MEM_COMMIT, MEM_RESERVE,
    PAGE_EXECUTE_READWRITE,
};

pub fn alloc_near(anchor: usize) -> Option<usize> {
    const STEP: usize = 0x1_0000;
    const MAX_DIST: usize = 0x5000_0000;

    let aligned = anchor & !(STEP - 1);
    let mut dist = STEP;
    while dist <= MAX_DIST {
        for candidate in [aligned.checked_sub(dist), aligned.checked_add(dist)]
            .into_iter()
            .flatten()
        {
            if candidate < 0x1000_0000 {
                continue;
            }
            let ptr = unsafe {
                VirtualAlloc(
                    candidate as *mut c_void,
                    0x1000,
                    MEM_COMMIT | MEM_RESERVE,
                    PAGE_EXECUTE_READWRITE,
                )
            };
            if !ptr.is_null() {
                let addr = ptr as usize;
                let delta = (addr as i128) - (anchor as i128);
                if delta.abs() < 0x7000_0000 {
                    return Some(addr);
                }
            }
        }
        dist += STEP;
    }
    None
}

unsafe fn patch_call_rel32(site: usize, target: usize) -> Result<(), String> {
    let rel = (target as i64)
        .checked_sub((site + 5) as i64)
        .and_then(|d| i32::try_from(d).ok())
        .ok_or_else(|| format!("target {target:#x} out of rel32 range from {site:#x}"))?;

    let mut patch = [0u8; 5];
    patch[0] = 0xe8;
    patch[1..5].copy_from_slice(&rel.to_le_bytes());

    let mut old_prot = 0u32;
    let ok = unsafe {
        VirtualProtect(
            site as *mut c_void,
            5,
            PAGE_EXECUTE_READWRITE,
            &mut old_prot,
        )
    };
    if ok == 0 {
        return Err(format!("VirtualProtect RWX failed at {site:#x}"));
    }

    unsafe {
        core::ptr::copy_nonoverlapping(patch.as_ptr(), site as *mut u8, 5);
        let mut ignored = 0u32;
        VirtualProtect(site as *mut c_void, 5, old_prot, &mut ignored);
        FlushInstructionCache(GetCurrentProcess(), site as *const c_void, 5);
    }
    Ok(())
}

/// Installs a chain-safe 5-byte `call rel32` hook at `base + call_rva`.
///
/// If the site matches `expected_bytes` OR is already a `call rel32` (`0xe8`) placed by
/// another mod (e.g. `gta6_realestate.dll`), decodes the existing target and calls it first,
/// then invokes `after_cb()` while preserving RAX.
pub unsafe fn install_chain_call_after_hook(
    base: usize,
    call_rva: usize,
    expected_bytes: [u8; 5],
    after_cb: extern "C" fn(),
) -> Result<(usize, bool), String> {
    let site = base + call_rva;
    let current = unsafe { core::slice::from_raw_parts(site as *const u8, 5) };
    let chained = current != expected_bytes;
    if current[0] != 0xe8 {
        return Err(format!(
            "unexpected opcode at +{call_rva:#x}: got {:02x?}, expected call rel32",
            current
        ));
    }

    let existing_rel = i32::from_le_bytes([current[1], current[2], current[3], current[4]]) as isize;
    let prev_target = (site + 5).wrapping_add(existing_rel as usize);

    let tramp = alloc_near(site)
        .ok_or_else(|| format!("failed to allocate trampoline near {site:#x}"))?;

    let mut code = [0u8; 43];
    // sub rsp, 0x28
    code[0..4].copy_from_slice(&[0x48, 0x83, 0xec, 0x28]);
    // mov rax, prev_target; call rax
    code[4..6].copy_from_slice(&[0x48, 0xb8]);
    code[6..14].copy_from_slice(&(prev_target as u64).to_le_bytes());
    code[14..16].copy_from_slice(&[0xff, 0xd0]);
    // mov [rsp+0x20], rax
    code[16..21].copy_from_slice(&[0x48, 0x89, 0x44, 0x24, 0x20]);
    // mov rax, after_cb; call rax
    code[21..23].copy_from_slice(&[0x48, 0xb8]);
    code[23..31].copy_from_slice(&(after_cb as usize as u64).to_le_bytes());
    code[31..33].copy_from_slice(&[0xff, 0xd0]);
    // mov rax, [rsp+0x20]; add rsp, 0x28; ret
    code[33..38].copy_from_slice(&[0x48, 0x8b, 0x44, 0x24, 0x20]);
    code[38..42].copy_from_slice(&[0x48, 0x83, 0xc4, 0x28]);
    code[42] = 0xc3;

    unsafe {
        core::ptr::copy_nonoverlapping(code.as_ptr(), tramp as *mut u8, code.len());
        FlushInstructionCache(GetCurrentProcess(), tramp as *const c_void, code.len());
        patch_call_rel32(site, tramp)?;
    }

    Ok((tramp, chained))
}

/// Replaces a 5-byte `call rel32` site (only if it matches `expected_bytes` exactly) with a
/// jump-trampoline to `hook_fn`. Returns `Ok(true)` if placed, `Ok(false)` if already patched.
pub unsafe fn replace_call_site_exact(
    base: usize,
    call_rva: usize,
    expected_bytes: [u8; 5],
    hook_fn: usize,
) -> Result<bool, String> {
    let site = base + call_rva;
    let current = unsafe { core::slice::from_raw_parts(site as *const u8, 5) };
    if current != expected_bytes {
        return Ok(false);
    }

    let tramp = alloc_near(site)
        .ok_or_else(|| format!("failed to allocate jump trampoline near {site:#x}"))?;

    // ff 25 00 00 00 00 <u64 abs_addr>  (jmp qword ptr [rip+0])
    let mut code = [0u8; 14];
    code[0..6].copy_from_slice(&[0xff, 0x25, 0x00, 0x00, 0x00, 0x00]);
    code[6..14].copy_from_slice(&(hook_fn as u64).to_le_bytes());

    unsafe {
        core::ptr::copy_nonoverlapping(code.as_ptr(), tramp as *mut u8, code.len());
        FlushInstructionCache(GetCurrentProcess(), tramp as *const c_void, code.len());
        patch_call_rel32(site, tramp)?;
    }
    Ok(true)
}

fn read_cstr_ascii(addr: usize, max_len: usize) -> Option<String> {
    let mut out = Vec::new();
    for i in 0..max_len {
        if !is_readable(addr + i, 1) {
            return None;
        }
        let b = unsafe { ((addr + i) as *const u8).read_volatile() };
        if b == 0 {
            break;
        }
        out.push(b);
    }
    String::from_utf8(out).ok()
}

/// Hooks an imported function in the host executable's (`larp.exe` / `victory.exe`) PE Import
/// Address Table (IAT) by DLL name and function name. Returns the original function pointer.
pub unsafe fn hook_host_iat(
    target_dll: &str,
    target_fn: &str,
    replacement: usize,
) -> Result<usize, String> {
    let base = unsafe { GetModuleHandleW(null()) } as usize;
    if base < 0x10000 {
        return Err("GetModuleHandleW(null) returned null".to_string());
    }
    let e_lfanew = read_u32_safe(base + 0x3c).ok_or("cannot read e_lfanew")? as usize;
    if read_u32_safe(base + e_lfanew) != Some(0x0000_4550) {
        return Err("host PE signature mismatch".to_string());
    }
    // PE32+ OptionalHeader starts at e_lfanew + 24; Import Directory (DataDirectory[1]) is at +120
    let import_rva = read_u32_safe(base + e_lfanew + 24 + 120).ok_or("cannot read import RVA")? as usize;
    if import_rva == 0 {
        return Err("host PE has no import table".to_string());
    }

    let mut desc = base + import_rva;
    for _ in 0..256 {
        let orig_first = read_u32_safe(desc).unwrap_or(0) as usize;
        let name_rva = read_u32_safe(desc + 12).unwrap_or(0) as usize;
        let first_thunk = read_u32_safe(desc + 16).unwrap_or(0) as usize;
        if name_rva == 0 && first_thunk == 0 {
            break;
        }
        if name_rva != 0 {
            if let Some(dll_name) = read_cstr_ascii(base + name_rva, 128) {
                if dll_name.eq_ignore_ascii_case(target_dll) {
                    let ilt_base = base + if orig_first != 0 { orig_first } else { first_thunk };
                    let iat_base = base + first_thunk;
                    for i in 0..2048usize {
                        let Some(entry) = read_u64_safe(ilt_base + i * 8) else {
                            break;
                        };
                        if entry == 0 {
                            break;
                        }
                        // Skip ordinal imports (bit 63 set)
                        if (entry & (1u64 << 63)) != 0 {
                            continue;
                        }
                        let fn_name_addr = base + (entry as usize) + 2;
                        if let Some(fn_name) = read_cstr_ascii(fn_name_addr, 128) {
                            if fn_name == target_fn {
                                let iat_slot = (iat_base + i * 8) as *mut usize;
                                let orig = unsafe { iat_slot.read_volatile() };
                                let mut old_prot = 0u32;
                                let ok = unsafe {
                                    VirtualProtect(
                                        iat_slot as *mut c_void,
                                        core::mem::size_of::<usize>(),
                                        PAGE_EXECUTE_READWRITE,
                                        &mut old_prot,
                                    )
                                };
                                if ok == 0 {
                                    return Err(format!("VirtualProtect failed on IAT slot {iat_slot:p}"));
                                }
                                unsafe {
                                    iat_slot.write_volatile(replacement);
                                    let mut ignored = 0u32;
                                    VirtualProtect(
                                        iat_slot as *mut c_void,
                                        core::mem::size_of::<usize>(),
                                        old_prot,
                                        &mut ignored,
                                    );
                                }
                                return Ok(orig);
                            }
                        }
                    }
                }
            }
        }
        desc += 20;
    }

    Err(format!("IAT entry {target_dll}!{target_fn} not found"))
}
