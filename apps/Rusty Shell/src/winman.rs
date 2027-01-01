//! Event-driven window inventory for the replacement window manager.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::mem::zeroed;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

#[path = "switcher.rs"]
mod switcher;
pub use switcher::come_to_front;

type Hwnd = isize;
type Bool = i32;
type WinEventProc = unsafe extern "system" fn(isize, u32, Hwnd, i32, i32, u32, u32);

const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800b;
const EVENT_SYSTEM_FOREGROUND: u32 = 3;
const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x0a;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x0b;
const OBJID_WINDOW: i32 = 0;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const WM_TIMER: u32 = 0x113;
const WM_APP_EVENT: u32 = 0x8001;
const WM_APP_SWITCH: u32 = 0x8002;
const WM_APP_DESKTOP_MOVE: u32 = 0x8003;
const WM_APP_SNAP_PICK: u32 = 0x8004;
const WM_APP_SNAP_ASSIST: u32 = 0x8005;
const WM_DISPLAYCHANGE: u32 = 0x7e;
const WM_SHELLHOOK_MINRECT: u32 = 0x8b;
const WM_ARRANGEMENT_QUERY: u32 = 0x341;
const WM_ARRANGEMENT_NOTICE: u32 = 0x342;
const HWND_MESSAGE: Hwnd = -3;
const GW_OWNER: u32 = 4;
const GWL_EXSTYLE: i32 = -20;
const GWL_STYLE: i32 = -16;
const WS_CHILD: u32 = 0x4000_0000;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const DWMWA_CLOAKED: u32 = 14;
const HSHELL_WINDOWCREATED: usize = 1;
const HSHELL_WINDOWDESTROYED: usize = 2;
const HSHELL_WINDOWACTIVATED: usize = 4;
const HSHELL_REDRAW: usize = 6;
const WS_OVERLAPPEDWINDOW: u32 = 0x00cf0000;
const SW_SHOW: i32 = 5;
const SW_RESTORE: i32 = 9;
const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const DWMWA_CLOAK: u32 = 13;
const WCA_CLOAK: u32 = 17;
const PROCESS_SYNCHRONIZE: u32 = 0x0010_0000;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const HANDLE_FLAG_INHERIT: u32 = 1;
const FILE_MAP_READ: u32 = 4;
const FILE_MAP_WRITE: u32 = 2;
const PAGE_READWRITE: u32 = 4;
const RECOVERY_CAPACITY: usize = 4096;
const INFINITE: u32 = 0xffff_ffff;
const WM_HOTKEY: u32 = 0x312;
const WM_GETMINMAXINFO: u32 = 0x24;
const SMTO_ABORTIFHUNG: u32 = 2;
const MOD_WIN: u32 = 8;
const MOD_ALT: u32 = 1;
const VK_TAB: u32 = 9;
const VK_ESCAPE: u32 = 0x1b;
const VK_LEFT: u32 = 0x25;
const VK_RIGHT: u32 = 0x27;
const VK_UP: u32 = 0x26;
const VK_DOWN: u32 = 0x28;
const E_NOINTERFACE: i32 = 0x80004002u32 as i32;
const E_FAIL: i32 = 0x80004005u32 as i32;
const E_NOTIMPL: i32 = 0x80004001u32 as i32;
const E_POINTER: i32 = 0x80004003u32 as i32;
const E_INVALIDARG: i32 = 0x80070057u32 as i32;
const E_ACCESSDENIED: i32 = 0x80070005u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point { x: i32, y: i32 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }

#[repr(C)]
struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }

#[repr(C)]
struct WindowPlacement { length: u32, flags: u32, show: u32, min: Point, max: Point, normal: Rect }

#[repr(C)]
#[derive(Default)]
struct MinMaxInfo { reserved: Point, max_size: Point, max_position: Point, min_track: Point, max_track: Point }

#[repr(C)]
struct ArrangementInfo {
    window: Hwnd, command: u32, reserved: u32, point: Point, source: u32, thread: u32,
    action: u32, display: Rect, hit: u32, target: Rect, duration: u32, padding: u32,
    insert_after: Hwnd, style: u32, tail: [u8; 12],
}

#[repr(C)]
struct WcaData { attribute: u32, data: *const c_void, size: usize }

#[repr(C)]
struct OsVersion { size: u32, major: u32, minor: u32, build: u32, platform: u32, extra: [u16; 128] }

#[repr(C)]
struct StartupInfo {
    size: u32, reserved: *mut u16, desktop: *mut u16, title: *mut u16, x: u32, y: u32, width: u32, height: u32,
    x_chars: u32, y_chars: u32, fill: u32, flags: u32, show: u16, reserved2_size: u16, reserved2: *mut u8,
    stdin: isize, stdout: isize, stderr: isize,
}

#[repr(C)]
struct ProcessInfo { process: isize, thread: isize, pid: u32, tid: u32 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTime { low: u32, high: u32 }

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid { a: u32, b: u16, c: u16, d: [u8; 8] }

#[repr(C)]
struct RpcCallAttributesV2A {
    version: u32, flags: u32, server_name_len: u32, server_name: *mut u8,
    client_name_len: u32, client_name: *mut u8, auth_level: u32, auth_service: u32,
    null_session: Bool, kernel_caller: Bool, protocol: u32, is_client_local: u32,
    client_pid: isize, call_status: u32, call_type: u32, local_address: *mut c_void,
    op_num: u16, interface_uuid: Guid,
}

const IID_IUNKNOWN: Guid = Guid { a: 0, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_DESKTOP: Guid = Guid { a: 0xa5cd92ff, b: 0x29be, c: 0x454c, d: [0x8d, 0x04, 0xd8, 0x28, 0x79, 0xfb, 0x3f, 0x1b] };

#[repr(C)]
struct Msg { hwnd: Hwnd, message: u32, wparam: usize, lparam: isize, time: u32, pt: Point, private: u32 }

#[repr(C)]
struct WndClass {
    style: u32,
    proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    class_extra: i32,
    window_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> Bool, param: isize) -> Bool;
    fn IsWindow(hwnd: Hwnd) -> Bool;
    fn IsWindowVisible(hwnd: Hwnd) -> Bool;
    fn GetWindow(hwnd: Hwnd, command: u32) -> Hwnd;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> Bool;
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> isize;
    fn MonitorFromPoint(point: Point, flags: u32) -> isize;
    fn GetShellWindow() -> Hwnd;
    fn SetShellWindow(hwnd: Hwnd) -> Bool;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> Bool;
    fn GetForegroundWindow() -> Hwnd;
    fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
    fn FindWindowW(class: *const u16, title: *const u16) -> Hwnd;
    fn FindWindowExW(parent: Hwnd, after: Hwnd, class: *const u16, title: *const u16) -> Hwnd;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> Bool;
    fn GetWindowPlacement(hwnd: Hwnd, placement: *mut WindowPlacement) -> Bool;
    fn SetWindowPlacement(hwnd: Hwnd, placement: *const WindowPlacement) -> Bool;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, width: i32, height: i32, flags: u32) -> Bool;
    fn RegisterHotKey(hwnd: Hwnd, id: i32, modifiers: u32, key: u32) -> Bool;
    fn UnregisterHotKey(hwnd: Hwnd, id: i32) -> Bool;
    fn SetWinEventHook(first: u32, last: u32, module: isize, callback: WinEventProc, pid: u32, tid: u32, flags: u32) -> isize;
    fn UnhookWinEvent(hook: isize) -> Bool;
    fn RegisterShellHookWindow(hwnd: Hwnd) -> Bool;
    fn DeregisterShellHookWindow(hwnd: Hwnd) -> Bool;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: isize) -> Bool;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, width: i32, height: i32,
        parent: Hwnd, menu: isize, instance: isize, param: *const c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> Bool;
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn PostMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> Bool;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, first: u32, last: u32) -> Bool;
    fn TranslateMessage(msg: *const Msg) -> Bool;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn SetTimer(hwnd: Hwnd, id: usize, delay: u32, callback: Option<unsafe extern "system" fn(Hwnd, u32, usize, u32)>) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> Bool;
    fn SendMessageTimeoutW(hwnd: Hwnd, message: u32, wp: usize, lp: isize, flags: u32, timeout: u32,
        result: *mut usize) -> isize;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetCurrentProcessId() -> u32;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn GetModuleFileNameW(module: isize, path: *mut u16, size: u32) -> u32;
    fn OpenProcess(access: u32, inherit: Bool, pid: u32) -> isize;
    fn GetProcessTimes(process: isize, created: *mut FileTime, exited: *mut FileTime,
        kernel: *mut FileTime, user: *mut FileTime) -> Bool;
    fn GetApplicationUserModelId(process: isize, length: *mut u32, id: *mut u16) -> u32;
    fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> Bool;
    fn CloseHandle(handle: isize) -> Bool;
    fn WaitForSingleObject(handle: isize, millis: u32) -> u32;
    fn CreateFileMappingW(file: isize, attributes: *const c_void, protection: u32, high: u32, low: u32,
        name: *const u16) -> isize;
    fn MapViewOfFile(mapping: isize, access: u32, high: u32, low: u32, bytes: usize) -> *mut c_void;
    fn UnmapViewOfFile(view: *const c_void) -> Bool;
    fn CreateProcessW(app: *const u16, command: *mut u16, process_attrs: *const c_void, thread_attrs: *const c_void,
        inherit: Bool, flags: u32, environment: *const c_void, directory: *const u16, startup: *const StartupInfo,
        info: *mut ProcessInfo) -> Bool;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" { fn RtlGetVersion(version: *mut OsVersion) -> i32; }

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(key: isize, subkey: *const u16, value: *const u16, flags: u32,
        kind: *mut u32, data: *mut c_void, size: *mut u32) -> u32;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *mut c_void, size: u32) -> i32;
    fn DwmSetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *const c_void, size: u32) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoCreateGuid(guid: *mut Guid) -> i32;
}

