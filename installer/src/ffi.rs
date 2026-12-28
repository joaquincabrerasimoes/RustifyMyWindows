//! Hand-declared Windows API, linked with raw-dylib (no import libraries, no crates).
#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms, dead_code)]

use std::ffi::c_void;

pub type HWND = isize;
pub type HANDLE = isize;
pub type HDC = isize;
pub type HGDIOBJ = isize;
pub type HKEY = isize;
pub type HRESULT = i32;
pub type BOOL = i32;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type PCWSTR = *const u16;
pub type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl RECT {
    pub fn new(l: i32, t: i32, r: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: r, bottom: b }
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
    pub lPrivate: u32,
}

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HANDLE,
    pub hIcon: HANDLE,
    pub hCursor: HANDLE,
    pub hbrBackground: HANDLE,
    pub lpszMenuName: PCWSTR,
    pub lpszClassName: PCWSTR,
    pub hIconSm: HANDLE,
}

#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [u8; 32],
}

#[repr(C)]
pub struct TRACKMOUSEEVENT {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub hwndTrack: HWND,
    pub dwHoverTime: u32,
}

#[repr(C)]
pub struct SHELLEXECUTEINFOW {
    pub cbSize: u32,
    pub fMask: u32,
    pub hwnd: HWND,
    pub lpVerb: PCWSTR,
    pub lpFile: PCWSTR,
    pub lpParameters: PCWSTR,
    pub lpDirectory: PCWSTR,
    pub nShow: i32,
    pub hInstApp: HANDLE,
    pub lpIDList: *mut c_void,
    pub lpClass: PCWSTR,
    pub hkeyClass: HKEY,
    pub dwHotKey: u32,
    pub hIconOrMonitor: HANDLE,
    pub hProcess: HANDLE,
}

/// srrestoreptapi.h packs these to 1 byte.
#[repr(C, packed)]
pub struct RESTOREPOINTINFOW {
    pub dwEventType: u32,
    pub dwRestorePtType: u32,
    pub llSequenceNumber: i64,
    pub szDescription: [u16; 256],
}

#[repr(C, packed)]
#[derive(Default)]
pub struct STATEMGRSTATUS {
    pub nStatus: u32,
    pub llSequenceNumber: i64,
}

#[repr(C)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

// ---- constants -------------------------------------------------------------------------------

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_APP: u32 = 0x8000;

pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF0000;
pub const WS_THICKFRAME: u32 = 0x00040000;
pub const WS_MAXIMIZEBOX: u32 = 0x00010000;
pub const WS_CLIPCHILDREN: u32 = 0x02000000;
pub const CW_USEDEFAULT: i32 = 0x80000000u32 as i32;
pub const SW_SHOW: i32 = 5;
pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;
pub const IDC_ARROW: usize = 32512;
pub const IDC_HAND: usize = 32649;
pub const CS_HREDRAW: u32 = 2;
pub const CS_VREDRAW: u32 = 1;
pub const TME_LEAVE: u32 = 2;
pub const SWP_NOZORDER: u32 = 4;
pub const SWP_NOACTIVATE: u32 = 0x10;
pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const VK_RETURN: usize = 0x0D;
pub const VK_ESCAPE: usize = 0x1B;
pub const VK_PRIOR: usize = 0x21;
pub const VK_NEXT: usize = 0x22;
pub const VK_END: usize = 0x23;
pub const VK_HOME: usize = 0x24;
pub const VK_UP: usize = 0x26;
pub const VK_DOWN: usize = 0x28;
pub const TOKEN_ADJUST_PRIVILEGES: u32 = 0x20;
pub const TOKEN_PRIVILEGES_CLASS: u32 = 3;

pub const MB_OK: u32 = 0;
pub const MB_OKCANCEL: u32 = 1;
pub const MB_YESNO: u32 = 4;
pub const MB_ICONERROR: u32 = 0x10;
pub const MB_ICONQUESTION: u32 = 0x20;
pub const MB_ICONWARNING: u32 = 0x30;
pub const MB_ICONINFORMATION: u32 = 0x40;
pub const MB_DEFBUTTON2: u32 = 0x100;
pub const IDOK: i32 = 1;
pub const IDYES: i32 = 6;

