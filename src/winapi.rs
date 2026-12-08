//! Zero-dependency Win32 FFI bindings for gta6_radio.dll:
//! - kernel32 / user32 / gdi32 (overlay window, double-buffered GDI faceplate, memory guards)
//! - winmm (waveOut 48 kHz stereo PCM audio output)
//! - wininet (native Windows/Wine HTTPS live radio streaming + ICY header queries)
//! - comdlg32 / shell32 (in-game multi-file MP3 picker & open-folder helper)

#![allow(dead_code, non_snake_case, non_camel_case_types)]

use core::ffi::c_void;

pub type BOOL = i32;
pub type DWORD = u32;
pub type UINT = u32;
pub type WORD = u16;
pub type BYTE = u8;
pub type ATOM = u16;
pub type LONG = i32;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type COLORREF = u32;
pub type MMRESULT = u32;

pub type HMODULE = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HANDLE = *mut c_void;
pub type HWND = *mut c_void;
pub type HDC = *mut c_void;
pub type HBRUSH = *mut c_void;
pub type HPEN = *mut c_void;
pub type HFONT = *mut c_void;
pub type HGDIOBJ = *mut c_void;
pub type HICON = *mut c_void;
pub type HCURSOR = *mut c_void;
pub type HMENU = *mut c_void;
pub type HWAVEOUT = *mut c_void;
pub type HINTERNET = *mut c_void;
pub type LPVOID = *mut c_void;
pub type LPCVOID = *const c_void;
pub type LPCWSTR = *const u16;
pub type LPWSTR = *mut u16;

pub const DLL_PROCESS_ATTACH: DWORD = 1;
pub const DLL_PROCESS_DETACH: DWORD = 0;

pub const MEM_COMMIT: DWORD = 0x1000;
pub const MEM_RESERVE: DWORD = 0x2000;
pub const PAGE_EXECUTE_READWRITE: DWORD = 0x40;

pub const WS_POPUP: DWORD = 0x8000_0000;
pub const WS_EX_TOPMOST: DWORD = 0x0000_0008;
pub const WS_EX_TOOLWINDOW: DWORD = 0x0000_0080;
pub const WS_EX_NOACTIVATE: DWORD = 0x0800_0000;

pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const GWLP_HWNDPARENT: i32 = -8;

pub const HWND_TOPMOST: HWND = -1isize as HWND;
pub const SWP_NOZORDER: UINT = 0x0004;
pub const SWP_NOACTIVATE: UINT = 0x0010;
pub const SWP_SHOWWINDOW: UINT = 0x0040;
pub const SWP_HIDEWINDOW: UINT = 0x0080;
pub const PM_REMOVE: UINT = 0x0001;

pub const WM_DESTROY: UINT = 0x0002;
pub const WM_PAINT: UINT = 0x000F;
pub const WM_ERASEBKGND: UINT = 0x0014;
pub const WM_NCHITTEST: UINT = 0x0084;
pub const HTTRANSPARENT: LRESULT = -1;

pub const TRANSPARENT_BK: i32 = 1;
pub const DT_LEFT: UINT = 0x0000_0000;
pub const DT_CENTER: UINT = 0x0000_0001;
pub const DT_RIGHT: UINT = 0x0000_0002;
pub const DT_VCENTER: UINT = 0x0000_0004;
pub const DT_SINGLELINE: UINT = 0x0000_0020;
pub const DT_NOPREFIX: UINT = 0x0000_0800;
pub const DT_END_ELLIPSIS: UINT = 0x0000_8000;

pub const FW_NORMAL: i32 = 400;
pub const FW_SEMIBOLD: i32 = 600;
pub const FW_BOLD: i32 = 700;
pub const DEFAULT_CHARSET: DWORD = 1;
pub const OUT_DEFAULT_PRECIS: DWORD = 0;
pub const CLIP_DEFAULT_PRECIS: DWORD = 0;
pub const CLEARTYPE_QUALITY: DWORD = 5;
pub const FIXED_PITCH: DWORD = 1;
pub const VARIABLE_PITCH: DWORD = 2;
pub const FF_MODERN: DWORD = 48;
pub const FF_SWISS: DWORD = 32;
pub const PS_SOLID: i32 = 0;
pub const SRCCOPY: DWORD = 0x00CC_0020;