#[link(name = "rpcrt4", kind = "raw-dylib")]
extern "system" { fn RpcServerInqCallAttributesA(binding: *const c_void, attributes: *mut c_void) -> u32; }

fn caller_pid() -> Option<u32> {
    let mut attributes: RpcCallAttributesV2A = unsafe { zeroed() };
    attributes.version = 2;
    attributes.flags = 0x10; // RPC_QUERY_CLIENT_PID, local RPC only.
    let status = unsafe { RpcServerInqCallAttributesA(std::ptr::null(), &mut attributes as *mut _ as *mut c_void) };
    if status == 1725 { return Some(unsafe { GetCurrentProcessId() }); } // In-process COM call.
    if status == 0 && attributes.client_pid > 0 && attributes.client_pid <= u32::MAX as isize {
        Some(attributes.client_pid as u32)
    } else { None }
}

fn new_guid() -> Result<Guid, String> {
    let mut guid = Guid { a: 0, b: 0, c: 0, d: [0; 8] };
    let hr = unsafe { CoCreateGuid(&mut guid) };
    if hr < 0 { Err(format!("CoCreateGuid failed: 0x{:08x}", hr as u32)) } else { Ok(guid) }
}

fn process_start(pid: u32) -> Option<u64> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle == 0 { return None; }
    let (mut created, mut exited, mut kernel, mut user) =
        (FileTime::default(), FileTime::default(), FileTime::default(), FileTime::default());
    let ok = unsafe { GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user) } != 0;
    unsafe { CloseHandle(handle); }
    ok.then_some(((created.high as u64) << 32) | created.low as u64)
}

fn process_app_id(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle == 0 { return None; }
    let mut length = 0u32;
    let status = unsafe { GetApplicationUserModelId(handle, &mut length, std::ptr::null_mut()) };
    if status != 122 || length == 0 || length > 1024 { unsafe { CloseHandle(handle); } return None; }
    let mut text = vec![0u16; length as usize];
    let result = unsafe { GetApplicationUserModelId(handle, &mut length, text.as_mut_ptr()) };
    unsafe { CloseHandle(handle); }
    if result != 0 || length == 0 || length as usize > text.len() { return None; }
    let end = text.iter().position(|&unit| unit == 0).unwrap_or(length as usize);
    String::from_utf16(&text[..end]).ok()
}

fn state_path() -> Result<PathBuf, String> {
    let root = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is unavailable")?;
    Ok(PathBuf::from(root).join("RustyShell").join("desktops.txt"))
}

fn parse_guid(text: &str) -> Option<Guid> {
    let parts: Vec<_> = text.split('-').collect();
    if parts.len() != 5 || parts[3].len() != 4 || parts[4].len() != 12 { return None; }
    let bytes = format!("{}{}", parts[3], parts[4]);
    let mut d = [0u8; 8];
    for (index, byte) in d.iter_mut().enumerate() { *byte = u8::from_str_radix(&bytes[index * 2..index * 2 + 2], 16).ok()?; }
    Some(Guid { a: u32::from_str_radix(parts[0], 16).ok()?, b: u16::from_str_radix(parts[1], 16).ok()?,
        c: u16::from_str_radix(parts[2], 16).ok()?, d })
}

fn guid_text(id: Guid) -> String {
    format!("{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        id.a, id.b, id.c, id.d[0], id.d[1], id.d[2], id.d[3], id.d[4], id.d[5], id.d[6], id.d[7])
}

fn hex_name(name: &str) -> String {
    name.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<Vec<_>>().concat()
}

fn unhex_name(text: &str) -> Option<String> {
    if text.len() % 2 != 0 || text.len() > 512 { return None; }
    let bytes: Option<Vec<u8>> = (0..text.len()).step_by(2)
        .map(|offset| u8::from_str_radix(&text[offset..offset + 2], 16).ok()).collect();
    String::from_utf8(bytes?).ok()
}

fn windows_desktops() -> Vec<Guid> {
    let mut bytes = vec![0u8; 16 * 128];
    let mut size = bytes.len() as u32;
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
    let value = wide("VirtualDesktopIDs");
    let status = unsafe { RegGetValueW(0x8000_0001u32 as i32 as isize, key.as_ptr(), value.as_ptr(), 0x8,
        std::ptr::null_mut(), bytes.as_mut_ptr().cast(), &mut size) };
    if status != 0 || size == 0 || size % 16 != 0 || size as usize > bytes.len() { return Vec::new(); }
    bytes[..size as usize].chunks_exact(16).map(|chunk| unsafe { std::ptr::read_unaligned(chunk.as_ptr() as *const Guid) }).collect()
}

fn windows_desktop_name(id: Guid, index: usize) -> String {
    let key = wide(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops\Desktops\{{{}}}", guid_text(id)));
    let value = wide("Name");
    let mut text = [0u16; 257];
    let mut bytes = (text.len() * 2) as u32;
    let status = unsafe { RegGetValueW(0x8000_0001u32 as i32 as isize, key.as_ptr(), value.as_ptr(), 0x2,
        std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut bytes) };
    if status == 0 && bytes >= 2 && bytes as usize <= text.len() * 2 && bytes % 2 == 0 {
        let end = text.iter().position(|&unit| unit == 0).unwrap_or((bytes / 2) as usize);
        if end > 0 { if let Ok(name) = String::from_utf16(&text[..end]) { return name; } }
    }
    tf!("Desktop {0}", index)
}

fn saved_desktops() -> Option<(Vec<Guid>, Vec<String>)> {
    let content = std::fs::read_to_string(state_path().ok()?).ok()?;
    if content.len() > 1_000_000 { return None; }
    let mut ids = Vec::new();
    let mut names = Vec::new();
    for line in content.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("D") { continue; }
        let id = parse_guid(fields.next()?)?;
        let name = unhex_name(fields.next()?)?;
        if ids.contains(&id) || ids.len() == 128 { return None; }
        ids.push(id);
        names.push(name);
    }
    (!ids.is_empty()).then_some((ids, names))
}

#[repr(C)]
struct DesktopVtable {
    query: unsafe extern "system" fn(*mut DesktopCom, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut DesktopCom) -> u32,
    release: unsafe extern "system" fn(*mut DesktopCom) -> u32,
    current: unsafe extern "system" fn(*mut DesktopCom, Hwnd, *mut Bool) -> i32,
    id: unsafe extern "system" fn(*mut DesktopCom, Hwnd, *mut Guid) -> i32,
    move_to: unsafe extern "system" fn(*mut DesktopCom, Hwnd, *const Guid) -> i32,
}

#[repr(C)]
struct DesktopCom { vtable: *const DesktopVtable, refs: AtomicU32 }

unsafe extern "system" fn desktop_query(this: *mut DesktopCom, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = std::ptr::null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_DESKTOP { return E_NOINTERFACE; }
    desktop_add_ref(this);
    *out = this as *mut c_void;
    0
}

unsafe extern "system" fn desktop_add_ref(this: *mut DesktopCom) -> u32 { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
unsafe extern "system" fn desktop_release(this: *mut DesktopCom) -> u32 {
    let refs = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if refs == 0 { drop(Box::from_raw(this)); }
    refs
}

unsafe extern "system" fn desktop_current(_this: *mut DesktopCom, hwnd: Hwnd, out: *mut Bool) -> i32 {
    if out.is_null() { return E_POINTER; }
    *out = 0;
    if IsWindow(hwnd) == 0 { return E_INVALIDARG; }
    let owner = GetWindow(hwnd, GW_OWNER);
    let Ok(shared) = SHARED.lock() else { return E_FAIL; };
    let Some(shared) = shared.as_ref() else { return E_NOTIMPL; };
    let desktop = shared.pending.get(&hwnd).or_else(|| shared.windows.get(&owner))
        .or_else(|| shared.windows.get(&hwnd)).map(|w| w.1).unwrap_or(shared.active);
    *out = i32::from(desktop == shared.active);
    0
}

unsafe extern "system" fn desktop_id(_this: *mut DesktopCom, hwnd: Hwnd, out: *mut Guid) -> i32 {
    if out.is_null() { return E_POINTER; }
    *out = Guid { a: 0, b: 0, c: 0, d: [0; 8] };
    if IsWindow(hwnd) == 0 { return E_INVALIDARG; }
    let owner = GetWindow(hwnd, GW_OWNER);
    let Ok(shared) = SHARED.lock() else { return E_FAIL; };
    let Some(shared) = shared.as_ref() else { return E_NOTIMPL; };
    let desktop = shared.pending.get(&hwnd).or_else(|| shared.windows.get(&owner))
        .or_else(|| shared.windows.get(&hwnd)).map(|w| w.1).unwrap_or(shared.active);
    let Some(id) = shared.desktops.get(desktop) else { return E_FAIL; };
    *out = *id;
    0
}

unsafe extern "system" fn desktop_move(_this: *mut DesktopCom, hwnd: Hwnd, target: *const Guid) -> i32 {
    if target.is_null() { return E_POINTER; }
    if IsWindow(hwnd) == 0 { return E_INVALIDARG; }
    if caller_pid() != Some(window_pid(hwnd)) { return E_ACCESSDENIED; }
    let wanted = *target;
    let pid = window_pid(hwnd);
    let Ok(mut guard) = SHARED.lock() else { return E_FAIL; };
    let Some(shared) = guard.as_mut() else { return E_NOTIMPL; };
    if !shared.all && pid != GetCurrentProcessId() { return E_ACCESSDENIED; }
    let Some(index) = shared.desktops.iter().position(|id| *id == wanted) else { return E_INVALIDARG; };
    shared.pending.insert(hwnd, (pid, index));
    let receiver = shared.receiver;
    drop(guard);
    if PostMessageW(receiver, WM_APP_DESKTOP_MOVE, 0, hwnd) == 0 {
        if let Ok(mut guard) = SHARED.lock() {
            if let Some(shared) = guard.as_mut() { shared.pending.remove(&hwnd); }
        }
        return E_FAIL;
    }
    0
}

static DESKTOP_VTABLE: DesktopVtable = DesktopVtable {
    query: desktop_query, add_ref: desktop_add_ref, release: desktop_release,
    current: desktop_current, id: desktop_id, move_to: desktop_move,
};

/// Answer the public desktop service through the shared broker when this process owns the shell HWND.
pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut *mut c_void) -> Option<i32> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    let service = &*(sid as *const Guid);
    if *service != IID_DESKTOP { return None; }
    *out = std::ptr::null_mut();
    if build_check().is_err() { return Some(E_NOTIMPL); }
    let shell = GetShellWindow();
    if shell == 0 || window_pid(shell) != GetCurrentProcessId() { return Some(E_NOTIMPL); }
    if !SHARED.lock().is_ok_and(|state| state.is_some()) { return Some(E_NOTIMPL); }
    let desktop = Box::into_raw(Box::new(DesktopCom { vtable: &DESKTOP_VTABLE, refs: AtomicU32::new(1) }));
    let hr = desktop_query(desktop, iid as *const Guid, out);
    desktop_release(desktop);
    Some(hr)
}