pub const DT_LEFT: u32 = 0;
pub const DT_CENTER: u32 = 1;
pub const DT_RIGHT: u32 = 2;
pub const DT_VCENTER: u32 = 4;
pub const DT_WORDBREAK: u32 = 0x10;
pub const DT_SINGLELINE: u32 = 0x20;
pub const DT_NOPREFIX: u32 = 0x800;
pub const DT_CALCRECT: u32 = 0x400;
pub const DT_END_ELLIPSIS: u32 = 0x8000;
pub const TRANSPARENT: i32 = 1;
pub const SRCCOPY: u32 = 0x00CC0020;
pub const PS_SOLID: i32 = 0;
pub const NULL_PEN: i32 = 8;
pub const NULL_BRUSH: i32 = 5;
pub const FW_NORMAL: i32 = 400;
pub const FW_SEMIBOLD: i32 = 600;
pub const CLEARTYPE_QUALITY: u32 = 5;

pub const HKEY_LOCAL_MACHINE: HKEY = 0x80000002u32 as i32 as isize;
pub const HKEY_CURRENT_USER: HKEY = 0x80000001u32 as i32 as isize;
pub const KEY_READ: u32 = 0x20019;
pub const KEY_WRITE: u32 = 0x20006;
pub const KEY_WOW64_64KEY: u32 = 0x0100;
pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_DWORD: u32 = 4;
pub const REG_MULTI_SZ: u32 = 7;

pub const SC_MANAGER_CONNECT: u32 = 1;
pub const SERVICE_QUERY_STATUS: u32 = 4;
pub const SERVICE_RUNNING: u32 = 4;

pub const SEE_MASK_NOCLOSEPROCESS: u32 = 0x40;
pub const SEE_MASK_NOASYNC: u32 = 0x100;
pub const INFINITE: u32 = 0xFFFFFFFF;
pub const MOVEFILE_DELAY_UNTIL_REBOOT: u32 = 0x4;
pub const ATTACH_PARENT_PROCESS: u32 = 0xFFFFFFFF;
pub const TOKEN_QUERY: u32 = 8;
pub const TOKEN_ELEVATION: u32 = 20;
pub const COINIT_APARTMENTTHREADED: u32 = 2;
pub const CLSCTX_INPROC_SERVER: u32 = 1;

// System Restore
pub const BEGIN_SYSTEM_CHANGE: u32 = 100;
pub const END_SYSTEM_CHANGE: u32 = 101;
pub const APPLICATION_INSTALL: u32 = 0;
pub const APPLICATION_UNINSTALL: u32 = 1;
pub const MODIFY_SETTINGS: u32 = 12;
pub const CANCELLED_OPERATION: u32 = 13;
pub const ERROR_SERVICE_DISABLED: u32 = 1058;

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;

// ---- functions -------------------------------------------------------------------------------

#[repr(C)]
pub struct PROCESSENTRY32W {
    pub dwSize: u32,
    pub cntUsage: u32,
    pub th32ProcessID: u32,
    pub th32DefaultHeapID: usize,
    pub th32ModuleID: u32,
    pub cntThreads: u32,
    pub th32ParentProcessID: u32,
    pub pcPriClassBase: i32,
    pub dwFlags: u32,
    pub szExeFile: [u16; 260],
}

#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cbSize: u32,
    pub hWnd: HWND,
    pub uID: u32,
    pub uFlags: u32,
    pub uCallbackMessage: u32,
    pub hIcon: HANDLE,
    pub szTip: [u16; 128],
    pub dwState: u32,
    pub dwStateMask: u32,
    pub szInfo: [u16; 256],
    pub uVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
    pub guidItem: [u32; 4],
    pub hBalloonIcon: HANDLE,
}

#[repr(C)]
pub struct SERVICE_TABLE_ENTRYW {
    pub lpServiceName: PCWSTR,
    pub lpServiceProc: Option<unsafe extern "system" fn(u32, *const PCWSTR)>,
}