// waveOut constants
pub const WAVE_MAPPER: UINT = 0xFFFF_FFFF;
pub const WAVE_FORMAT_PCM: WORD = 1;
pub const CALLBACK_NULL: DWORD = 0;
pub const WHDR_DONE: DWORD = 0x0000_0001;
pub const MMSYSERR_NOERROR: MMRESULT = 0;

// WinINet constants
pub const INTERNET_OPEN_TYPE_PRECONFIG: DWORD = 0;
pub const INTERNET_FLAG_RELOAD: DWORD = 0x8000_0000;
pub const INTERNET_FLAG_NO_CACHE_WRITE: DWORD = 0x0400_0000;
pub const INTERNET_FLAG_NO_UI: DWORD = 0x0000_0200;
pub const INTERNET_FLAG_PRAGMA_NOCACHE: DWORD = 0x0000_0100;
pub const INTERNET_FLAG_IGNORE_CERT_CN_INVALID: DWORD = 0x0000_1000;
pub const INTERNET_FLAG_IGNORE_CERT_DATE_INVALID: DWORD = 0x0000_2000;
pub const INTERNET_OPTION_CONNECT_TIMEOUT: DWORD = 2;
pub const INTERNET_OPTION_RECEIVE_TIMEOUT: DWORD = 6;
pub const HTTP_QUERY_CUSTOM: DWORD = 65535;
pub const HTTP_QUERY_CONTENT_TYPE: DWORD = 1;

// GetOpenFileNameW constants
pub const OFN_ALLOWMULTISELECT: DWORD = 0x0000_0200;
pub const OFN_EXPLORER: DWORD = 0x0008_0000;
pub const OFN_FILEMUSTEXIST: DWORD = 0x0000_1000;
pub const OFN_PATHMUSTEXIST: DWORD = 0x0000_0800;
pub const OFN_NOCHANGEDIR: DWORD = 0x0000_0008;