#[derive(Clone, Copy)]
struct Window { pid: u32, monitor: isize, rect: Rect, visible: bool, cloak: u32 }

#[derive(Default)]
struct Inventory { windows: BTreeMap<Hwnd, Window>, events: u64, foreground: Hwnd, shell_message: u32 }

struct ManagedWindow {
    pid: u32, app_id: Option<String>, desktop: usize, hidden_by_us: bool, original: Option<WindowPlacement>,
}

#[derive(Clone, Copy)]
struct ResizeNeighbor { hwnd: Hwnd, frame: Rect, min: Point }
struct ResizeLink { dragged: Hwnd, dragged_frame: Rect, neighbors: [Vec<ResizeNeighbor>; 4] }

struct DesktopShared {
    desktops: Vec<Guid>, active: usize, windows: BTreeMap<Hwnd, (u32, usize)>,
    pending: BTreeMap<Hwnd, (u32, usize)>, receiver: Hwnd, all: bool,
}
static SHARED: Mutex<Option<DesktopShared>> = Mutex::new(None);
static LAUNCH_WANTS: Mutex<BTreeMap<(u32, u64), Guid>> = Mutex::new(BTreeMap::new());

/// Record a desktop requested by our launcher after process creation and before its first window.
pub fn launched_on(pid: u32, desktop: &str) -> Result<(), String> {
    let id = parse_guid(desktop).ok_or("invalid desktop GUID")?;
    let start = process_start(pid).ok_or("process start time unavailable")?;
    let mut wants = LAUNCH_WANTS.lock().map_err(|_| "launch state unavailable")?;
    if wants.len() >= 256 { wants.clear(); }
    wants.insert((pid, start), id);
    Ok(())
}