#[repr(C)]
pub struct COPYDATASTRUCT {
    pub dwData: usize,
    pub cbData: u32,
    pub lpData: *const c_void,
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(ex: u32, cls: PCWSTR, title: PCWSTR, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HANDLE, inst: HANDLE, param: *mut c_void) -> HWND;
    pub fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn GetMessageW(m: *mut MSG, h: HWND, a: u32, b: u32) -> BOOL;
    pub fn TranslateMessage(m: *const MSG) -> BOOL;
    pub fn DispatchMessageW(m: *const MSG) -> LRESULT;
    pub fn PostQuitMessage(code: i32);
    pub fn PostMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> BOOL;
    pub fn InvalidateRect(h: HWND, r: *const RECT, erase: BOOL) -> BOOL;
    pub fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> BOOL;
    pub fn GetClientRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn SetCapture(h: HWND) -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn LoadCursorW(inst: HANDLE, name: usize) -> HANDLE;
    pub fn LoadIconW(inst: HANDLE, name: usize) -> HANDLE;
    pub fn SetCursor(c: HANDLE) -> HANDLE;
    pub fn MessageBoxW(h: HWND, text: PCWSTR, caption: PCWSTR, flags: u32) -> i32;
    pub fn GetDpiForWindow(h: HWND) -> u32;
    pub fn GetDpiForSystem() -> u32;
    pub fn SetProcessDpiAwarenessContext(ctx: isize) -> BOOL;
    pub fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
    pub fn UpdateWindow(h: HWND) -> BOOL;
    pub fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, cy: i32, flags: u32) -> BOOL;
    pub fn GetSystemMetrics(i: i32) -> i32;
    pub fn FillRect(dc: HDC, r: *const RECT, br: HGDIOBJ) -> i32;
    pub fn DrawTextW(dc: HDC, s: PCWSTR, n: i32, r: *mut RECT, fmt: u32) -> i32;
    pub fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> BOOL;
    pub fn DestroyWindow(h: HWND) -> BOOL;
    pub fn FindWindowW(cls: PCWSTR, title: PCWSTR) -> HWND;
    pub fn SetForegroundWindow(h: HWND) -> BOOL;
    pub fn SendMessageTimeoutW(h: HWND, m: u32, w: WPARAM, l: LPARAM, flags: u32, ms: u32, r: *mut usize) -> LRESULT;
    pub fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    pub fn GetCursorPos(p: *mut POINT) -> BOOL;
    pub fn SetTimer(h: HWND, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn RegisterWindowMessageW(s: PCWSTR) -> u32;
    pub fn CreatePopupMenu() -> HANDLE;
    pub fn AppendMenuW(m: HANDLE, flags: u32, id: usize, s: PCWSTR) -> BOOL;
    pub fn TrackPopupMenu(m: HANDLE, flags: u32, x: i32, y: i32, res: i32, h: HWND, r: *const RECT) -> i32;
    pub fn DestroyMenu(m: HANDLE) -> BOOL;
    pub fn ScreenToClient(h: HWND, p: *mut POINT) -> BOOL;
    pub fn SystemParametersInfoW(action: u32, n: u32, p: *mut c_void, flags: u32) -> BOOL;
    pub fn DrawIconEx(dc: HDC, x: i32, y: i32, icon: HANDLE, w: i32, h: i32, step: u32, br: HGDIOBJ, flags: u32) -> BOOL;
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    pub fn CreateCompatibleDC(dc: HDC) -> HDC;
    pub fn CreateCompatibleBitmap(dc: HDC, w: i32, h: i32) -> HGDIOBJ;
    pub fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    pub fn BitBlt(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> BOOL;
    pub fn DeleteObject(o: HGDIOBJ) -> BOOL;
    pub fn DeleteDC(dc: HDC) -> BOOL;
    pub fn CreateFontW(h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strike: u32, charset: u32, outp: u32, clip: u32, quality: u32, pitch: u32, face: PCWSTR) -> HGDIOBJ;
    pub fn SetTextColor(dc: HDC, c: u32) -> u32;
    pub fn SetBkMode(dc: HDC, m: i32) -> i32;
    pub fn CreateSolidBrush(c: u32) -> HGDIOBJ;
    pub fn CreatePen(style: i32, w: i32, c: u32) -> HGDIOBJ;
    pub fn RoundRect(dc: HDC, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> BOOL;
    pub fn Polyline(dc: HDC, pts: *const POINT, n: i32) -> BOOL;
    pub fn GetStockObject(i: i32) -> HGDIOBJ;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    pub fn DwmSetWindowAttribute(h: HWND, attr: u32, value: *const c_void, size: u32) -> HRESULT;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn GetModuleHandleW(name: PCWSTR) -> HANDLE;
    pub fn LoadLibraryW(name: PCWSTR) -> HANDLE;
    pub fn MoveFileExW(from: PCWSTR, to: PCWSTR, flags: u32) -> BOOL;
    pub fn AttachConsole(pid: u32) -> BOOL;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn GetExitCodeProcess(h: HANDLE, code: *mut u32) -> BOOL;
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    pub fn TerminateProcess(h: HANDLE, code: u32) -> BOOL;
    pub fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> BOOL;
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    pub fn Process32FirstW(h: HANDLE, e: *mut PROCESSENTRY32W) -> BOOL;
    pub fn Process32NextW(h: HANDLE, e: *mut PROCESSENTRY32W) -> BOOL;
    pub fn GetLastError() -> u32;
    pub fn LocalFree(p: *mut c_void) -> *mut c_void;
    pub fn CreateMutexW(sa: *const c_void, owner: BOOL, name: PCWSTR) -> HANDLE;
}

#[link(name = "bcrypt", kind = "raw-dylib")]
extern "system" {
    /// `alg` can be a pseudo handle: 0x41 is SHA-256.
    pub fn BCryptHash(alg: HANDLE, secret: *const u8, ns: u32, input: *const u8, ni: u32, out: *mut u8, no: u32) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    pub fn RegCreateKeyExW(k: HKEY, sub: PCWSTR, res: u32, cls: PCWSTR, opt: u32, sam: u32, sa: *mut c_void, out: *mut HKEY, disp: *mut u32) -> u32;
    pub fn RegOpenKeyExW(k: HKEY, sub: PCWSTR, opt: u32, sam: u32, out: *mut HKEY) -> u32;
    pub fn RegSetValueExW(k: HKEY, name: PCWSTR, res: u32, ty: u32, data: *const u8, n: u32) -> u32;
    pub fn RegQueryValueExW(k: HKEY, name: PCWSTR, res: *mut u32, ty: *mut u32, data: *mut u8, n: *mut u32) -> u32;
    pub fn RegDeleteValueW(k: HKEY, name: PCWSTR) -> u32;
    pub fn RegDeleteTreeW(k: HKEY, sub: PCWSTR) -> u32;
    pub fn RegCloseKey(k: HKEY) -> u32;
    pub fn OpenSCManagerW(machine: PCWSTR, db: PCWSTR, access: u32) -> HANDLE;
    pub fn OpenServiceW(m: HANDLE, name: PCWSTR, access: u32) -> HANDLE;
    pub fn QueryServiceStatus(s: HANDLE, status: *mut u32) -> BOOL;
    pub fn CloseServiceHandle(h: HANDLE) -> BOOL;
    pub fn CreateServiceW(m: HANDLE, name: PCWSTR, title: PCWSTR, access: u32, ty: u32, start: u32, error: u32, path: PCWSTR, group: PCWSTR, tag: *mut u32, deps: PCWSTR, user: PCWSTR, password: PCWSTR) -> HANDLE;
    pub fn DeleteService(s: HANDLE) -> BOOL;
    pub fn StartServiceW(s: HANDLE, n: u32, args: *const PCWSTR) -> BOOL;
    pub fn SetServiceObjectSecurity(s: HANDLE, what: u32, sd: *mut c_void) -> BOOL;
    pub fn ConvertStringSecurityDescriptorToSecurityDescriptorW(s: PCWSTR, rev: u32, sd: *mut *mut c_void, len: *mut u32) -> BOOL;
    pub fn StartServiceCtrlDispatcherW(table: *const SERVICE_TABLE_ENTRYW) -> BOOL;
    pub fn RegisterServiceCtrlHandlerW(name: PCWSTR, f: unsafe extern "system" fn(u32)) -> HANDLE;
    /// SERVICE_STATUS: seven u32.
    pub fn SetServiceStatus(h: HANDLE, status: *const u32) -> BOOL;
    pub fn OpenProcessToken(p: HANDLE, access: u32, out: *mut HANDLE) -> BOOL;
    pub fn AdjustTokenPrivileges(t: HANDLE, disable_all: BOOL, new: *const c_void, len: u32, old: *mut c_void, ret: *mut u32) -> BOOL;
    pub fn InitiateSystemShutdownExW(machine: PCWSTR, msg: PCWSTR, secs: u32, force: BOOL, reboot: BOOL, reason: u32) -> BOOL;
    pub fn GetTokenInformation(t: HANDLE, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> BOOL;
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    pub fn ShellExecuteExW(info: *mut SHELLEXECUTEINFOW) -> BOOL;
    pub fn Shell_NotifyIconW(msg: u32, d: *const NOTIFYICONDATAW) -> BOOL;
    pub fn SHQueryUserNotificationState(state: *mut i32) -> HRESULT;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    pub fn CoInitializeEx(r: *mut c_void, flags: u32) -> HRESULT;
    pub fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, iid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn CoSetProxyBlanket(proxy: *mut c_void, authn: u32, authz: u32, principal: PCWSTR, level: u32, imp: u32, identity: *mut c_void, caps: u32) -> HRESULT;
}

#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    pub fn SysAllocString(s: PCWSTR) -> *mut u16;
    pub fn SysFreeString(s: *mut u16);
}

#[link(name = "srclient", kind = "raw-dylib")]
extern "system" {
    pub fn SRSetRestorePointW(info: *const RESTOREPOINTINFOW, status: *mut STATEMGRSTATUS) -> BOOL;
}

// ---- small helpers ---------------------------------------------------------------------------

/// UTF-16, NUL-terminated.
pub fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

pub fn message_box(h: HWND, text: &str, caption: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(h, wz(text).as_ptr(), wz(caption).as_ptr(), flags) }
}

pub fn is_elevated() -> bool {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let mut elevated = 0u32;
        let mut len = 0u32;
        let ok = GetTokenInformation(tok, TOKEN_ELEVATION, &mut elevated as *mut u32 as *mut c_void, 4, &mut len);
        CloseHandle(tok);
        ok != 0 && elevated != 0
    }
}