pub type WNDPROC = unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT;
pub type WNDENUMPROC = unsafe extern "system" fn(HWND, LPARAM) -> BOOL;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MemoryBasicInformation {
    pub base_address: usize,
    pub allocation_base: usize,
    pub allocation_protect: DWORD,
    pub partition_id: u16,
    pub _pad: u16,
    pub region_size: usize,
    pub state: DWORD,
    pub protect: DWORD,
    pub mem_type: DWORD,
    pub _pad2: DWORD,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RECT {
    pub left: LONG,
    pub top: LONG,
    pub right: LONG,
    pub bottom: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: LONG,
    pub y: LONG,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: DWORD,
    pub pt: POINT,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [BYTE; 32],
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: UINT,
    pub style: UINT,
    pub lpfnWndProc: Option<WNDPROC>,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: LPCWSTR,
    pub lpszClassName: LPCWSTR,
    pub hIconSm: HICON,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WAVEFORMATEX {
    pub wFormatTag: WORD,
    pub nChannels: WORD,
    pub nSamplesPerSec: DWORD,
    pub nAvgBytesPerSec: DWORD,
    pub nBlockAlign: WORD,
    pub wBitsPerSample: WORD,
    pub cbSize: WORD,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct WAVEHDR {
    pub lpData: *mut u8,
    pub dwBufferLength: DWORD,
    pub dwBytesRecorded: DWORD,
    pub dwUser: usize,
    pub dwFlags: DWORD,
    pub dwLoops: DWORD,
    pub lpNext: *mut WAVEHDR,
    pub reserved: usize,
}

#[repr(C)]
pub struct OPENFILENAMEW {
    pub lStructSize: DWORD,
    pub hwndOwner: HWND,
    pub hInstance: HINSTANCE,
    pub lpstrFilter: LPCWSTR,
    pub lpstrCustomFilter: LPWSTR,
    pub nMaxCustFilter: DWORD,
    pub nFilterIndex: DWORD,
    pub lpstrFile: LPWSTR,
    pub nMaxFile: DWORD,
    pub lpstrFileTitle: LPWSTR,
    pub nMaxFileTitle: DWORD,
    pub lpstrInitialDir: LPCWSTR,
    pub lpstrTitle: LPCWSTR,
    pub Flags: DWORD,
    pub nFileOffset: WORD,
    pub nFileExtension: WORD,
    pub lpstrDefExt: LPCWSTR,
    pub lCustData: LPARAM,
    pub lpfnHook: *mut c_void,
    pub lpTemplateName: LPCWSTR,
    pub pvReserved: *mut c_void,
    pub dwReserved: DWORD,
    pub FlagsEx: DWORD,
}

#[inline]
pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn DisableThreadLibraryCalls(hLibModule: HMODULE) -> BOOL;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn GetCurrentProcessId() -> DWORD;
    pub fn GetLastError() -> DWORD;
    pub fn GetModuleHandleW(lpModuleName: LPCWSTR) -> HMODULE;
    pub fn GetModuleFileNameW(hModule: HMODULE, lpFilename: *mut u16, nSize: DWORD) -> DWORD;
    pub fn VirtualAlloc(
        lpAddress: LPVOID,
        dwSize: usize,
        flAllocationType: DWORD,
        flProtect: DWORD,
    ) -> LPVOID;
    pub fn VirtualProtect(
        lpAddress: LPVOID,
        dwSize: usize,
        flNewProtect: DWORD,
        lpflOldProtect: *mut DWORD,
    ) -> BOOL;
    pub fn VirtualQuery(
        lpAddress: LPCVOID,
        lpBuffer: *mut MemoryBasicInformation,
        dwLength: usize,
    ) -> usize;
    pub fn FlushInstructionCache(
        hProcess: HANDLE,
        lpBaseAddress: LPCVOID,
        dwSize: usize,
    ) -> BOOL;
    pub fn K32EnumProcessModules(
        hProcess: HANDLE,
        lphModule: *mut HMODULE,
        cb: DWORD,
        lpcbNeeded: *mut DWORD,
    ) -> BOOL;
    pub fn K32GetModuleFileNameExW(
        hProcess: HANDLE,
        hModule: HMODULE,
        lpFilename: *mut u16,
        nSize: DWORD,
    ) -> DWORD;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn GetAsyncKeyState(vKey: i32) -> i16;
    pub fn EnumWindows(lpEnumFunc: WNDENUMPROC, lParam: LPARAM) -> BOOL;
    pub fn GetWindowThreadProcessId(hWnd: HWND, lpdwProcessId: *mut DWORD) -> DWORD;
    pub fn IsWindowVisible(hWnd: HWND) -> BOOL;
    pub fn GetWindowRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
    pub fn SetWindowLongPtrW(hWnd: HWND, nIndex: i32, dwNewLong: isize) -> isize;
    pub fn RegisterClassExW(lpwcx: *const WNDCLASSEXW) -> ATOM;
    pub fn CreateWindowExW(
        dwExStyle: DWORD,
        lpClassName: LPCWSTR,
        lpWindowName: LPCWSTR,
        dwStyle: DWORD,
        X: i32,
        Y: i32,
        nWidth: i32,
        nHeight: i32,
        hWndParent: HWND,
        hMenu: HMENU,
        hInstance: HINSTANCE,
        lpParam: LPVOID,
    ) -> HWND;
    pub fn ShowWindow(hWnd: HWND, nCmdShow: i32) -> BOOL;
    pub fn DestroyWindow(hWnd: HWND) -> BOOL;
    pub fn SetWindowPos(
        hWnd: HWND,
        hWndInsertAfter: HWND,
        X: i32,
        Y: i32,
        cx: i32,
        cy: i32,
        uFlags: UINT,
    ) -> BOOL;
    pub fn InvalidateRect(hWnd: HWND, lpRect: *const RECT, bErase: BOOL) -> BOOL;
    pub fn PeekMessageW(
        lpMsg: *mut MSG,
        hWnd: HWND,
        wMsgFilterMin: UINT,
        wMsgFilterMax: UINT,
        wRemoveMsg: UINT,
    ) -> BOOL;
    pub fn TranslateMessage(lpMsg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(lpMsg: *const MSG) -> LRESULT;
    pub fn DefWindowProcW(hWnd: HWND, Msg: UINT, wParam: WPARAM, lParam: LPARAM) -> LRESULT;
    pub fn BeginPaint(hWnd: HWND, lpPaint: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(hWnd: HWND, lpPaint: *const PAINTSTRUCT) -> BOOL;
    pub fn FillRect(hDC: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    pub fn FrameRect(hDC: HDC, lprc: *const RECT, hbr: HBRUSH) -> i32;
    pub fn DrawTextW(
        hdc: HDC,
        lpchText: LPCWSTR,
        cchText: i32,
        lprc: *mut RECT,
        format: UINT,
    ) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    pub fn CreateSolidBrush(color: COLORREF) -> HBRUSH;
    pub fn CreatePen(style: i32, width: i32, color: COLORREF) -> HPEN;
    pub fn RoundRect(
        hdc: HDC,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> BOOL;
    pub fn Ellipse(hdc: HDC, left: i32, top: i32, right: i32, bottom: i32) -> BOOL;
    pub fn CreateFontW(
        cHeight: i32,
        cWidth: i32,
        cEscapement: i32,
        cOrientation: i32,
        cWeight: i32,
        bItalic: DWORD,
        bUnderline: DWORD,
        bStrikeOut: DWORD,
        iCharSet: DWORD,
        iOutPrecision: DWORD,
        iClipPrecision: DWORD,
        iQuality: DWORD,
        iPitchAndFamily: DWORD,
        pszFaceName: LPCWSTR,
    ) -> HFONT;
    pub fn SelectObject(hdc: HDC, h: HGDIOBJ) -> HGDIOBJ;
    pub fn DeleteObject(ho: HGDIOBJ) -> BOOL;
    pub fn SetTextColor(hdc: HDC, color: COLORREF) -> COLORREF;
    pub fn SetBkMode(hdc: HDC, mode: i32) -> i32;
    pub fn CreateCompatibleDC(hdc: HDC) -> HDC;
    pub fn CreateCompatibleBitmap(hdc: HDC, cx: i32, cy: i32) -> HGDIOBJ;
    pub fn BitBlt(
        hdc: HDC,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        hdcSrc: HDC,
        x1: i32,
        y1: i32,
        rop: DWORD,
    ) -> BOOL;
    pub fn DeleteDC(hdc: HDC) -> BOOL;
}

#[link(name = "winmm")]
unsafe extern "system" {
    pub fn waveOutOpen(
        phwo: *mut HWAVEOUT,
        uDeviceID: UINT,
        pwfx: *const WAVEFORMATEX,
        dwCallback: usize,
        dwInstance: usize,
        fdwOpen: DWORD,
    ) -> MMRESULT;
    pub fn waveOutPrepareHeader(hwo: HWAVEOUT, pwh: *mut WAVEHDR, cbwh: UINT) -> MMRESULT;
    pub fn waveOutUnprepareHeader(hwo: HWAVEOUT, pwh: *mut WAVEHDR, cbwh: UINT) -> MMRESULT;
    pub fn waveOutWrite(hwo: HWAVEOUT, pwh: *mut WAVEHDR, cbwh: UINT) -> MMRESULT;
    pub fn waveOutReset(hwo: HWAVEOUT) -> MMRESULT;
    pub fn waveOutClose(hwo: HWAVEOUT) -> MMRESULT;
}

#[link(name = "wininet")]
unsafe extern "system" {
    pub fn InternetOpenW(
        lpszAgent: LPCWSTR,
        dwAccessType: DWORD,
        lpszProxy: LPCWSTR,
        lpszProxyBypass: LPCWSTR,
        dwFlags: DWORD,
    ) -> HINTERNET;
    pub fn InternetOpenUrlW(
        hInternet: HINTERNET,
        lpszUrl: LPCWSTR,
        lpszHeaders: LPCWSTR,
        dwHeadersLength: DWORD,
        dwFlags: DWORD,
        dwContext: usize,
    ) -> HINTERNET;
    pub fn InternetSetOptionW(
        hInternet: HINTERNET,
        dwOption: DWORD,
        lpBuffer: LPVOID,
        dwBufferLength: DWORD,
    ) -> BOOL;
    pub fn HttpQueryInfoW(
        hRequest: HINTERNET,
        dwInfoLevel: DWORD,
        lpBuffer: LPVOID,
        lpdwBufferLength: *mut DWORD,
        lpdwIndex: *mut DWORD,
    ) -> BOOL;
    pub fn InternetReadFile(
        hFile: HINTERNET,
        lpBuffer: LPVOID,
        dwNumberOfBytesToRead: DWORD,
        lpdwNumberOfBytesRead: *mut DWORD,
    ) -> BOOL;
    pub fn InternetCloseHandle(hInternet: HINTERNET) -> BOOL;
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    pub fn GetOpenFileNameW(lpofn: *mut OPENFILENAMEW) -> BOOL;
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn ShellExecuteW(
        hwnd: HWND,
        lpOperation: LPCWSTR,
        lpFile: LPCWSTR,
        lpParameters: LPCWSTR,
        lpDirectory: LPCWSTR,
        nShowCmd: i32,
    ) -> HINSTANCE;
}

/// Checks if a memory range `[addr, addr + len)` is committed and readable.
pub fn is_readable(addr: usize, len: usize) -> bool {
    if addr < 0x10000 || len == 0 {
        return false;
    }
    let Some(end) = addr.checked_add(len) else {
        return false;
    };
    let mut cur = addr;
    while cur < end {
        let mut mbi = MemoryBasicInformation::default();
        let got = unsafe {
            VirtualQuery(
                cur as LPCVOID,
                &mut mbi,
                core::mem::size_of::<MemoryBasicInformation>(),
            )
        };
        if got == 0 || mbi.state != MEM_COMMIT {
            return false;
        }
        if (mbi.protect & 0x101) != 0 || mbi.protect == 0 {
            return false;
        }
        let next = mbi.base_address.saturating_add(mbi.region_size);
        if next <= cur {
            return false;
        }
        cur = next;
    }
    true
}

pub fn read_u8_safe(addr: usize) -> Option<u8> {
    if !is_readable(addr, 1) {
        return None;
    }
    Some(unsafe { (addr as *const u8).read_volatile() })
}

pub fn read_u32_safe(addr: usize) -> Option<u32> {
    if !is_readable(addr, 4) {
        return None;
    }
    Some(unsafe { (addr as *const u32).read_volatile() })
}

pub fn read_i32_safe(addr: usize) -> Option<i32> {
    read_u32_safe(addr).map(|v| v as i32)
}

pub fn read_u64_safe(addr: usize) -> Option<u64> {
    if !is_readable(addr, 8) {
        return None;
    }
    Some(unsafe { (addr as *const u64).read_volatile() })
}

pub fn read_usize_safe(addr: usize) -> Option<usize> {
    read_u64_safe(addr).map(|v| v as usize)
}

pub fn read_bytes_safe<const N: usize>(addr: usize) -> Option<[u8; N]> {
    if !is_readable(addr, N) {
        return None;
    }
    let mut out = [0u8; N];
    for (i, b) in out.iter_mut().enumerate() {
        *b = unsafe { ((addr + i) as *const u8).read_volatile() };
    }
    Some(out)
}

pub fn get_pe_size_of_image(base: usize) -> Option<usize> {
    if !is_readable(base, 0x40) {
        return None;
    }
    let mz = unsafe { (base as *const u16).read_volatile() };
    if mz != 0x5a4d {
        return None;
    }
    let e_lfanew = read_u32_safe(base + 0x3c)? as usize;
    if e_lfanew > 0x2000 || !is_readable(base + e_lfanew, 0x60) {
        return None;
    }
    let pe_sig = read_u32_safe(base + e_lfanew)?;
    if pe_sig != 0x0000_4550 {
        return None;
    }
    read_u32_safe(base + e_lfanew + 0x50).map(|v| v as usize)
}

pub fn list_modules() -> Vec<(usize, String)> {
    let proc = unsafe { GetCurrentProcess() };
    let mut modules = vec![core::ptr::null_mut::<c_void>(); 512];
    let mut needed: DWORD = 0;
    let ok = unsafe {
        K32EnumProcessModules(
            proc,
            modules.as_mut_ptr(),
            (modules.len() * core::mem::size_of::<HMODULE>()) as DWORD,
            &mut needed,
        )
    };
    if ok == 0 {
        return Vec::new();
    }
    let count = (needed as usize / core::mem::size_of::<HMODULE>()).min(modules.len());
    let mut out = Vec::with_capacity(count);
    let mut buf = [0u16; 512];
    for &hmod in &modules[..count] {
        if hmod.is_null() {
            continue;
        }
        let n = unsafe { K32GetModuleFileNameExW(proc, hmod, buf.as_mut_ptr(), buf.len() as DWORD) };
        if n > 0 {
            let s = String::from_utf16_lossy(&buf[..n as usize]).to_ascii_lowercase();
            out.push((hmod as usize, s));
        }
    }
    out
}

pub fn module_path(hmod: HMODULE) -> Option<String> {
    if hmod.is_null() {
        return None;
    }
    let mut buf = [0u16; 512];
    let n = unsafe { GetModuleFileNameW(hmod, buf.as_mut_ptr(), buf.len() as DWORD) };
    if n == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..n as usize]))
}

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(core::iter::once(0)).collect()
}