fn publish(manager: &Manager) {
    if let Ok(mut shared) = SHARED.lock() {
        let pending = shared.as_mut().map_or_else(BTreeMap::new, |state| std::mem::take(&mut state.pending));
        *shared = Some(DesktopShared { desktops: manager.desktops.clone(), active: manager.active,
            windows: manager.windows.iter().map(|(&hwnd, state)| (hwnd, (state.pid, state.desktop))).collect(),
            pending, receiver: manager.receiver, all: manager.all });
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RecoveryEntry { hwnd: Hwnd, pid: u32, _pad: u32, start: u64 }

#[repr(C)]
struct RecoveryData { count: AtomicU32, entries: [RecoveryEntry; RECOVERY_CAPACITY] }

struct RecoveryMapping { handle: isize, view: *mut RecoveryData }

impl RecoveryMapping {
    fn start() -> Result<Self, String> {
        let bytes = std::mem::size_of::<RecoveryData>();
        let handle = unsafe { CreateFileMappingW(-1, std::ptr::null(), PAGE_READWRITE, 0, bytes as u32, std::ptr::null()) };
        if handle == 0 { return Err("recovery mapping unavailable".into()); }
        let view = unsafe { MapViewOfFile(handle, FILE_MAP_WRITE, 0, 0, bytes) } as *mut RecoveryData;
        if view.is_null() { unsafe { CloseHandle(handle); } return Err("recovery view unavailable".into()); }
        unsafe { std::ptr::write(&mut (*view).count, AtomicU32::new(0)); }
        if let Err(error) = start_watcher(handle) {
            unsafe { UnmapViewOfFile(view.cast()); CloseHandle(handle); }
            return Err(error);
        }
        Ok(Self { handle, view })
    }

    fn record(&mut self, hwnd: Hwnd, pid: u32) -> Result<(), String> {
        let count = unsafe { (*self.view).count.load(Ordering::Relaxed) as usize };
        let start = process_start(pid).ok_or("process start time unavailable for recovery")?;
        if count == RECOVERY_CAPACITY {
            // full: in the place of a window that is gone
            let entries = unsafe { &mut (*self.view).entries };
            let free = entries.iter_mut().find(|entry| window_pid(entry.hwnd) != entry.pid).ok_or("recovery mapping full")?;
            *free = RecoveryEntry { hwnd, pid, _pad: 0, start };
            return Ok(());
        }
        unsafe { (*self.view).entries[count] = RecoveryEntry { hwnd, pid, _pad: 0, start }; }
        unsafe { (*self.view).count.store((count + 1) as u32, Ordering::Release); }
        Ok(())
    }
}

impl Drop for RecoveryMapping {
    fn drop(&mut self) { unsafe { UnmapViewOfFile(self.view.cast()); CloseHandle(self.handle); } }
}

struct Manager {
    desktops: Vec<Guid>, names: Vec<String>, active: usize, windows: BTreeMap<Hwnd, ManagedWindow>, all: bool,
    own: Vec<Hwnd>, rights: Option<Rights>, hotkeys: Vec<i32>, receiver: Hwnd, watched: BTreeSet<(Hwnd, u32)>,
    recovery: Option<RecoveryMapping>, saved: RefCell<String>, deadline: std::time::Instant, resize: Option<ResizeLink>,
}

/// 0 is the desktop, which is Rusty Explorer's.
fn give_focus(target: Option<Hwnd>) {
    let Some(target) = target else { return; };
    let target = if target != 0 { target } else { unsafe { FindWindowW(wide("Progman").as_ptr(), std::ptr::null()) } };
    if target != 0 { switcher::come_to_front(target); }
}

impl Manager {
    fn new(all: bool, receiver: Hwnd) -> Result<Self, String> {
        let (desktops, names) = if let Some(saved) = saved_desktops() { saved } else {
            let mut desktops = windows_desktops();
            if desktops.is_empty() { desktops.push(new_guid()?); }
            let names = desktops.iter().enumerate().map(|(index, &id)| windows_desktop_name(id, index + 1)).collect();
            (desktops, names)
        };
        Ok(Self { desktops, names, active: 0, windows: BTreeMap::new(), all,
            own: Vec::new(), rights: None, hotkeys: Vec::new(), receiver, watched: BTreeSet::new(),
            recovery: None, saved: RefCell::new(String::new()), deadline: std::time::Instant::now(), resize: None })
    }

    fn restore_windows(&mut self) {
        let Ok(content) = std::fs::read_to_string(state_path().unwrap_or_default()) else { return; };
        if content.len() > 1_000_000 { return; }
        for line in content.lines() {
            let mut fields = line.split_whitespace();
            if fields.next() != Some("W") { continue; }
            let (Some(hwnd), Some(pid), Some(start), Some(id)) =
                (fields.next(), fields.next(), fields.next(), fields.next()) else { continue; };
            let (Ok(hwnd), Ok(pid), Ok(start), Some(id)) =
                (hwnd.parse::<Hwnd>(), pid.parse::<u32>(), start.parse::<u64>(), parse_guid(id)) else { continue; };
            if window_pid(hwnd) != pid || process_start(pid) != Some(start) { continue; }
            let Some(index) = self.desktops.iter().position(|desktop| *desktop == id) else { continue; };
            self.add(hwnd, index);
            if let Some(window) = self.windows.get_mut(&hwnd) {
                window.desktop = index;
                // hidden by the one before us, which didn't end well
                let mut cloak = 0u32;
                let hr = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut c_void, 4) };
                window.hidden_by_us = hr >= 0 && cloak & 2 != 0;
            }
        }
    }

    fn resize_start(&mut self, dragged: Hwnd) {
        self.resize = None;
        // beside Rusty Explorer, windows only follow each other when it says so
        if crate::serve::together() { return; }
        let Some(first) = self.windows.get(&dragged) else { return; };
        if first.hidden_by_us { return; }
        let Some(frame) = frame_bounds(dragged) else { return; };
        let mut groups: [Vec<ResizeNeighbor>; 4] = std::array::from_fn(|_| Vec::new());
        for (&neighbor, other) in &self.windows {
            if neighbor == dragged || other.hidden_by_us || other.desktop != first.desktop { continue; }
            if unsafe { MonitorFromWindow(neighbor, MONITOR_DEFAULTTONEAREST) }
                != unsafe { MonitorFromWindow(dragged, MONITOR_DEFAULTTONEAREST) } { continue; }
            let Some(adjacent) = frame_bounds(neighbor) else { continue; };
            let overlap_y = frame.bottom.min(adjacent.bottom) - frame.top.max(adjacent.top);
            let overlap_x = frame.right.min(adjacent.right) - frame.left.max(adjacent.left);
            let side = if overlap_y > 8 && (adjacent.right - frame.left).abs() <= 8 { Some(0) }
                else if overlap_y > 8 && (frame.right - adjacent.left).abs() <= 8 { Some(1) }
                else if overlap_x > 8 && (adjacent.bottom - frame.top).abs() <= 8 { Some(2) }
                else if overlap_x > 8 && (frame.bottom - adjacent.top).abs() <= 8 { Some(3) }
                else { None };
            if let Some(index) = side {
                groups[index].push(ResizeNeighbor { hwnd: neighbor, frame: adjacent, min: min_track(neighbor) });
            }
        }
        if groups.iter().any(|group| !group.is_empty()) {
            self.resize = Some(ResizeLink { dragged, dragged_frame: frame, neighbors: groups });
        }
    }

    fn resize_tick(&mut self, dragged: Hwnd) {
        let Some(link) = self.resize.as_ref() else { return; };
        if link.dragged != dragged { return; }
        let Some(now) = frame_bounds(dragged) else { return; };
        let edges = [now.left, now.right, now.top, now.bottom];
        let old_edges = [link.dragged_frame.left, link.dragged_frame.right, link.dragged_frame.top, link.dragged_frame.bottom];
        let Some(index) = (0..4).filter(|&index| !link.neighbors[index].is_empty())
            .max_by_key(|&index| (edges[index] - old_edges[index]).abs()) else { return; };
        let edge = edges[index];
        let old = old_edges[index];
        if edge == old { return; }
        let mut targets = Vec::new();
        for neighbor in &link.neighbors[index] {
            if unsafe { IsWindow(neighbor.hwnd) } == 0 { return; }
            let mut target = neighbor.frame;
            match index { 0 => target.right = edge, 1 => target.left = edge,
                2 => target.bottom = edge, _ => target.top = edge }
            if target.right - target.left < neighbor.min.x || target.bottom - target.top < neighbor.min.y { return; }
            targets.push((neighbor.hwnd, target));
        }
        for (hwnd, target) in targets { let _ = place_visible_frame(hwnd, target); }
    }

    fn save(&self) -> Result<(), String> {
        let path = state_path()?;
        let folder = path.parent().ok_or("state folder unavailable")?;
        std::fs::create_dir_all(folder).map_err(|error| format!("desktop state directory: {error}"))?;
        let mut data = String::from("rusty-shell-desktops-1\n");
        for (id, name) in self.desktops.iter().zip(&self.names) {
            data.push_str(&format!("D {} {}\n", guid_text(*id), hex_name(name)));
        }
        for (&hwnd, window) in &self.windows {
            if window_pid(hwnd) != window.pid { continue; }
            let Some(start) = process_start(window.pid) else { continue; };
            data.push_str(&format!("W {hwnd} {} {start} {}\n", window.pid, guid_text(self.desktops[window.desktop])));
        }
        if *self.saved.borrow() == data { return Ok(()); }
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, &data).map_err(|error| format!("desktop state write: {error}"))?;
        std::fs::rename(&temporary, &path).map_err(|error| format!("desktop state replace: {error}"))?;
        *self.saved.borrow_mut() = data;
        Ok(())
    }

    fn add(&mut self, hwnd: Hwnd, desktop: usize) {
        let pid = window_pid(hwnd);
        if pid == 0 || (!self.all && pid != unsafe { GetCurrentProcessId() }) { return; }
        if self.windows.get(&hwnd).is_some_and(|window| window.pid == pid) { return; }
        self.windows.remove(&hwnd);
        if pid != unsafe { GetCurrentProcessId() } && !self.watched.contains(&(hwnd, pid)) {
            let result = self.recovery.as_mut().ok_or_else(|| "recovery process unavailable".to_string())
                .and_then(|mapping| mapping.record(hwnd, pid));
            if let Err(error) = result {
                eprintln!("new window recovery unavailable: {error}");
                return;
            }
            self.watched.insert((hwnd, pid));
        }
        self.windows.entry(hwnd).or_insert(ManagedWindow {
            pid, app_id: process_app_id(pid), desktop, hidden_by_us: false, original: None,
        });
    }

    fn assign_new(&mut self, hwnd: Hwnd, fallback: usize) {
        let pid = window_pid(hwnd);
        let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
        let app_id = process_app_id(pid);
        let wanted = process_start(pid).and_then(|start| LAUNCH_WANTS.lock().ok()
            .and_then(|wants| wants.get(&(pid, start)).copied()))
            .and_then(|id| self.desktops.iter().position(|desktop| *desktop == id));
        let desktop = self.windows.get(&owner).map(|window| window.desktop)
            .or(wanted)
            .or_else(|| self.windows.values().find(|window| window.pid == pid).map(|window| window.desktop))
            .or_else(|| app_id.as_ref().and_then(|id| self.windows.values()
                .find(|window| window.app_id.as_ref() == Some(id)).map(|window| window.desktop)))
            .unwrap_or(fallback);
        self.add(hwnd, desktop);
    }

    fn remove_desktop(&mut self) {
        if self.desktops.len() <= 1 { return; }
        let removed = self.active;
        let next = if removed == 0 { 1 } else { removed - 1 };
        for window in self.windows.values_mut() {
            if window.desktop == removed { window.desktop = next; }
            if window.desktop > removed { window.desktop -= 1; }
        }
        self.desktops.remove(removed);
        self.names.remove(removed);
        self.active = if next > removed { next - 1 } else { next };
    }

    fn switch_next(&self) -> usize {
        let windows: Vec<Hwnd> = self.windows.iter().filter_map(|(&hwnd, state)| {
            if state.desktop == self.active && !state.hidden_by_us && unsafe { IsWindowVisible(hwnd) } != 0 {
                Some(hwnd)
            } else { None }
        }).collect();
        if windows.is_empty() { return 0; }
        let current = unsafe { GetForegroundWindow() };
        let next = windows.iter().position(|&hwnd| hwnd == current).map_or(0, |index| (index + 1) % windows.len());
        unsafe { SetForegroundWindow(windows[next]); }
        windows.len()
    }

    /// Who gets the keyboard after the desktop changed: a window that is hidden now must not keep it.
    /// The one used last here, or the desktop itself (`Some(0)`); `None` when it is fine as it is.
    fn next_focus(&self) -> Option<Hwnd> {
        let front = unsafe { GetForegroundWindow() };
        if front != 0 && !self.windows.get(&front).is_some_and(|window| window.hidden_by_us) { return None; }
        let here = |hwnd: &Hwnd| self.windows.get(hwnd).is_some_and(|window| window.desktop == self.active && !window.hidden_by_us)
            && unsafe { IsWindowVisible(*hwnd) != 0 && IsIconic(*hwnd) == 0 };
        Some(switcher::recent().into_iter().find(here).unwrap_or(0))
    }

    fn reconcile(&mut self) {
        let active = self.active;
        let own_pid = unsafe { GetCurrentProcessId() };
        let desktops: BTreeMap<Hwnd, usize> = self.windows.iter().map(|(&h, w)| (h, w.desktop)).collect();
        for (&hwnd, window) in &mut self.windows {
            if window_pid(hwnd) != window.pid { continue; }
            let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
            let desktop = desktops.get(&owner).copied().unwrap_or(window.desktop);
            let hide = desktop != active;
            if hide == window.hidden_by_us { continue; }
            let result = if window.pid == own_pid { cloak_own(hwnd, hide) }
                else if let Some(rights) = &self.rights { cloak_foreign(rights.wca, hwnd, hide) }
                else { Err("no shell rights".into()) };
            if result.is_ok() { window.hidden_by_us = hide; }
        }
    }

    fn snap(&mut self, hwnd: Hwnd, key: u32) -> Result<(), String> {
        let pid = window_pid(hwnd);
        if pid == 0 || (!self.all && pid != unsafe { GetCurrentProcessId() }) { return Err("window is outside this trial".into()); }
        self.add(hwnd, self.active);
        if !self.windows.contains_key(&hwnd) { return Err("window recovery is unavailable".into()); }
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MonitorInfo {
            size: std::mem::size_of::<MonitorInfo>() as u32, monitor: Rect::default(), work: Rect::default(), flags: 0,
        };
        if monitor == 0 || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 { return Err("monitor work area unavailable".into()); }
        let state = self.windows.entry(hwnd).or_insert(ManagedWindow {
            pid, app_id: process_app_id(pid), desktop: self.active, hidden_by_us: false, original: None,
        });
        if state.original.is_none() {
            let mut placement: WindowPlacement = unsafe { zeroed() };
            placement.length = std::mem::size_of::<WindowPlacement>() as u32;
            if unsafe { GetWindowPlacement(hwnd, &mut placement) } == 0 { return Err("GetWindowPlacement failed".into()); }
            state.original = Some(placement);
        }
        let work = info.work;
        let width = work.right - work.left;
        let height = work.bottom - work.top;
        if width <= 1 || height <= 1 { return Err("invalid monitor work area".into()); }
        let old = frame_bounds(hwnd).unwrap_or(work);
        let left = if key == VK_LEFT { true } else if key == VK_RIGHT { false } else { old.left < work.left + width / 2 };
        let top = if key == VK_UP { true } else if key == VK_DOWN { false } else { old.top < work.top + height / 2 };
        let quarter = matches!(key, VK_UP | VK_DOWN) && (old.right - old.left) <= width / 2 + 4;
        let target = Rect {
            left: if left { work.left } else { work.left + width / 2 },
            right: if left { work.left + width / 2 } else { work.right },
            top: if quarter && top { work.top } else if quarter { work.top + height / 2 } else { work.top },
            bottom: if quarter && top { work.top + height / 2 } else { work.bottom },
        };
        unsafe { ShowWindow(hwnd, SW_RESTORE); }
        let mut raw = Rect::default();
        if unsafe { GetWindowRect(hwnd, &mut raw) } == 0 { return Err("GetWindowRect failed".into()); }
        let frame = frame_bounds(hwnd).unwrap_or(raw);
        let x = target.left + raw.left - frame.left;
        let y = target.top + raw.top - frame.top;
        let w = target.right - target.left + (raw.right - raw.left) - (frame.right - frame.left);
        let h = target.bottom - target.top + (raw.bottom - raw.top) - (frame.bottom - frame.top);
        if w < 1 || h < 1 || unsafe { SetWindowPos(hwnd, 0, x, y, w, h, 0x0014) } == 0 {
            return Err("SetWindowPos failed".into());
        }
        Ok(())
    }

    fn snap_zone(&mut self, hwnd: Hwnd, layout: usize, zone: usize) -> Result<(), String> {
        let pid = window_pid(hwnd);
        if pid == 0 || (!self.all && pid != unsafe { GetCurrentProcessId() }) {
            return Err("window is outside this trial".into());
        }
        self.add(hwnd, self.active);
        if !self.windows.contains_key(&hwnd) { return Err("window recovery is unavailable".into()); }
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32,
            monitor: Rect::default(), work: Rect::default(), flags: 0 };
        if monitor == 0 || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 { return Err("monitor unavailable".into()); }
        let Some((left, top, right, bottom)) = switcher::layout_zone(layout, zone,
            (info.work.left, info.work.top, info.work.right, info.work.bottom)) else { return Err("invalid zone".into()); };
        let target = Rect { left, top, right, bottom };
        let min = min_track(hwnd);
        if target.right - target.left < min.x || target.bottom - target.top < min.y {
            return Err("zone is too small for window".into());
        }
        if let Some(state) = self.windows.get_mut(&hwnd) {
            if state.original.is_none() {
                let mut placement: WindowPlacement = unsafe { zeroed() };
                placement.length = std::mem::size_of::<WindowPlacement>() as u32;
                if unsafe { GetWindowPlacement(hwnd, &mut placement) } != 0 { state.original = Some(placement); }
            }
        }
        unsafe { ShowWindow(hwnd, SW_RESTORE); }
        place_visible_frame(hwnd, target)
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        let _ = self.save();
        for (&hwnd, state) in &self.windows {
            if window_pid(hwnd) != state.pid { continue; }
            if state.hidden_by_us {
                if state.pid == unsafe { GetCurrentProcessId() } { let _ = cloak_own(hwnd, false); }
                else if let Some(rights) = &self.rights { let _ = cloak_foreign(rights.wca, hwnd, false); }
            }
            // a trial puts the windows back where they were; for the user they stay
            if let Some(placement) = state.original.as_ref().filter(|_| !crate::serve::together()) { unsafe { SetWindowPlacement(hwnd, placement); } }
        }
        for &id in &self.hotkeys { unsafe { UnregisterHotKey(self.receiver, id); } }
        for &hwnd in self.own.iter().rev() { unsafe { DestroyWindow(hwnd); } }
    }
}