/// An open registry key, closed on drop.
pub struct RegKey(pub HKEY);
impl Drop for RegKey {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

pub fn reg_open(root: HKEY, path: &str, sam: u32) -> Option<RegKey> {
    let mut k: HKEY = 0;
    let r = unsafe { RegOpenKeyExW(root, wz(path).as_ptr(), 0, sam, &mut k) };
    (r == 0).then_some(RegKey(k))
}

pub fn reg_create(root: HKEY, path: &str) -> Result<RegKey, u32> {
    let mut k: HKEY = 0;
    let r = unsafe { RegCreateKeyExW(root, wz(path).as_ptr(), 0, std::ptr::null(), 0, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) };
    if r == 0 {
        Ok(RegKey(k))
    } else {
        Err(r)
    }
}

pub fn reg_set_str(k: &RegKey, name: &str, value: &str) -> u32 {
    let d = wz(value);
    unsafe { RegSetValueExW(k.0, wz(name).as_ptr(), 0, REG_SZ, d.as_ptr() as *const u8, (d.len() * 2) as u32) }
}

/// A value of any string type; `data` with its terminators.
pub fn reg_set_raw(k: &RegKey, name: &str, ty: u32, data: &[u16]) -> u32 {
    unsafe { RegSetValueExW(k.0, wz(name).as_ptr(), 0, ty, data.as_ptr() as *const u8, (data.len() * 2) as u32) }
}

pub fn reg_set_dword(k: &RegKey, name: &str, value: u32) -> u32 {
    unsafe { RegSetValueExW(k.0, wz(name).as_ptr(), 0, REG_DWORD, &value as *const u32 as *const u8, 4) }
}

pub fn reg_get_dword(k: &RegKey, name: &str) -> Option<u32> {
    let (mut ty, mut v, mut n) = (0u32, 0u32, 4u32);
    let r = unsafe { RegQueryValueExW(k.0, wz(name).as_ptr(), std::ptr::null_mut(), &mut ty, &mut v as *mut u32 as *mut u8, &mut n) };
    (r == 0 && ty == REG_DWORD).then_some(v)
}

pub fn reg_get_str(k: &RegKey, name: &str) -> Option<String> {
    let name = wz(name);
    let (mut ty, mut n) = (0u32, 0u32);
    unsafe {
        if RegQueryValueExW(k.0, name.as_ptr(), std::ptr::null_mut(), &mut ty, std::ptr::null_mut(), &mut n) != 0 || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
            return None;
        }
        let mut buf = vec![0u16; (n as usize).div_ceil(2) + 1];
        if RegQueryValueExW(k.0, name.as_ptr(), std::ptr::null_mut(), &mut ty, buf.as_mut_ptr() as *mut u8, &mut n) != 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

pub fn reg_delete_value(k: &RegKey, name: &str) -> u32 {
    unsafe { RegDeleteValueW(k.0, wz(name).as_ptr()) }
}

pub fn reg_delete_tree(root: HKEY, path: &str) -> u32 {
    // RegDeleteTreeW on the parent key with the subkey name deletes the key itself as well.
    let (parent, leaf) = path.rsplit_once('\\').unwrap_or(("", path));
    match reg_open(root, parent, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY) {
        Some(k) => unsafe { RegDeleteTreeW(k.0, wz(leaf).as_ptr()) },
        None => 2,
    }
}

/// Delete a file now, or at the next restart when it is in use (a running exe).
/// Returns false when the delete was postponed.
pub fn delete_file_or_later(path: &str) -> bool {
    let p = std::path::Path::new(path);
    if !p.exists() || std::fs::remove_file(p).is_ok() {
        return true;
    }
    unsafe { MoveFileExW(wz(path).as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    false
}

/// Delete a file; one in use (a running exe, a loaded DLL) is renamed to `.old` at once, so its
/// name is free and the app no longer looks installed, and deleted at the next restart.
/// Returns false when the delete was postponed.
pub fn delete_file_aside(path: &str) -> bool {
    let p = std::path::Path::new(path);
    if !p.exists() || std::fs::remove_file(p).is_ok() {
        return true;
    }
    let aside = p.extension().map(|e| e.to_string_lossy().starts_with("old")).unwrap_or(false);
    if !aside {
        for i in 0..50 {
            let old = if i == 0 { format!("{}.old", path) } else { format!("{}.old{}", path, i) };
            if (!std::path::Path::new(&old).exists() || std::fs::remove_file(&old).is_ok()) && std::fs::rename(p, &old).is_ok() {
                return delete_file_or_later(&old);
            }
        }
    }
    delete_file_or_later(path)
}

/// Delete everything in a folder except `keep` (full paths), then the folder if that leaves it
/// empty. Returns false when something in use is only deleted at the next restart.
pub fn clear_dir(dir: &str, keep: &[String]) -> bool {
    let mut now = true;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path().display().to_string();
        if keep.iter().any(|k| k.eq_ignore_ascii_case(&p)) {
            continue;
        }
        match e.file_type() {
            // a link: only the link goes, never what it points to
            Ok(t) if t.is_symlink() => now &= std::fs::remove_dir(&p).is_ok() || delete_file_or_later(&p),
            Ok(t) if t.is_dir() => now &= clear_dir(&p, keep),
            _ => now &= delete_file_aside(&p),
        }
    }
    if keep.is_empty() || std::fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none()) {
        remove_dir_or_later(dir);
    }
    now
}

const SESSION_MANAGER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager";
const PENDING: &str = "PendingFileRenameOperations";

/// Windows' list of things to do at the next restart, without the deletes of files inside `dirs`
/// (but not inside `except`).
/// It holds pairs of strings (from, to); an empty `to` means delete. None when nothing changes.
fn without_deletes(list: &[u16], dirs: &[String], except: &[String]) -> Option<Vec<u16>> {
    let mut items: Vec<&[u16]> = list.split(|&c| c == 0).collect();
    // the end of the last string, and the end of the list
    for _ in 0..2 {
        if items.last().is_some_and(|l| l.is_empty()) {
            items.pop();
        }
    }
    if items.len() % 2 == 1 {
        // the last pair is a delete, whose empty string was just taken for the end of the list
        items.push(&[]);
    }
    let mut out = Vec::new();
    let mut changed = false;
    for pair in items.chunks(2) {
        let from = String::from_utf16_lossy(pair[0]).to_lowercase();
        let from = from.strip_prefix(r"\??\").unwrap_or(&from);
        let inside = |l: &[String]| l.iter().any(|d| from.strip_prefix(&d.to_lowercase()).is_some_and(|r| r.starts_with('\\')));
        let ours = pair[1].is_empty() && inside(dirs) && !inside(except);
        let aside = from.rsplit('.').next().is_some_and(|e| e.starts_with("old"));
        if ours && !aside {
            changed = true;
            continue;
        }
        for s in pair {
            out.extend_from_slice(s);
            out.push(0);
        }
    }
    out.push(0);
    changed.then_some(out)
}

/// Files in `dirs` that an earlier uninstall left for deletion at the next restart are about to be
/// installed again: they must not be deleted then. Files moved aside (`.old`) still are.
pub fn cancel_pending_deletes(dirs: &[String], except: &[String]) {
    let Some(k) = reg_open(HKEY_LOCAL_MACHINE, SESSION_MANAGER, KEY_READ | KEY_WRITE | KEY_WOW64_64KEY) else { return };
    let name = wz(PENDING);
    let (mut ty, mut n) = (0u32, 0u32);
    if unsafe { RegQueryValueExW(k.0, name.as_ptr(), std::ptr::null_mut(), &mut ty, std::ptr::null_mut(), &mut n) } != 0 || ty != REG_MULTI_SZ {
        return;
    }
    let mut data = vec![0u16; n as usize / 2 + 1];
    n = (data.len() * 2) as u32;
    if unsafe { RegQueryValueExW(k.0, name.as_ptr(), std::ptr::null_mut(), &mut ty, data.as_mut_ptr() as *mut u8, &mut n) } != 0 {
        return;
    }
    data.truncate(n as usize / 2);
    match without_deletes(&data, dirs, except) {
        Some(d) if d.len() <= 1 => {
            reg_delete_value(&k, PENDING);
        }
        Some(d) => {
            reg_set_raw(&k, PENDING, REG_MULTI_SZ, &d);
        }
        None => {}
    }
}

/// Remove an empty folder now or at the next restart (after the files scheduled before it).
pub fn remove_dir_or_later(path: &str) {
    let p = std::path::Path::new(path);
    if p.exists() && std::fs::remove_dir(p).is_err() {
        unsafe { MoveFileExW(wz(path).as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn multi(items: &[&str]) -> Vec<u16> {
        let mut v: Vec<u16> = Vec::new();
        for i in items {
            v.extend(i.encode_utf16());
            v.push(0);
        }
        v.push(0);
        v
    }

    #[test]
    fn pending_deletes_are_cancelled() {
        let dirs = [r"C:\Program Files\Rustify My Windows\Rusty Explorer".to_string()];
        let (ours, aside) = (r"\??\C:\Program Files\Rustify My Windows\Rusty Explorer\rusty-explorer.exe", r"\??\C:\Program Files\Rustify My Windows\Rusty Explorer\rusty-explorer.exe.old1");
        let (other, moved) = (r"\??\C:\Windows\Temp\x.tmp", r"!\??\C:\Windows\y.dll");
        // other programs' entries stay as they are, in order, wherever ours is
        assert_eq!(without_deletes(&multi(&[other, "", ours, "", other, moved, aside, ""]), &dirs, &[]), Some(multi(&[other, "", other, moved, aside, ""])));
        assert_eq!(without_deletes(&multi(&[other, moved, ours, ""]), &dirs, &[]), Some(multi(&[other, moved])));
        assert_eq!(without_deletes(&multi(&[ours, ""]), &dirs, &[]), Some(vec![0]));
        assert_eq!(without_deletes(&multi(&[other, "", aside, ""]), &dirs, &[]), None);
        assert_eq!(without_deletes(&multi(&[ours, ""]), &[r"C:\Program Files\Rustify My Windows".to_string()], &dirs), None);
        // a folder whose name only starts the same isn't ours
        assert_eq!(without_deletes(&multi(&[r"\??\C:\Program Files\Rustify My Windows\Rusty Explorer 2\a.exe", ""]), &dirs, &[]), None);
    }

    #[test]
    fn folders_are_cleared_with_files_in_use() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("rmw-clear-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("plugins").join("a")).unwrap();
        let f = |n: &str| dir.join(n).display().to_string();
        for n in ["app.exe", "app.pdb", r"plugins\a\a.dll"] {
            std::fs::write(f(n), b"x").unwrap();
        }
        let root = dir.display().to_string();
        clear_dir(&root, &[f("app.exe")]);
        assert!(dir.join("app.exe").exists() && !dir.join("app.pdb").exists() && !dir.join("plugins").exists());
        {
            // in use the way a running exe is, but with deletes refused: it stays, whatever name it has
            let _open = std::fs::OpenOptions::new().read(true).share_mode(1 | 4).open(f("app.exe")).unwrap();
            delete_file_aside(&f("app.exe"));
            assert!(!dir.join("app.exe").exists());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