thread_local! { static INVENTORY: RefCell<Inventory> = RefCell::new(Inventory::default()); }
thread_local! { static MANAGER: RefCell<Option<Manager>> = const { RefCell::new(None) }; }
thread_local! { static SWITCH_STARTED: RefCell<Option<std::time::Instant>> = const { RefCell::new(None) }; }
static RECEIVER: AtomicIsize = AtomicIsize::new(0);
static MISSED: AtomicU32 = AtomicU32::new(0);

type AcquireIam = unsafe extern "system" fn(*mut u64) -> Bool;
/// Takes the key itself, not its address.
type EnableIam = unsafe extern "system" fn(u64, Bool) -> Bool;
type SetWca = unsafe extern "system" fn(Hwnd, *const WcaData) -> Bool;
type RegisterArrangement = unsafe extern "system" fn(Hwnd, Bool) -> Bool;
type EnableBehavior = unsafe extern "system" fn(u32, u32) -> Bool;

struct Rights { key: u64, enable: EnableIam, wca: SetWca }

impl Drop for Rights {
    fn drop(&mut self) { unsafe { (self.enable)(self.key, 0); } }
}

fn window_pid(hwnd: Hwnd) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid); }
    pid
}

fn frame_bounds(hwnd: Hwnd) -> Option<Rect> {
    let mut rect = Rect::default();
    if unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut rect as *mut _ as *mut c_void, 16) } < 0 {
        None
    } else { Some(rect) }
}

fn min_track(hwnd: Hwnd) -> Point {
    let mut info = MinMaxInfo::default();
    let mut result = 0usize;
    let sent = unsafe { SendMessageTimeoutW(hwnd, WM_GETMINMAXINFO, 0, (&mut info as *mut MinMaxInfo) as isize,
        SMTO_ABORTIFHUNG, 50, &mut result) };
    if sent == 0 { Point { x: 100, y: 80 } }
    else { Point { x: info.min_track.x.max(100), y: info.min_track.y.max(80) } }
}

fn place_visible_frame(hwnd: Hwnd, target: Rect) -> Result<(), String> {
    let mut raw = Rect::default();
    if unsafe { GetWindowRect(hwnd, &mut raw) } == 0 { return Err("GetWindowRect failed".into()); }
    let frame = frame_bounds(hwnd).unwrap_or(raw);
    let x = target.left + raw.left - frame.left;
    let y = target.top + raw.top - frame.top;
    let width = target.right - target.left + (raw.right - raw.left) - (frame.right - frame.left);
    let height = target.bottom - target.top + (raw.bottom - raw.top) - (frame.bottom - frame.top);
    if width < 1 || height < 1 || unsafe { SetWindowPos(hwnd, 0, x, y, width, height, 0x4014) } == 0 {
        Err("SetWindowPos failed".into())
    } else { Ok(()) }
}

fn cloak_own(hwnd: Hwnd, hidden: bool) -> Result<(), String> {
    if window_pid(hwnd) != unsafe { GetCurrentProcessId() } { return Err("foreign HWND".into()); }
    let value: Bool = i32::from(hidden);
    let hr = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &value as *const _ as *const c_void, 4) };
    if hr < 0 { Err(format!("DwmSetWindowAttribute: 0x{:08x}", hr as u32)) } else { Ok(()) }
}

fn cloak_foreign(set: SetWca, hwnd: Hwnd, hidden: bool) -> Result<(), String> {
    let value: Bool = i32::from(hidden);
    let data = WcaData { attribute: WCA_CLOAK, data: &value as *const _ as *const c_void, size: 4 };
    if unsafe { set(hwnd, &data) } == 0 { Err("SetWindowCompositionAttribute failed".into()) } else { Ok(()) }
}

fn build_check() -> Result<(), String> {
    let mut version: OsVersion = unsafe { zeroed() };
    version.size = std::mem::size_of::<OsVersion>() as u32;
    let status = unsafe { RtlGetVersion(&mut version) };
    if status < 0 || version.major != 10 || !crate::known_build(version.build) {
        Err(format!("private window contracts require build 26200 or 26300; found {}", version.build))
    } else { Ok(()) }
}

fn resolve<T: Copy>(name: *const u8) -> Result<T, String> {
    let module = unsafe { GetModuleHandleW(wide("user32.dll").as_ptr()) };
    if module == 0 { return Err("user32 unavailable".into()); }
    let pointer = unsafe { GetProcAddress(module, name) };
    if pointer.is_null() || std::mem::size_of::<T>() != std::mem::size_of::<*const c_void>() {
        return Err("required user32 export unavailable".into());
    }
    Ok(unsafe { std::mem::transmute_copy(&pointer) })
}

fn acquire_rights() -> Result<Rights, String> {
    build_check()?;
    let acquire: AcquireIam = resolve(2509usize as *const u8)?;
    let enable: EnableIam = resolve(2510usize as *const u8)?;
    let wca: SetWca = resolve(b"SetWindowCompositionAttribute\0".as_ptr())?;
    let mut key = crate::serve::key();
    if key == 0 && unsafe { acquire(&mut key) } == 0 || key == 0 { return Err("IAM key unavailable".into()); }
    if unsafe { enable(key, 1) } == 0 { return Err("IAM access refused".into()); }
    Ok(Rights { key, enable, wca })
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

fn describe(hwnd: Hwnd) -> Option<Window> {
    if hwnd == 0 || hwnd == RECEIVER.load(Ordering::Relaxed) || unsafe { IsWindow(hwnd) } == 0
        || unsafe { GetWindow(hwnd, GW_OWNER) } != 0 {
        return None;
    }
    if (unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32) & WS_EX_TOOLWINDOW != 0 { return None; }
    if (unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32) & WS_CHILD != 0 { return None; }
    let mut pid = 0;
    if unsafe { GetWindowThreadProcessId(hwnd, &mut pid) } == 0 || pid == 0 { return None; }
    let mut rect = Rect::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 { return None; }
    let mut cloak = 0;
    if unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloak as *mut _ as *mut c_void, 4) } < 0 { cloak = 0; }
    Some(Window { pid, monitor: unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }, rect,
        visible: unsafe { IsWindowVisible(hwnd) } != 0, cloak })
}

unsafe extern "system" fn enumerate(hwnd: Hwnd, _param: isize) -> Bool {
    if let Some(window) = describe(hwnd) {
        INVENTORY.with(|cell| { cell.borrow_mut().windows.insert(hwnd, window); });
    }
    1
}

fn snapshot() -> Result<(), String> {
    INVENTORY.with(|cell| cell.borrow_mut().windows.clear());
    if unsafe { EnumWindows(enumerate, 0) } == 0 { return Err("EnumWindows failed".into()); }
    Ok(())
}

unsafe extern "system" fn event_proc(_hook: isize, event: u32, hwnd: Hwnd, object: i32, child: i32, _thread: u32, _time: u32) {
    // moving a window tells nothing new here, except to the windows beside it
    if event == EVENT_OBJECT_LOCATIONCHANGE && crate::serve::together() { return; }
    if object == OBJID_WINDOW && child == 0 {
        let receiver = RECEIVER.load(Ordering::Relaxed);
        if receiver != 0 && PostMessageW(receiver, WM_APP_EVENT, event as usize, hwnd) == 0 { MISSED.fetch_add(1, Ordering::Relaxed); }
    }
}

fn update(event: u32, hwnd: Hwnd) {
    if event == EVENT_SYSTEM_FOREGROUND { switcher::note_foreground(hwnd); }
    INVENTORY.with(|cell| {
        let mut model = cell.borrow_mut();
        model.events += 1;
        if event == EVENT_SYSTEM_FOREGROUND { model.foreground = hwnd; }
        if event == EVENT_OBJECT_DESTROY { model.windows.remove(&hwnd); }
        else if let Some(window) = describe(hwnd) { model.windows.insert(hwnd, window); }
        else { model.windows.remove(&hwnd); }
    });
    MANAGER.with(|cell| {
        let Ok(mut slot) = cell.try_borrow_mut() else { return; };
        if let Some(manager) = slot.as_mut() {
            if event == EVENT_SYSTEM_MOVESIZESTART { manager.resize_start(hwnd); }
            if event == EVENT_SYSTEM_MOVESIZEEND { manager.resize_tick(hwnd); manager.resize = None; }
            if event == EVENT_OBJECT_LOCATIONCHANGE { manager.resize_tick(hwnd); }
            if event == EVENT_OBJECT_DESTROY { manager.windows.remove(&hwnd); manager.watched.retain(|known| known.0 != hwnd); }
            else if let Some(window) = describe(hwnd) {
                if window.visible && window.cloak == 0 {
                    let active = manager.active;
                    manager.assign_new(hwnd, active);
                }
            } else {
                let owner = unsafe { GetWindow(hwnd, GW_OWNER) };
                if let Some(parent) = manager.windows.get(&owner) {
                    let desktop = parent.desktop;
                    manager.assign_new(hwnd, desktop);
                }
            }
            manager.reconcile();
            publish(manager);
        }
    });
}

unsafe fn arrange_query(lparam: isize) -> isize {
    if lparam == 0 { return 0; }
    let info = &mut *(lparam as *mut ArrangementInfo);
    if info.command != 0 || IsWindow(info.window) == 0 { return 0; }
    let monitor = MonitorFromPoint(info.point, MONITOR_DEFAULTTONEAREST);
    let mut mi = MonitorInfo {
        size: std::mem::size_of::<MonitorInfo>() as u32, monitor: Rect::default(), work: Rect::default(), flags: 0,
    };
    if monitor == 0 || GetMonitorInfoW(monitor, &mut mi) == 0 { return 0; }
    let work = mi.work;
    if work.right <= work.left || work.bottom <= work.top { return 0; }
    let point = info.point;
    let margin = 24;
    let left = point.x >= work.left && point.x < work.left + margin;
    let right = point.x < work.right && point.x >= work.right - margin;
    let top = point.y >= work.top && point.y < work.top + 40;
    let bottom = point.y < work.bottom && point.y >= work.bottom - margin;
    let target = if (left || right) && (top || bottom) {
        let mid_x = work.left + (work.right - work.left) / 2;
        let mid_y = work.top + (work.bottom - work.top) / 2;
        Rect { left: if left { work.left } else { mid_x }, right: if left { mid_x } else { work.right },
            top: if top { work.top } else { mid_y }, bottom: if top { mid_y } else { work.bottom } }
    } else if left {
        Rect { right: work.left + (work.right - work.left) / 2, ..work }
    } else if right {
        Rect { left: work.left + (work.right - work.left) / 2, ..work }
    } else if top { work } else { return 0; };
    info.action = 1;
    info.display = target;
    info.hit = 1;
    info.target = target;
    info.duration = 0;
    info.insert_after = info.window;
    info.style = 0;
    1
}

fn shell_event_name(code: usize) -> &'static str {
    match code {
        1 => "window created", 2 => "window destroyed", 3 => "activation pending", 4 => "window activated",
        5 => "minimize rectangle", 6 => "redraw", 7 => "taskman", 8 => "language", 9 => "system menu",
        10 => "end task", 11 => "accessibility", 12 => "app command", 13 => "window replaced",
        14 => "window replacing", 16 => "monitor changed", 0x36 => "fullscreen change",
        0x8006 => "flashing redraw", _ => "unmapped shell hook",
    }
}

/// Rusty Explorer shows the snap layouts itself (`snap.rs`): tell it that the pointer came to a maximize button, or left it.
unsafe fn tell_explorer(target: Hwnd, over: bool) -> bool {
    let snap = FindWindowExW(-3, 0, wide("BS_SnapCtl").as_ptr(), std::ptr::null());
    snap != 0 && PostMessageW(snap, RegisterWindowMessageW(wide("RustifyMyWindows.SnapHover").as_ptr()), over as usize, target) != 0
}

unsafe extern "system" fn wnd_proc(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize {
    if message == WM_APP_SNAP_PICK {
        let mut placed = false;
        MANAGER.with(|cell| {
            if let Some(manager) = cell.borrow_mut().as_mut() {
                match manager.snap_zone(lparam, wparam / 4, wparam % 4) {
                    Ok(()) => placed = true,
                    Err(error) => eprintln!("snap layout: {error}"),
                }
                publish(manager);
            }
        });
        if placed { PostMessageW(hwnd, WM_APP_SNAP_ASSIST, wparam, lparam); }
        return 0;
    }
    if message == WM_APP_SNAP_ASSIST {
        let layout = wparam / 4;
        let selected_zone = wparam % 4;
        let mut used = vec![lparam];
        let (names, active, deadline) = MANAGER.with(|cell| cell.borrow().as_ref()
            .map_or((Vec::new(), 0, std::time::Instant::now()),
                |manager| (manager.names.clone(), manager.active, manager.deadline)));
        for zone in 0..4 {
            if zone == selected_zone || switcher::layout_zone(layout, zone, (0, 0, 12, 12)).is_none() { continue; }
            let chosen = match switcher::show(false, true, names.clone(), active, deadline, &used, &[],
                std::time::Instant::now()) {
                Ok((_, Some(window))) => window,
                _ => break,
            };
            let placed = MANAGER.with(|cell| cell.borrow_mut().as_mut().is_some_and(|manager| {
                let result = manager.snap_zone(chosen, layout, zone).is_ok();
                publish(manager);
                result
            }));
            if !placed { break; }
            used.push(chosen);
        }
        return 0;
    }
    if message == WM_APP_DESKTOP_MOVE {
        let pending = SHARED.lock().ok().and_then(|mut guard| guard.as_mut()?.pending.remove(&lparam));
        if let Some((pid, desktop)) = pending {
            MANAGER.with(|cell| {
                if let Some(manager) = cell.borrow_mut().as_mut() {
                    if window_pid(lparam) == pid && desktop < manager.desktops.len() {
                        manager.add(lparam, desktop);
                        if let Some(window) = manager.windows.get_mut(&lparam) { window.desktop = desktop; }
                        manager.reconcile();
                    }
                    publish(manager);
                }
            });
        }
        return 0;
    }
    if message == WM_APP_SWITCH {
        if switcher::forward_hotkey(wparam) { return 0; }
        let (names, active, deadline) = MANAGER.with(|cell| cell.borrow().as_ref()
            .map_or((vec!["Desktop 1".into()], 0, std::time::Instant::now()),
                |manager| (manager.names.clone(), manager.active, manager.deadline)));
        let others = if wparam != 13 && switcher::show_all_desktops() {
            MANAGER.with(|cell| cell.borrow().as_ref().map_or_else(Vec::new, |manager| manager.windows.iter()
                .filter(|(_, window)| window.desktop != manager.active && window.hidden_by_us)
                .map(|(&hwnd, _)| hwnd).collect()))
        } else { Vec::new() };
        let started = SWITCH_STARTED.with(|cell| cell.borrow_mut().take()).unwrap_or_else(std::time::Instant::now);
        match switcher::show(wparam == 13, wparam == 15, names, active, deadline, &[], &others, started) {
            Ok((Some(choice), _)) => MANAGER.with(|cell| {
                if let Some(manager) = cell.borrow_mut().as_mut() {
                    match choice {
                        switcher::DesktopChoice::Switch(index) if index < manager.desktops.len() => manager.active = index,
                        switcher::DesktopChoice::New => {
                            if let Ok(id) = new_guid() {
                                manager.desktops.push(id);
                                manager.names.push(tf!("Desktop {0}", manager.desktops.len()));
                                manager.active = manager.desktops.len() - 1;
                            }
                        }
                        switcher::DesktopChoice::Close(index) if index < manager.desktops.len() => {
                            manager.active = index;
                            manager.remove_desktop();
                        }
                        switcher::DesktopChoice::Rename(index, title) if index < manager.names.len() => {
                            manager.names[index] = title;
                        }
                        switcher::DesktopChoice::Move(hwnd, index) if index < manager.desktops.len() => {
                            if let Some(window) = manager.windows.get_mut(&hwnd) { window.desktop = index; }
                        }
                        _ => {}
                    }
                    manager.reconcile();
                    publish(manager);
                    return manager.next_focus();
                }
                None
            }).map_or((), |focus| give_focus(Some(focus))),
            Ok((None, Some(target))) => MANAGER.with(|cell| {
                if let Some(manager) = cell.borrow_mut().as_mut() {
                    if let Some(window) = manager.windows.get(&target) {
                        let desktop = window.desktop;
                        if desktop != manager.active { manager.active = desktop; manager.reconcile(); publish(manager); }
                    }
                    switcher::restore(target);
                    unsafe { SetForegroundWindow(target); }
                }
            }),
            Ok((None, _)) => {},
            Err(error) => eprintln!("switcher: {error}"),
        }
        return 0;
    }
    if message == WM_ARRANGEMENT_QUERY { return arrange_query(lparam); }
    if message == WM_ARRANGEMENT_NOTICE {
        if lparam != 0 {
            let base = lparam as *const u8;
            let command = std::ptr::read_unaligned(base.add(8) as *const u32);
            if command == 4 {
                let chord = std::ptr::read_unaligned(base.add(24) as *const u64);
                let modifiers = chord as u16;
                let key = ((chord >> 16) & 0xffff) as u32;
                // Sent, also while we are inside of SetWindowPos for the key before: only queue it, as the hotkeys 5 to 8.
                let index = [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].iter().position(|&arrow| arrow == key);
                if let Some(index) = index.filter(|_| modifiers & 0x000f == MOD_WIN as u16) {
                    PostMessageW(hwnd, WM_HOTKEY, index + 5, 0);
                }
            } else if command == 10 {
                let target = std::ptr::read_unaligned(base as *const Hwnd);
                let packed = std::ptr::read_unaligned(base.add(16) as *const u64);
                let part = ((packed >> 16) & 0xffff) as u32;
                if !tell_explorer(target, part == 9) { switcher::snap_hit_test(RECEIVER.load(Ordering::Relaxed), target, part == 9); }
            }
        }
        return 0;
    }
    if message == WM_APP_EVENT { update(wparam as u32, lparam); return 0; }
    if message == WM_DISPLAYCHANGE { let _ = snapshot(); return 0; }
    if message == WM_SHELLHOOK_MINRECT {
        if lparam == 0 { return 0; }
        let monitor = MonitorFromWindow(wparam as Hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MonitorInfo {
            size: std::mem::size_of::<MonitorInfo>() as u32, monitor: Rect::default(), work: Rect::default(), flags: 0,
        };
        if monitor == 0 || GetMonitorInfoW(monitor, &mut mi) == 0 { return 0; }
        let x = (mi.work.left + mi.work.right) / 2;
        let rect = &mut *(lparam as *mut Rect);
        *rect = Rect { left: x - 8, top: mi.work.bottom - 16, right: x + 8, bottom: mi.work.bottom };
        return 1;
    }
    if message == WM_HOTKEY {
        let focus = MANAGER.with(|cell| {
            let mut slot = cell.borrow_mut();
            if let Some(manager) = slot.as_mut() {
                let result = match wparam as i32 {
                    1 => match new_guid() {
                        Ok(id) => {
                            manager.desktops.push(id);
                            manager.names.push(tf!("Desktop {0}", manager.desktops.len()));
                            manager.active = manager.desktops.len() - 1;
                            Ok(())
                        },
                        Err(error) => Err(error),
                    },
                    2 => { if manager.active > 0 { manager.active -= 1; } Ok(()) },
                    3 => { if manager.active + 1 < manager.desktops.len() { manager.active += 1; } Ok(()) },
                    4 => { manager.remove_desktop(); Ok(()) },
                    5..=8 => {
                        let key = [VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN][wparam as usize - 5];
                        manager.snap(GetForegroundWindow(), key)
                    },
                    9 | 10 => {
                        let hwnd = GetForegroundWindow();
                        let target = if wparam == 9 { manager.active.checked_sub(1) } else {
                            (manager.active + 1 < manager.desktops.len()).then_some(manager.active + 1)
                        };
                        if let Some(target) = target {
                            let active = manager.active;
                            manager.add(hwnd, active);
                            if let Some(window) = manager.windows.get_mut(&hwnd) { window.desktop = target; }
                        }
                        Ok(())
                    },
                    11 | 13 | 14 | 15 => {
                        SWITCH_STARTED.with(|cell| *cell.borrow_mut() = Some(std::time::Instant::now()));
                        PostMessageW(hwnd, WM_APP_SWITCH, wparam, 0);
                        Ok(())
                    },
                    12 => { manager.switch_next(); Ok(()) },
                    _ => Ok(()),
                };
                if let Err(error) = result { eprintln!("window manager: {error}"); }
                manager.reconcile();
                publish(manager);
                if matches!(wparam, 1..=4 | 9 | 10) { return manager.next_focus(); }
            }
            None
        });
        give_focus(focus);
        return 0;
    }
    let shell_message = INVENTORY.with(|cell| cell.borrow().shell_message);
    if message == shell_message && shell_message != 0 {
        println!("shell event: {} (0x{wparam:x})", shell_event_name(wparam));
        match wparam {
            HSHELL_WINDOWCREATED | HSHELL_REDRAW => update(0, lparam),
            HSHELL_WINDOWDESTROYED => update(EVENT_OBJECT_DESTROY, lparam),
            HSHELL_WINDOWACTIVATED => update(EVENT_SYSTEM_FOREGROUND, lparam),
            _ => return DefWindowProcW(hwnd, message, wparam, lparam),
        }
        return 0;
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn report() {
    INVENTORY.with(|cell| {
        let model = cell.borrow();
        let mut shown = 0;
        let mut hidden = 0;
        let mut cloaked = 0;
        let mut monitors = std::collections::BTreeSet::new();
        let mut pids = std::collections::BTreeSet::new();
        for window in model.windows.values() {
            if window.visible { shown += 1; } else { hidden += 1; }
            if window.cloak != 0 { cloaked += 1; }
            monitors.insert(window.monitor);
            pids.insert(window.pid);
            let _ = window.rect;
        }
        println!("windows={} shown={} hidden={} cloaked={} monitors={} processes={} events={} missed={} foreground=0x{:x} shell=0x{:x}",
            model.windows.len(), shown, hidden, cloaked, monitors.len(), pids.len(), model.events,
            MISSED.load(Ordering::Relaxed), model.foreground, unsafe { GetShellWindow() });
    });
}

struct Registration {
    hwnd: Hwnd, arrangement: Hwnd, register_arrangement: Option<RegisterArrangement>, hook: isize,
    enable_behavior: Option<EnableBehavior>, foreground_hook: isize, resize_hook: isize, class: Vec<u16>, instance: isize,
    shell_hook: bool, timer: bool,
}

impl Drop for Registration {
    fn drop(&mut self) {
        RECEIVER.store(0, Ordering::Relaxed);
        unsafe {
            if let Some(enable) = self.enable_behavior { enable(0, 0x80); }
            if let Some(register) = self.register_arrangement { register(self.arrangement, 0); }
            if self.arrangement != 0 { DestroyWindow(self.arrangement); }
            if self.timer { KillTimer(self.hwnd, 1); }
            switcher::shutdown();
            if self.hook != 0 { UnhookWinEvent(self.hook); }
            if self.foreground_hook != 0 { UnhookWinEvent(self.foreground_hook); }
            if self.resize_hook != 0 { UnhookWinEvent(self.resize_hook); }
            if self.shell_hook { DeregisterShellHookWindow(self.hwnd); }
            MANAGER.with(|cell| {
                let manager = { cell.borrow_mut().take() };
                drop(manager);
            });
            if let Ok(mut shared) = SHARED.lock() { *shared = None; }
            if self.hwnd != 0 { DestroyWindow(self.hwnd); }
            UnregisterClassW(self.class.as_ptr(), self.instance);
        }
    }
}

fn start_watcher(mapping: isize) -> Result<(), String> {
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, GetCurrentProcessId()) };
    if parent == 0 { return Err("recovery process handle unavailable".into()); }
    let result = spawn_watcher(parent, mapping);
    unsafe { SetHandleInformation(parent, HANDLE_FLAG_INHERIT, 0); CloseHandle(parent); }
    result
}

fn spawn_watcher(parent: isize, mapping: isize) -> Result<(), String> {
    if unsafe { SetHandleInformation(parent, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err("recovery handle cannot be inherited".into());
    }
    if unsafe { SetHandleInformation(mapping, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err("recovery mapping cannot be inherited".into());
    }
    let mut path = vec![0u16; 32768];
    let count = unsafe { GetModuleFileNameW(0, path.as_mut_ptr(), path.len() as u32) } as usize;
    if count == 0 || count >= path.len() { return Err("executable path unavailable".into()); }
    path.truncate(count);
    let exe = String::from_utf16(&path).map_err(|_| "invalid executable path")?;
    path.push(0);
    let mut command = wide(&format!("\"{exe}\" winman watch {} {}", parent as usize, mapping as usize));
    let mut startup: StartupInfo = unsafe { zeroed() };
    startup.size = std::mem::size_of::<StartupInfo>() as u32;
    let mut info: ProcessInfo = unsafe { zeroed() };
    if unsafe { CreateProcessW(path.as_ptr(), command.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, 0,
        std::ptr::null(), std::ptr::null(), &startup, &mut info) } == 0 {
        return Err("could not start recovery process".into());
    }
    unsafe { CloseHandle(info.thread); CloseHandle(info.process); }
    Ok(())
}

fn recover(args: &[String]) -> Result<(), String> {
    build_check()?;
    if args.len() != 2 { return Err("invalid recovery arguments".into()); }
    let parent = args[0].parse::<usize>().map_err(|_| "invalid recovery handle")? as isize;
    let mapping = args[1].parse::<usize>().map_err(|_| "invalid recovery mapping")? as isize;
    let view = unsafe { MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, std::mem::size_of::<RecoveryData>()) } as *const RecoveryData;
    if view.is_null() { unsafe { CloseHandle(parent); CloseHandle(mapping); } return Err("recovery map view failed".into()); }
    let wait = unsafe { WaitForSingleObject(parent, INFINITE) };
    unsafe { CloseHandle(parent); }
    if wait != 0 { unsafe { UnmapViewOfFile(view.cast()); CloseHandle(mapping); } return Err("recovery wait failed".into()); }
    let data = unsafe { &*view };
    let count = (data.count.load(Ordering::Acquire) as usize).min(RECOVERY_CAPACITY);
    let pairs: Vec<(Hwnd, u32, u64)> = data.entries[..count].iter().map(|entry| (entry.hwnd, entry.pid, entry.start)).collect();
    unsafe { UnmapViewOfFile(view.cast()); CloseHandle(mapping); }
    let hidden: Vec<Hwnd> = pairs.into_iter().filter_map(|(hwnd, pid, start)| {
        if window_pid(hwnd) != pid || process_start(pid) != Some(start) { return None; }
        let mut reason = 0u32;
        let hr = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut reason as *mut _ as *mut c_void, 4) };
        if hr >= 0 && reason & 2 != 0 { Some(hwnd) } else { None }
    }).collect();
    if hidden.is_empty() { return Ok(()); }
    let class = wide("RustyShellWindowRecovery");
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WndClass { style: 0, proc: Some(wnd_proc), class_extra: 0, window_extra: 0, instance,
        icon: 0, cursor: 0, background: 0, menu_name: std::ptr::null(), class_name: class.as_ptr() };
    if unsafe { RegisterClassW(&wc) } == 0 { return Err("recovery class registration failed".into()); }
    let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, 0, 0, instance, std::ptr::null()) };
    if hwnd == 0 { unsafe { UnregisterClassW(class.as_ptr(), instance); } return Err("recovery window creation failed".into()); }
    let result = (|| {
        let mut claimed = false;
        for _ in 0..100 {
            if unsafe { GetShellWindow() } == 0 && unsafe { SetShellWindow(hwnd) } != 0
                && unsafe { GetShellWindow() } == hwnd {
                claimed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if !claimed { return Err("another shell held registration during recovery".into()); }
        let rights = acquire_rights()?;
        for foreign in hidden { cloak_foreign(rights.wca, foreign, false)?; }
        Ok(())
    })();
    unsafe { DestroyWindow(hwnd); UnregisterClassW(class.as_ptr(), instance); }
    result
}

/// The windows part of `serve`: Alt+Tab, Win+Tab, the virtual desktops, and the layouts of the maximize button.
pub fn host() -> Result<(), String> { serve(0, true, false) }
/// It looks again whether it has to end.
pub fn wake() { let hwnd = RECEIVER.load(Ordering::Relaxed); if hwnd != 0 { unsafe { PostMessageW(hwnd, 0, 0, 0) }; } }

fn serve(seconds: u32, all: bool, trial_windows: bool) -> Result<(), String> {
    let together = crate::serve::together();
    if !together && !(1..=300).contains(&seconds) { return Err("--seconds must be 1..300".into()); }
    build_check()?; // IAM ordinals are private to the checked build.
    if !together && unsafe { GetShellWindow() } != 0 { return Err("serve requires an empty shell desktop in a VM".into()); }
    let class = wide("RustyShellWindowInventory");
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let wc = WndClass { style: 0, proc: Some(wnd_proc), class_extra: 0, window_extra: 0, instance,
        icon: 0, cursor: 0, background: 0, menu_name: std::ptr::null(), class_name: class.as_ptr() };
    let mut manager = Manager::new(all, 0)?;
    if unsafe { RegisterClassW(&wc) } == 0 { return Err("RegisterClassW failed".into()); }
    let mut registration = Registration { hwnd: 0, arrangement: 0, register_arrangement: None, hook: 0,
        enable_behavior: None, foreground_hook: 0, resize_hook: 0, class, instance,
        shell_hook: false, timer: false };
    registration.hwnd = unsafe { CreateWindowExW(0, registration.class.as_ptr(), std::ptr::null(), 0,
        0, 0, 0, 0, 0, 0, instance, std::ptr::null()) };
    if registration.hwnd == 0 { return Err("CreateWindowExW failed".into()); }
    if !together && (unsafe { SetShellWindow(registration.hwnd) } == 0 || unsafe { GetShellWindow() } != registration.hwnd) {
        return Err("SetShellWindow refused".into());
    }
    manager.receiver = registration.hwnd;
    manager.rights = Some(acquire_rights()?);
    if all { manager.recovery = Some(RecoveryMapping::start()?); }
    registration.arrangement = unsafe { CreateWindowExW(0, registration.class.as_ptr(), std::ptr::null(), 0,
        0, 0, 0, 0, HWND_MESSAGE, 0, instance, std::ptr::null()) };
    if registration.arrangement == 0 { return Err("arrangement message window unavailable".into()); }
    let register: RegisterArrangement = resolve(2564usize as *const u8)?;
    if unsafe { register(registration.arrangement, 1) } == 0 { return Err("arrangement callout registration failed".into()); }
    registration.register_arrangement = Some(register);
    let enable: EnableBehavior = resolve(2567usize as *const u8)?;
    if unsafe { enable(0x80, 0x80) } == 0 { return Err("maximize hit-test notifications unavailable".into()); }
    registration.enable_behavior = Some(enable);
    if trial_windows {
        for (index, title) in ["Rusty desktop 1", "Rusty desktop 2"].iter().enumerate() {
            let hwnd = unsafe { CreateWindowExW(0, registration.class.as_ptr(), wide(title).as_ptr(), WS_OVERLAPPEDWINDOW,
                120 + (index as i32) * 70, 120 + (index as i32) * 70, 480, 300, 0, 0, instance, std::ptr::null()) };
            if hwnd == 0 { return Err("trial window creation failed".into()); }
            manager.own.push(hwnd);
            manager.add(hwnd, index.min(manager.desktops.len() - 1));
            unsafe { ShowWindow(hwnd, SW_SHOW); }
        }
    }
    let shell_message = unsafe { RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()) };
    if shell_message == 0 { return Err("RegisterWindowMessageW failed".into()); }
    INVENTORY.with(|cell| cell.borrow_mut().shell_message = shell_message);
    registration.shell_hook = unsafe { RegisterShellHookWindow(registration.hwnd) } != 0;
    if !registration.shell_hook { return Err("RegisterShellHookWindow failed".into()); }
    RECEIVER.store(registration.hwnd, Ordering::Relaxed);
    registration.hook = unsafe { SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_LOCATIONCHANGE, 0, event_proc, 0, 0,
        WINEVENT_OUTOFCONTEXT) };
    if registration.hook == 0 { return Err("SetWinEventHook failed".into()); }
    registration.foreground_hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0, event_proc, 0, 0,
        WINEVENT_OUTOFCONTEXT) };
    if registration.foreground_hook == 0 { return Err("foreground SetWinEventHook failed".into()); }
    registration.resize_hook = unsafe { SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, 0,
        event_proc, 0, 0, WINEVENT_OUTOFCONTEXT) };
    if registration.resize_hook == 0 { return Err("resize SetWinEventHook failed".into()); }
    if unsafe { SetTimer(registration.hwnd, 1, if together { 5000 } else { 1000 }, None) } == 0 { return Err("SetTimer failed".into()); }
    registration.timer = true;
    snapshot()?;
    if all {
        let foreign: Vec<(Hwnd, u32)> = INVENTORY.with(|cell| cell.borrow().windows.iter()
            .filter(|(_, w)| w.pid != unsafe { GetCurrentProcessId() } && w.visible && w.cloak == 0)
            .map(|(&h, w)| (h, w.pid)).collect());
        for &(hwnd, _) in &foreign { manager.add(hwnd, 0); }
    }
    manager.restore_windows();
    let chords = [(1, MOD_WIN | 2, b'D' as u32), (2, MOD_WIN | 2, VK_LEFT), (3, MOD_WIN | 2, VK_RIGHT),
        (4, MOD_WIN | 2, 0x73), (9, MOD_WIN | 2 | 4, VK_LEFT), (10, MOD_WIN | 2 | 4, VK_RIGHT),
        (11, MOD_ALT, VK_TAB), (12, MOD_ALT, VK_ESCAPE), (13, MOD_WIN, VK_TAB),
        (14, MOD_ALT | 4, VK_TAB), (15, MOD_ALT | 2, VK_TAB)];
    for &(id, mods, key) in &chords {
        if unsafe { RegisterHotKey(registration.hwnd, id, mods, key) } != 0 { manager.hotkeys.push(id); }
    }
    if trial_windows {
        let first = manager.own[0];
        let second = manager.own[1];
        manager.snap(first, VK_LEFT)?;
        manager.snap(second, VK_RIGHT)?;
    }
    println!("managed windows: {}; registered hotkey IDs: {:?} of {}", manager.windows.len(), manager.hotkeys, chords.len());
    manager.reconcile();
    manager.deadline = if together { crate::serve::no_end() } else { std::time::Instant::now() + std::time::Duration::from_secs(seconds as u64) };
    publish(&manager);
    MANAGER.with(|cell| *cell.borrow_mut() = Some(manager));
    let deadline = MANAGER.with(|cell| cell.borrow().as_ref().unwrap().deadline);
    while std::time::Instant::now() < deadline && !crate::serve::stopping() {
        let mut msg: Msg = unsafe { zeroed() };
        let status = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if status < 0 { return Err("GetMessageW failed".into()); }
        if status == 0 { break; }
        if msg.hwnd == registration.hwnd && msg.message == WM_TIMER && msg.wparam == 1 {
            MANAGER.with(|cell| { if let Some(manager) = cell.borrow().as_ref() { let _ = manager.save(); } });
        }
        unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
    }
    report();
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => { snapshot()?; report(); Ok(()) }
        [command, flag, seconds] if command == "serve" && flag == "--seconds" => {
            serve(seconds.parse().map_err(|_| "invalid seconds")?, false, false)
        }
        [command, flag, seconds, all] if command == "serve" && flag == "--seconds" && all == "--all" => {
            serve(seconds.parse().map_err(|_| "invalid seconds")?, true, false)
        }
        [command, flag, seconds, trials] if command == "serve" && flag == "--seconds" && trials == "--trial-windows" => {
            serve(seconds.parse().map_err(|_| "invalid seconds")?, false, true)
        }
        [command, flag, seconds, all, trials]
            if command == "serve" && flag == "--seconds" && all == "--all" && trials == "--trial-windows" => {
            serve(seconds.parse().map_err(|_| "invalid seconds")?, true, true)
        }
        [command, rest @ ..] if command == "watch" => recover(rest),
        _ => Err("usage: rusty-shell winman [serve --seconds <1..300> [--all] [--trial-windows]]".into()),
    }
}
