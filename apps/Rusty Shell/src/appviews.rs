//! Observe new CoreWindows and hand them to temporary out-of-process frames.
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

type Hwnd = isize;
type Hr = i32;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

const CLSID_FRAME_HOST: Guid = Guid { a: 0xb9b05098, b: 0x3e30, c: 0x483f, d: [0x87, 0xf7, 0x02, 0x7c, 0xa7, 0x8d, 0xa2, 0x87] };
const IID_FRAME_MANAGER: Guid = Guid { a: 0xa914f499, b: 0x4633, c: 0x4b26, d: [0xa9, 0x3e, 0x70, 0x7e, 0xb5, 0xbd, 0xc0, 0xb6] };
const IID_IUNKNOWN: Guid = Guid { a: 0, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_FRAME_EVENTS: Guid = Guid { a: 0xea5d0de4, b: 0x770d, c: 0x4da0, d: [0xa9, 0xf8, 0xd7, 0xf9, 0xa1, 0x40, 0xff, 0x79] };
const IID_POSITION: Guid = Guid { a: 0xf9b8d4b3, b: 0x64da, c: 0x447c, d: [0xb1, 0xba, 0x68, 0x86, 0x15, 0x10, 0xee, 0xd6] };
const IID_MODEL_STATICS: Guid = Guid { a: 0xb880ce78, b: 0x2e50, c: 0x5a73, d: [0xbf, 0xaa, 0xa3, 0xf9, 0xa8, 0xb2, 0xf0, 0x42] };
const IID_ASYNC_INFO: Guid = Guid { a: 0x00000036, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const CMD_CLOSE: Guid = Guid { a: 0x55ba4179, b: 0xc796, c: 0x4426, d: [0x81, 0xf0, 0x47, 0x39, 0xe9, 0x26, 0x5b, 0x57] };
const CMD_MINIMIZE: Guid = Guid { a: 0x21eb0539, b: 0x5e4d, c: 0x43a4, d: [0x9a, 0x49, 0x37, 0xdb, 0xb0, 0x0b, 0x80, 0x68] };
const CMD_MAXIMIZE: Guid = Guid { a: 0xc974c177, b: 0x2086, c: 0x408f, d: [0xad, 0x7f, 0x7d, 0x7b, 0xb8, 0x59, 0xf4, 0xba] };
const CMD_RESTORE: Guid = Guid { a: 0xba7b41f8, b: 0x17e7, c: 0x4f32, d: [0xb9, 0xb0, 0x9c, 0x60, 0x8f, 0xcd, 0xc1, 0x43] };
const CLSCTX_FRAME_HOST: u32 = 0x404;
const COINIT_MULTITHREADED: u32 = 0;
const DWMWA_CLOAKED: u32 = 14;
const DWMWA_CLOAK: u32 = 13;
const DWMWA_FREEZE_REPRESENTATION: u32 = 15;
const GW_OWNER: u32 = 4;
const GA_ROOT: u32 = 2;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const WS_EX_TOPMOST: u32 = 0x8;
const HWND_TOPMOST: Hwnd = -1;
const HWND_NOTOPMOST: Hwnd = -2;
const SWP_NOMOVE_NOSIZE_NOACTIVATE: u32 = 0x0002 | 0x0001 | 0x0010;
const EVENT_OBJECT_CREATE: u32 = 0x8000;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;
const EVENT_OBJECT_SHOW: u32 = 0x8002;
const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000a;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000b;
const OBJID_WINDOW: i32 = 0;
const PM_REMOVE: u32 = 1;
const SW_SHOWNORMAL: i32 = 1;
const SW_SHOWMINIMIZED: i32 = 2;
const SW_SHOWMAXIMIZED: i32 = 3;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
const IDYES: i32 = 6;
const MB_YESNO_ICONWARNING_DEFAULT_NO: u32 = 0x4 | 0x30 | 0x100;

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }

#[repr(C)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct Size { width: i32, height: i32 }

#[repr(C)]
struct Msg { hwnd: Hwnd, message: u32, wparam: usize, lparam: isize, time: u32, pt: Point, private: u32 }

#[repr(C)]
struct OsVersion {
    size: u32, major: u32, minor: u32, build: u32, platform: u32,
    service_pack: [u16; 128], service_pack_major: u16, service_pack_minor: u16,
    suite_mask: u16, product_type: u8, reserved: u8,
}

#[repr(C)]
struct Unknown { vt: *const UnknownVt }
#[repr(C)]
struct UnknownVt {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct ModelStatics { vt: *const ModelStaticsVt }
#[repr(C)]
struct LifecycleManagerVt {
    before_terminate: [usize; 6],
    terminate_host: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hr, // slot 6
    before_context: [usize; 6], // 7..12
    get_context: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hr, // slot 13
}
#[repr(C)]
struct WindowContextVt { before_window_id: [usize; 7], get_window_id: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr }
#[repr(C)]
struct ModelStaticsVt {
    base: UnknownVt,
    get_iids: usize,
    get_runtime_class_name: usize,
    get_trust_level: usize,
    close_requested_async: unsafe extern "system" fn(*mut ModelStatics, i32, *mut *mut c_void) -> Hr,
}
#[repr(C)]
struct AsyncInfoVt {
    base: UnknownVt,
    get_iids: usize,
    get_runtime_class_name: usize,
    get_trust_level: usize,
    get_id: usize,
    get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    get_error: usize,
    cancel: unsafe extern "system" fn(*mut c_void) -> Hr,
    close: unsafe extern "system" fn(*mut c_void) -> Hr,
}
#[repr(C)]
struct AsyncBoolVt {
    base: UnknownVt,
    get_iids: usize,
    get_runtime_class_name: usize,
    get_trust_level: usize,
    put_completed: usize,
    get_completed: usize,
    get_results: unsafe extern "system" fn(*mut c_void, *mut u8) -> Hr,
}

#[repr(C)]
struct FrameManager { vt: *const FrameManagerVt }
#[repr(C)]
struct FrameManagerVt {
    base: UnknownVt,
    create_frame: unsafe extern "system" fn(*mut FrameManager, *mut *mut Frame) -> Hr,
    create_frame_with_options: unsafe extern "system" fn(*mut FrameManager, u32, *mut *mut Frame) -> Hr,
    destroy_frame: unsafe extern "system" fn(*mut FrameManager, *mut Frame) -> Hr,
    get_frame_array: unsafe extern "system" fn(*mut FrameManager, *mut *mut ObjectArray) -> Hr,
    register_for_frame_events: unsafe extern "system" fn(*mut FrameManager, *mut FrameEventHandler, *mut u32) -> Hr,
    unregister_for_frame_events: unsafe extern "system" fn(*mut FrameManager, u32) -> Hr,
    enable_layout_frames: unsafe extern "system" fn(*mut FrameManager) -> Hr,
}

#[repr(C)]
struct FrameEventHandler {
    vt: *const FrameEventVt,
    refs: AtomicU32,
    events: Mutex<Vec<FrameEvent>>,
}
enum FrameEvent { Position(usize), Command(usize, Guid), Chrome(usize) }
#[repr(C)]
struct FrameEventVt {
    base: UnknownVt,
    on_position_changed: unsafe extern "system" fn(*mut FrameEventHandler, *mut Frame) -> Hr,
    on_command: unsafe extern "system" fn(*mut FrameEventHandler, *mut Frame, *const Guid, u32) -> Hr,
    on_chrome_offsets_changed: unsafe extern "system" fn(*mut FrameEventHandler, *mut Frame) -> Hr,
}

unsafe extern "system" fn event_qi(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() { return 0x80004003u32 as i32; }
    *out = null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_FRAME_EVENTS { return 0x80004002u32 as i32; }
    event_add_ref(this);
    *out = this;
    0
}
unsafe extern "system" fn event_add_ref(this: *mut c_void) -> u32 {
    let handler = &*(this as *mut FrameEventHandler);
    handler.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn event_release(this: *mut c_void) -> u32 {
    let handler = &*(this as *mut FrameEventHandler);
    let remaining = handler.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut FrameEventHandler));
    }
    remaining
}
unsafe extern "system" fn event_position(this: *mut FrameEventHandler, frame: *mut Frame) -> Hr {
    let handler = &*this;
    if let Ok(mut events) = handler.events.lock() { events.push(FrameEvent::Position(frame as usize)); }
    0
}
unsafe extern "system" fn event_command(this: *mut FrameEventHandler, frame: *mut Frame, command: *const Guid, _: u32) -> Hr {
    if command.is_null() { return 0x80004003u32 as i32; }
    let handler = &*this;
    if let Ok(mut events) = handler.events.lock() { events.push(FrameEvent::Command(frame as usize, *command)); }
    0
}
unsafe extern "system" fn event_chrome(this: *mut FrameEventHandler, frame: *mut Frame) -> Hr {
    let handler = &*this;
    if let Ok(mut events) = handler.events.lock() { events.push(FrameEvent::Chrome(frame as usize)); }
    0
}
static FRAME_EVENT_VT: FrameEventVt = FrameEventVt {
    base: UnknownVt { query_interface: event_qi, add_ref: event_add_ref, release: event_release },
    on_position_changed: event_position,
    on_command: event_command,
    on_chrome_offsets_changed: event_chrome,
};

#[repr(C)]
struct Frame { vt: *const FrameVt }
#[repr(C)]
struct FrameVt {
    base: UnknownVt,
    get_frame_window: unsafe extern "system" fn(*mut Frame, *mut Hwnd) -> Hr,
    set_position: unsafe extern "system" fn(*mut Frame, *mut Position) -> Hr,
    get_presented_window: unsafe extern "system" fn(*mut Frame, *mut Hwnd) -> Hr,
    set_presented_window: unsafe extern "system" fn(*mut Frame, Hwnd) -> Hr,
    set_system_visual: unsafe extern "system" fn(*mut Frame, u32) -> Hr,
    get_system_visual: unsafe extern "system" fn(*mut Frame, *mut u32) -> Hr,
    set_application_id: unsafe extern "system" fn(*mut Frame, *const u16, i32) -> Hr,
    set_minimum_size: unsafe extern "system" fn(*mut Frame, *const Size) -> Hr, // 10
    before_chrome: [usize; 2], // 11..12
    get_chrome_options: unsafe extern "system" fn(*mut Frame, *mut u32) -> Hr, // 13
    set_chrome_options: unsafe extern "system" fn(*mut Frame, u32, u32) -> Hr, // 14: mask, value
    get_chrome_offsets: unsafe extern "system" fn(*mut Frame, *mut Rect) -> Hr,
    title_state: [usize; 2], // 16..17
    get_title_bar: unsafe extern "system" fn(*mut Frame, *mut *mut c_void) -> Hr, // 18
    after_title: [usize; 3], // 19..21
    set_operating_mode: unsafe extern "system" fn(*mut Frame, i32) -> Hr, // 22
}
#[repr(C)]
struct TitleBarVt {
    base: UnknownVt,
    set_window_title: unsafe extern "system" fn(*mut c_void, *const u16) -> Hr,
    set_is_visible: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    before_notices: [usize; 3], // 5..7
    on_color: unsafe extern "system" fn(*mut c_void) -> Hr, // 8
    on_drawn: unsafe extern "system" fn(*mut c_void) -> Hr, // 9
    on_hit_test: unsafe extern "system" fn(*mut c_void) -> Hr, // 10
    before_overlay: [usize; 7], // 11..17
    on_overlay: unsafe extern "system" fn(*mut c_void) -> Hr, // 18
    on_icon: unsafe extern "system" fn(*mut c_void, *const u8, u32) -> Hr, // 19
}

#[repr(C)]
struct Position { vt: *const PositionVt, refs: AtomicU32, rect: Mutex<Rect>, marshal: std::sync::atomic::AtomicPtr<c_void> }
#[repr(C)]
struct PositionVt {
    base: UnknownVt,
    get_rect: unsafe extern "system" fn(*mut Position, *mut Rect) -> Hr,
}
const IID_IMARSHAL: Guid = Guid { a: 3, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_IAGILE_OBJECT: Guid = Guid { a: 0x94ea2b94, b: 0xe9cc, c: 0x49e0, d: [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90] };
unsafe extern "system" fn position_qi(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() { return 0x80004003u32 as i32; }
    *out = null_mut();
    // The frame host hands it to its window's thread as it is: without both of these that fails (RPC_E_WRONG_THREAD).
    if *iid == IID_IMARSHAL {
        let position = &*(this as *mut Position);
        let mut inner = position.marshal.load(Ordering::Acquire);
        if inner.is_null() {
            let hr = CoCreateFreeThreadedMarshaler(this, &mut inner);
            if hr < 0 { return hr; }
            if let Err(first) = position.marshal.compare_exchange(null_mut(), inner, Ordering::AcqRel, Ordering::Acquire) {
                let vt = (*(inner as *mut Unknown)).vt;
                ((*vt).release)(inner);
                inner = first;
            }
        }
        let vt = (*(inner as *mut Unknown)).vt;
        return ((*vt).query_interface)(inner, iid, out);
    }
    if *iid != IID_IUNKNOWN && *iid != IID_POSITION && *iid != IID_IAGILE_OBJECT { return 0x80004002u32 as i32; }
    position_add_ref(this);
    *out = this;
    0
}
unsafe extern "system" fn position_add_ref(this: *mut c_void) -> u32 {
    let position = &*(this as *mut Position);
    position.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn position_release(this: *mut c_void) -> u32 {
    let position = &*(this as *mut Position);
    let remaining = position.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let inner = position.marshal.load(Ordering::Acquire);
        if !inner.is_null() { let vt = (*(inner as *mut Unknown)).vt; ((*vt).release)(inner); }
        drop(Box::from_raw(this as *mut Position));
    }
    remaining
}
unsafe extern "system" fn position_rect(this: *mut Position, out: *mut Rect) -> Hr {
    if out.is_null() { return 0x80004003u32 as i32; }
    let position = &*this;
    match position.rect.lock() {
        Ok(rect) => { *out = *rect; 0 }
        Err(_) => 0x80004005u32 as i32,
    }
}
static POSITION_VT: PositionVt = PositionVt {
    base: UnknownVt { query_interface: position_qi, add_ref: position_add_ref, release: position_release },
    get_rect: position_rect,
};

#[repr(C)]
struct ObjectArray { vt: *const ObjectArrayVt }
#[repr(C)]
struct ObjectArrayVt {
    base: UnknownVt,
    get_count: unsafe extern "system" fn(*mut ObjectArray, *mut u32) -> Hr,
    get_at: unsafe extern "system" fn(*mut ObjectArray, u32, *const Guid, *mut *mut c_void) -> Hr,
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> Hr;
    fn CoUninitialize();
    fn CoCreateFreeThreadedMarshaler(outer: *mut c_void, out: *mut *mut c_void) -> Hr;
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, object: *mut *mut c_void) -> Hr;
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoGetActivationFactory(name: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr;
    fn WindowsCreateString(text: *const u16, length: u32, out: *mut *mut c_void) -> Hr;
    fn WindowsDeleteString(value: *mut c_void) -> Hr;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" { fn RtlGetVersion(version: *mut OsVersion) -> i32; }
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
    fn GetClassNameW(hwnd: Hwnd, buffer: *mut u16, capacity: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, count: i32) -> i32;
    fn MapWindowPoints(from: Hwnd, to: Hwnd, points: *mut Point, count: u32) -> i32;
    fn EnumPropsExW(hwnd: Hwnd, callback: unsafe extern "system" fn(Hwnd, *const u16, isize, usize) -> i32,
        data: usize) -> i32;
    fn GetWindow(hwnd: Hwnd, command: u32) -> Hwnd;
    fn GetAncestor(hwnd: Hwnd, flags: u32) -> Hwnd;
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn IsZoomed(hwnd: Hwnd) -> i32;
    fn IsWindow(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, width: i32, height: i32, flags: u32) -> i32;
    fn PostMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
    fn SetWinEventHook(first: u32, last: u32, module: isize,
        callback: unsafe extern "system" fn(isize, u32, Hwnd, i32, i32, u32, u32),
        process: u32, thread: u32, flags: u32) -> isize;
    fn UnhookWinEvent(hook: isize) -> i32;
    fn PeekMessageW(message: *mut Msg, hwnd: Hwnd, first: u32, last: u32, remove: u32) -> i32;
    fn TranslateMessage(message: *const Msg) -> i32;
    fn DispatchMessageW(message: *const Msg) -> isize;
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, flags: u32) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, capacity: u32) -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn CloseHandle(handle: isize) -> i32;
    fn GetApplicationUserModelId(process: isize, length: *mut u32, buffer: *mut u16) -> i32;
    fn LoadLibraryW(name: *const u16) -> isize;
    fn FreeLibrary(module: isize) -> i32;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}
#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" { fn DwmGetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *mut c_void, size: u32) -> Hr; }
#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" { fn DwmSetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *const c_void, size: u32) -> Hr; }

struct Com(*mut c_void);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() { unsafe { let vt = (*(self.0 as *mut Unknown)).vt; ((*vt).release)(self.0); } }
    }
}
#[repr(C)]
struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }
struct Apartment;
impl Apartment {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
        if hr < 0 { Err(format!("CoInitializeEx: {hr:#010x}")) } else { Ok(Self) }
    }
}
impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }

fn build() -> Result<u32, String> {
    let mut v: OsVersion = unsafe { zeroed() };
    v.size = size_of::<OsVersion>() as u32;
    let status = unsafe { RtlGetVersion(&mut v) };
    if status < 0 { return Err(format!("RtlGetVersion: {status:#010x}")); }
    Ok(v.build)
}

unsafe extern "system" fn collect(hwnd: Hwnd, data: isize) -> i32 {
    let frames = &mut *(data as *mut Vec<Hwnd>);
    let mut name = [0u16; 80];
    let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32);
    if len > 0 && String::from_utf16_lossy(&name[..len as usize]) == "ApplicationFrameWindow" { frames.push(hwnd); }
    1
}

fn windows() -> Vec<Hwnd> {
    let mut frames = Vec::new();
    unsafe { EnumWindows(collect, &mut frames as *mut _ as isize); }
    frames
}

fn describe(hwnd: Hwnd) -> String {
    let mut pid = 0;
    let mut rect = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    let mut cloaked = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        GetWindowRect(hwnd, &mut rect);
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut c_void, 4);
        let state = if IsIconic(hwnd) != 0 { "minimized" } else if IsZoomed(hwnd) != 0 { "maximized" } else { "normal" };
        format!("hwnd={hwnd:#x} pid={pid} {state} visible={} cloaked={} owner={:#x} tool={} rect=({},{})-({},{})",
            IsWindowVisible(hwnd) != 0, cloaked != 0, GetWindow(hwnd, GW_OWNER),
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0,
            rect.left, rect.top, rect.right, rect.bottom)
    }
}

fn manager() -> Result<Com, String> {
    let mut pointer = null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_FRAME_HOST, null_mut(), CLSCTX_FRAME_HOST, &IID_IUNKNOWN, &mut pointer) };
    let unknown = Com(pointer);
    if hr < 0 || unknown.0.is_null() { return Err(format!("frame host activation: {hr:#010x}")); }
    let mut manager = null_mut();
    let vt = unsafe { (*(unknown.0 as *mut Unknown)).vt };
    let hr = unsafe { ((*vt).query_interface)(unknown.0, &IID_FRAME_MANAGER, &mut manager) };
    let manager = Com(manager);
    if hr < 0 || manager.0.is_null() { Err(format!("IApplicationFrameManager QueryInterface: {hr:#010x}")) } else { Ok(manager) }
}

fn model_statics() -> Result<Com, String> {
    let class: Vec<u16> = "Windows.Internal.ApplicationModel.WindowManagement.UniversalAppModelInProc".encode_utf16().collect();
    let mut name = null_mut();
    let hr = unsafe { WindowsCreateString(class.as_ptr(), class.len() as u32, &mut name) };
    if hr < 0 { return Err(format!("WindowsCreateString: {hr:#010x}")); }
    let mut object = null_mut();
    let hr = unsafe { RoGetActivationFactory(name, &IID_MODEL_STATICS, &mut object) };
    unsafe { WindowsDeleteString(name); }
    let object = Com(object);
    if hr < 0 || object.0.is_null() { Err(format!("UniversalAppModelInProc factory: {hr:#010x}")) } else { Ok(object) }
}

type WindowFromId = unsafe extern "system" fn(i32, *mut Hwnd) -> Hr;
struct WindowIdApi { module: isize, call: WindowFromId }
impl WindowIdApi {
    fn new() -> Result<Self, String> {
        let mut name = vec![0u16; 32768];
        let length = unsafe { GetSystemDirectoryW(name.as_mut_ptr(), name.len() as u32) } as usize;
        if length == 0 || length >= name.len() - 16 { return Err("GetSystemDirectoryW failed".into()); }
        name.truncate(length);
        name.extend("\\Windows.UI.dll\0".encode_utf16());
        let module = unsafe { LoadLibraryW(name.as_ptr()) };
        if module == 0 { return Err("Windows.UI.dll is unavailable".into()); }
        let address = unsafe { GetProcAddress(module, b"GetWindowFromWindowId\0".as_ptr()) };
        if address.is_null() {
            unsafe { FreeLibrary(module); }
            return Err("GetWindowFromWindowId export is unavailable".into());
        }
        let call = unsafe { std::mem::transmute_copy(&address) };
        Ok(Self { module, call })
    }
    fn resolve(&self, id: i32) -> Result<Hwnd, String> {
        let mut hwnd = 0;
        let hr = unsafe { (self.call)(id, &mut hwnd) };
        if hr < 0 || hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
            Err(format!("GetWindowFromWindowId: {hr:#010x}"))
        } else { Ok(hwnd) }
    }
}
impl Drop for WindowIdApi { fn drop(&mut self) { unsafe { FreeLibrary(self.module); } } }

fn context_hwnd(manager: *mut c_void, context_id: i32, api: &WindowIdApi) -> Result<(Hwnd, Com), String> {
    let vt = unsafe { *(manager as *mut *const LifecycleManagerVt) };
    let mut context = null_mut();
    let hr = unsafe { ((*vt).get_context)(manager, context_id, &mut context) };
    let context = Com(context);
    if hr < 0 || context.0.is_null() { return Err(format!("TryGetContextFromId: {hr:#010x}")); }
    let vt = unsafe { *(context.0 as *mut *const WindowContextVt) };
    let mut id = 0;
    let hr = unsafe { ((*vt).get_window_id)(context.0, &mut id) };
    if hr < 0 || id == 0 { return Err(format!("IUwpWindowContext::get_WindowId: {hr:#010x}")); }
    Ok((api.resolve(id)?, context))
}

fn request_close(model: &Com, app: Hwnd) -> Result<Com, String> {
    let id = app as i32;
    if (id as isize) != app { return Err("CoreWindow HWND is not a WindowId on this build".into()); }
    let m = model.0 as *mut ModelStatics;
    let vt = unsafe { (*m).vt };
    let mut operation = null_mut();
    let hr = unsafe { ((*vt).close_requested_async)(m, id, &mut operation) };
    let operation = Com(operation);
    if hr < 0 || operation.0.is_null() { Err(format!("CloseRequestedAsync: {hr:#010x}")) } else { Ok(operation) }
}

/// The answer of an operation with a yes or no (None: not yet). To a close request it is "Cancel".
fn close_result(operation: &Com) -> Result<Option<bool>, String> {
    let unknown = unsafe { (*(operation.0 as *mut Unknown)).vt };
    let mut info = null_mut();
    let hr = unsafe { ((*unknown).query_interface)(operation.0, &IID_ASYNC_INFO, &mut info) };
    let info = Com(info);
    if hr < 0 || info.0.is_null() { return Err(format!("IAsyncInfo QueryInterface: {hr:#010x}")); }
    let vt = unsafe { *(info.0 as *mut *const AsyncInfoVt) };
    let mut status = 0;
    let hr = unsafe { ((*vt).get_status)(info.0, &mut status) };
    if hr < 0 { return Err(format!("IAsyncInfo::get_Status: {hr:#010x}")); }
    let result = match status {
        0 => Ok(None),
        1 => {
            let vt = unsafe { *(operation.0 as *mut *const AsyncBoolVt) };
            let mut answer = 0;
            let hr = unsafe { ((*vt).get_results)(operation.0, &mut answer) };
            if hr < 0 { Err(format!("CloseRequestedAsync GetResults: {hr:#010x}")) } else { Ok(Some(answer != 0)) }
        }
        // (taken back)
        2 => Ok(Some(true)),
        3 => Err("app close request failed".into()),
        _ => Err(format!("unexpected app close status {status}")),
    };
    if status != 0 { unsafe { ((*vt).close)(info.0); } }
    result
}

fn terminate_activity_host(manager: *mut c_void, context_id: i32) -> Result<Com, String> {
    if manager.is_null() { return Err("lifecycle manager is unavailable".into()); }
    let vt = unsafe { *(manager as *mut *const LifecycleManagerVt) };
    let mut operation = null_mut();
    let hr = unsafe { ((*vt).terminate_host)(manager, context_id, &mut operation) };
    let operation = Com(operation);
    if hr < 0 || operation.0.is_null() { Err(format!("TerminateActivityHostAsync: {hr:#010x}")) }
    else { Ok(operation) }
}

fn frame_count(manager: &Com) -> Result<u32, String> {
    let m = manager.0 as *mut FrameManager;
    let mut array = null_mut();
    let vt = unsafe { (*m).vt };
    let hr = unsafe { ((*vt).get_frame_array)(m, &mut array) };
    let array = Com(array as *mut c_void);
    if hr < 0 || array.0.is_null() { return Err(format!("GetFrameArray: {hr:#010x}")); }
    let a = array.0 as *mut ObjectArray;
    let mut count = 0;
    let vt = unsafe { (*a).vt };
    let hr = unsafe { ((*vt).get_count)(a, &mut count) };
    if hr < 0 { Err(format!("IObjectArray::GetCount: {hr:#010x}")) } else { Ok(count) }
}

static WINDOW_EVENTS: Mutex<Vec<(u32, Hwnd)>> = Mutex::new(Vec::new());

pub(crate) fn readiness_event(code: u32, hwnd: Hwnd) {
    if hwnd != 0 && (code == 0x24 || code == 0x26) {
        if let Ok(mut events) = WINDOW_EVENTS.lock() { events.push((code, hwnd)); }
    }
}

unsafe extern "system" fn window_event(_: isize, event: u32, hwnd: Hwnd, object: i32, child: i32, _: u32, _: u32) {
    if hwnd != 0 && object == OBJID_WINDOW && child == 0 {
        if let Ok(mut events) = WINDOW_EVENTS.lock() { events.push((event, hwnd)); }
    }
}

struct Hook(isize);
impl Drop for Hook { fn drop(&mut self) { unsafe { UnhookWinEvent(self.0); } } }

fn core_window(hwnd: Hwnd) -> bool {
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    len > 0 && String::from_utf16_lossy(&class[..len as usize]) == "Windows.UI.Core.CoreWindow"
}

unsafe extern "system" fn collect_core(hwnd: Hwnd, data: isize) -> i32 {
    if core_window(hwnd) {
        let found = &mut *(data as *mut HashSet<Hwnd>);
        found.insert(hwnd);
    }
    1
}

fn core_windows() -> HashSet<Hwnd> {
    let mut found = HashSet::new();
    unsafe { EnumWindows(collect_core, &mut found as *mut _ as isize); }
    found
}

fn app_id(hwnd: Hwnd) -> Result<Vec<u16>, String> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid); }
    if pid == 0 { return Err("CoreWindow has no process".into()); }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process == 0 { return Err(format!("OpenProcess({pid}) failed")); }
    struct Handle(isize);
    impl Drop for Handle { fn drop(&mut self) { unsafe { CloseHandle(self.0); } } }
    let _handle = Handle(process);
    let mut len = 0u32;
    let result = unsafe { GetApplicationUserModelId(process, &mut len, null_mut()) };
    if result != ERROR_INSUFFICIENT_BUFFER || len == 0 || len > 4096 {
        return Err(format!("GetApplicationUserModelId size: {result}"));
    }
    let mut id = vec![0u16; len as usize];
    let result = unsafe { GetApplicationUserModelId(process, &mut len, id.as_mut_ptr()) };
    if result != 0 || len == 0 { return Err(format!("GetApplicationUserModelId: {result}")); }
    id.truncate(len as usize);
    if id.last() != Some(&0) { return Err("application ID has no terminator".into()); }
    Ok(id)
}

struct FrameEntry {
    app: Hwnd, app_pid: u32, hwnd: Hwnd, frame: Com, position: Com, restore_app_cloak: bool,
    context: Option<Com>, context_id: Option<i32>,
    window_id: i32, last_bounds: Option<crate::appmodel::Bounds>, last_minimized: Option<bool>,
    last_visible: Option<bool>, last_running: Option<bool>, last_importance: Option<u32>, resizing: bool, splash: bool,
    wait_layout: bool, wait_unfreeze: bool, desktop_shown: bool, last_title: Option<String>,
    full_screen: bool, normal_rect: Option<Rect>, compact_rect: Option<Rect>, was_topmost: bool,
    last_presenter: Option<i32>, attached_at: Instant,
}
struct FrameSession { manager: *mut FrameManager, entries: HashMap<Hwnd, FrameEntry> }
impl Drop for FrameSession {
    fn drop(&mut self) {
        for (_, entry) in self.entries.drain() { detach(self.manager, entry); }
    }
}

fn shell_cloak(hwnd: Hwnd, hide: bool) -> Result<(), String> {
    let value: i32 = i32::from(hide);
    let hr = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, (&value as *const i32).cast(), 4) };
    if hr < 0 { Err(format!("DwmSetWindowAttribute(CLOAK): {hr:#010x}")) } else { Ok(()) }
}

fn attach(manager: *mut FrameManager, app: Hwnd, shell_owns: bool) -> Result<FrameEntry, String> {
    let window_id = app as i32;
    if window_id as isize != app { return Err("CoreWindow HWND is not a 32-bit WindowId".into()); }
    let id = app_id(app)?;
    let mut app_pid = 0;
    unsafe { GetWindowThreadProcessId(app, &mut app_pid); }
    if app_pid == 0 { return Err("CoreWindow process vanished".into()); }
    let vt = unsafe { (*manager).vt };
    let mut frame = null_mut();
    let hr = unsafe { ((*vt).create_frame)(manager, &mut frame) };
    if hr < 0 || frame.is_null() {
        if !frame.is_null() {
            unsafe { ((*vt).destroy_frame)(manager, frame); }
            drop(Com(frame as *mut c_void));
        }
        return Err(format!("CreateFrame: {hr:#010x}"));
    }
    let frame_guard = Com(frame as *mut c_void);
    let frame_vt = unsafe { (*frame).vt };
    let mut hwnd = 0;
    let hr = unsafe { ((*frame_vt).get_frame_window)(frame, &mut hwnd) };
    if hr < 0 || hwnd == 0 {
        unsafe { ((*vt).destroy_frame)(manager, frame); }
        return Err(format!("GetFrameWindow: {hr:#010x}"));
    }
    let position = Box::into_raw(Box::new(Position {
        vt: &POSITION_VT,
        refs: AtomicU32::new(1),
        rect: Mutex::new(Rect { left: 100, top: 100, right: 900, bottom: 700 }),
        marshal: std::sync::atomic::AtomicPtr::new(null_mut()),
    }));
    let position_guard = Com(position as *mut c_void);
    let hr = unsafe { ((*frame_vt).set_position)(frame, position) };
    if hr < 0 {
        unsafe { ((*vt).destroy_frame)(manager, frame); }
        return Err(format!("SetPosition: {hr:#010x}"));
    }
    let hr = unsafe { ((*frame_vt).set_application_id)(frame, id.as_ptr(), 0) };
    if hr < 0 {
        unsafe { ((*vt).destroy_frame)(manager, frame); }
        return Err(format!("SetApplicationId: {hr:#010x}"));
    }
    let hr = unsafe { ((*frame_vt).set_presented_window)(frame, app) };
    if hr < 0 {
        unsafe { ((*vt).destroy_frame)(manager, frame); }
        return Err(format!("SetPresentedWindow: {hr:#010x}"));
    }
    let hr = unsafe { ((*frame_vt).set_operating_mode)(frame, 1) };
    if hr < 0 {
        unsafe { ((*frame_vt).set_presented_window)(frame, 0); ((*vt).destroy_frame)(manager, frame); }
        return Err(format!("SetOperatingMode: {hr:#010x}"));
    }
    let hr = unsafe { ((*frame_vt).set_chrome_options)(frame, 0xff, 0x61) };
    if hr < 0 {
        unsafe { ((*frame_vt).set_presented_window)(frame, 0); ((*vt).destroy_frame)(manager, frame); }
        return Err(format!("SetChromeOptions(ordinary): {hr:#010x}"));
    }
    let splash_hr = unsafe { ((*frame_vt).set_system_visual)(frame, 1) };
    let splash = splash_hr >= 0;
    if !splash { eprintln!("package splash unavailable ({splash_hr:#010x}); showing the app frame"); }
    let mut restore_app_cloak = false;
    if shell_owns {
        let mut state = 0u32;
        let hr = unsafe { DwmGetWindowAttribute(app, DWMWA_CLOAKED, (&mut state as *mut u32).cast(), 4) };
        if hr < 0 {
            unsafe { ((*frame_vt).set_presented_window)(frame, 0); ((*vt).destroy_frame)(manager, frame); }
            return Err(format!("DwmGetWindowAttribute(CLOAKED): {hr:#010x}"));
        }
        if state & 2 != 0 {
            if let Err(error) = shell_cloak(app, false) {
                unsafe { ((*frame_vt).set_presented_window)(frame, 0); ((*vt).destroy_frame)(manager, frame); }
                return Err(error);
            }
            restore_app_cloak = true;
        }
        if let Err(error) = shell_cloak(hwnd, false) {
            if restore_app_cloak { let _ = shell_cloak(app, true); }
            unsafe { ((*frame_vt).set_presented_window)(frame, 0); ((*vt).destroy_frame)(manager, frame); }
            return Err(error);
        }
    }
    unsafe { ShowWindow(hwnd, SW_SHOWNORMAL); }
    if shell_owns { crate::winman::come_to_front(hwnd); }
    Ok(FrameEntry { app, app_pid, hwnd, frame: frame_guard, position: position_guard, restore_app_cloak, context: None,
        context_id: None,
        window_id, last_bounds: None, last_minimized: None, last_visible: None, last_running: None, last_importance: None,
        resizing: false, splash, wait_layout: false, wait_unfreeze: false, desktop_shown: true,
        last_title: None, full_screen: false, normal_rect: None, compact_rect: None, was_topmost: false,
        last_presenter: None, attached_at: Instant::now() })
}

unsafe extern "system" fn title_property(_: Hwnd, name: *const u16, _: isize, data: usize) -> i32 {
    if (name as usize) <= 0xffff { return 1; }
    let output = &mut *(data as *mut Option<String>);
    let prefix = "ApplicationView_CustomWindowTitle#";
    let mut name_len = 0usize;
    while name_len < 512 && *name.add(name_len) != 0 { name_len += 1; }
    if name_len == 512 { return 1; }
    let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, name_len));
    if let Some(suffix) = text.strip_prefix(prefix) {
        if let Some((number, title)) = suffix.split_once('#') {
            if number.parse::<u32>().is_ok() { *output = Some(title.to_string()); return 0; }
        }
    }
    1
}

fn sync_title(entry: &mut FrameEntry) -> Result<(), String> {
    let mut title = None;
    unsafe { EnumPropsExW(entry.app, title_property, &mut title as *mut Option<String> as usize); }
    let title = title.or_else(|| {
        // none of its own: the name of its window
        let mut text = [0u16; 256];
        let n = unsafe { GetWindowTextW(entry.app, text.as_mut_ptr(), text.len() as i32) };
        (n > 0).then(|| String::from_utf16_lossy(&text[..n as usize]))
    });
    let Some(title) = title else { return Ok(()); };
    if entry.last_title.as_ref() == Some(&title) { return Ok(()); }
    let frame = entry.frame.0 as *mut Frame;
    let vt = unsafe { (*frame).vt };
    let mut raw = null_mut();
    let hr = unsafe { ((*vt).get_title_bar)(frame, &mut raw) };
    let bar = Com(raw);
    if hr < 0 || bar.0.is_null() { return Err(format!("GetTitleBar: {hr:#010x}")); }
    let bvt = unsafe { *(bar.0 as *mut *const TitleBarVt) };
    let wide: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let hr = unsafe { ((*bvt).set_window_title)(bar.0, wide.as_ptr()) };
    if hr < 0 { return Err(format!("SetWindowTitle: {hr:#010x}")); }
    entry.last_title = Some(title);
    Ok(())
}

fn set_title_bar_visible(entry: &FrameEntry, visible: bool) -> Result<(), String> {
    let frame = entry.frame.0 as *mut Frame;
    let vt = unsafe { (*frame).vt };
    let mut raw = null_mut();
    let hr = unsafe { ((*vt).get_title_bar)(frame, &mut raw) };
    let bar = Com(raw);
    if hr < 0 || bar.0.is_null() { return Err(format!("GetTitleBar: {hr:#010x}")); }
    let bvt = unsafe { *(bar.0 as *mut *const TitleBarVt) };
    let hr = unsafe { ((*bvt).set_is_visible)(bar.0, i32::from(visible)) };
    if hr < 0 { Err(format!("SetIsVisible(title bar): {hr:#010x}")) } else { Ok(()) }
}

fn place_frame(entry: &FrameEntry, rect: Rect) -> Result<(), String> {
    let position = unsafe { &*(entry.position.0 as *mut Position) };
    *position.rect.lock().map_err(|_| "position state poisoned")? = rect;
    let frame = entry.frame.0 as *mut Frame;
    let vt = unsafe { (*frame).vt };
    let hr = unsafe { ((*vt).set_position)(frame, entry.position.0 as *mut Position) };
    if hr < 0 { Err(format!("SetPosition: {hr:#010x}")) } else { Ok(()) }
}

fn place_content_bounds(entry: &FrameEntry, bounds: crate::appmodel::Bounds) -> Result<(), String> {
    if ![bounds.x, bounds.y, bounds.width, bounds.height].iter().all(|n| n.is_finite())
        || bounds.width < 1.0 || bounds.height < 1.0 || bounds.width > 32768.0 || bounds.height > 32768.0 {
        return Err("invalid compact-overlay content bounds".into());
    }
    let mut outer = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    let mut client = outer;
    let mut chrome = outer;
    let frame = entry.frame.0 as *mut Frame;
    let vt = unsafe { (*frame).vt };
    if unsafe { GetWindowRect(entry.hwnd, &mut outer) } == 0
        || unsafe { GetClientRect(entry.hwnd, &mut client) } == 0
        || unsafe { ((*vt).get_chrome_offsets)(frame, &mut chrome) } < 0 {
        return Err("read frame geometry failed".into());
    }
    let mut content = Rect { left: client.left + chrome.left, top: client.top + chrome.top,
        right: client.right - chrome.right, bottom: client.bottom - chrome.bottom };
    unsafe { MapWindowPoints(entry.hwnd, 0, (&mut content as *mut Rect).cast(), 2); }
    let outer_width = outer.right - outer.left;
    let outer_height = outer.bottom - outer.top;
    outer.left = (bounds.x.round() as i32).saturating_add(outer.left - content.left);
    outer.top = (bounds.y.round() as i32).saturating_add(outer.top - content.top);
    outer.right = outer.left.saturating_add((bounds.width.round() as i32)
        .saturating_add(outer_width - (content.right - content.left)));
    outer.bottom = outer.top.saturating_add((bounds.height.round() as i32)
        .saturating_add(outer_height - (content.bottom - content.top)));
    place_frame(entry, outer)
}

fn leave_compact_overlay(entry: &mut FrameEntry) -> Result<(), String> {
    let Some(rect) = entry.compact_rect else { return Ok(()); };
    place_frame(entry, rect)?;
    if !entry.was_topmost && unsafe { SetWindowPos(entry.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0,
        SWP_NOMOVE_NOSIZE_NOACTIVATE) } == 0 {
        return Err("SetWindowPos(not topmost) failed".into());
    }
    entry.compact_rect = None;
    Ok(())
}

fn sync_presentation(entry: &mut FrameEntry) -> Result<(), String> {
    let state = crate::appmodel::presentation(entry.window_id)?;
    if entry.last_presenter != Some(state.presenter) {
        println!("app {:#x} presenter mode {}", entry.app, state.presenter);
        entry.last_presenter = Some(state.presenter);
    }
    if entry.compact_rect.is_some() && (state.app_view_mode != 2 || state.full_screen) {
        leave_compact_overlay(entry)?;
    }
    if entry.full_screen != state.full_screen && state.full_screen {
        let mut original = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetWindowRect(entry.hwnd, &mut original) } == 0 { return Err("GetWindowRect(frame) failed".into()); }
        let monitor = unsafe { MonitorFromWindow(entry.hwnd, 2) };
        if monitor == 0 { return Err("MonitorFromWindow failed".into()); }
        let mut info = MonitorInfo { size: size_of::<MonitorInfo>() as u32,
            monitor: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            work: Rect { left: 0, top: 0, right: 0, bottom: 0 }, flags: 0 };
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 { return Err("GetMonitorInfoW failed".into()); }
        let frame = entry.frame.0 as *mut Frame;
        let vt = unsafe { (*frame).vt };
        let hr = unsafe { ((*vt).set_chrome_options)(frame, 0xff, 0) };
        if hr < 0 { return Err(format!("SetChromeOptions(full screen): {hr:#010x}")); }
        if let Err(error) = set_title_bar_visible(entry, false) {
            unsafe { ((*vt).set_chrome_options)(frame, 0xff, 0x61); }
            return Err(error);
        }
        if let Err(error) = place_frame(entry, info.monitor) {
            let _ = set_title_bar_visible(entry, true);
            unsafe { ((*vt).set_chrome_options)(frame, 0xff, 0x61); }
            return Err(error);
        }
        entry.normal_rect = Some(original);
    } else if entry.full_screen != state.full_screen {
        let frame = entry.frame.0 as *mut Frame;
        let vt = unsafe { (*frame).vt };
        let hr = unsafe { ((*vt).set_chrome_options)(frame, 0xff, 0x61) };
        if hr < 0 { return Err(format!("SetChromeOptions(ordinary): {hr:#010x}")); }
        if let Some(rect) = entry.normal_rect {
            place_frame(entry, rect)?;
        }
        set_title_bar_visible(entry, true)?;
        entry.normal_rect = None;
    }
    entry.full_screen = state.full_screen;
    if state.app_view_mode == 2 && !state.full_screen && entry.compact_rect.is_none() {
        let mut original = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetWindowRect(entry.hwnd, &mut original) } == 0 { return Err("GetWindowRect(frame) failed".into()); }
        let was_topmost = unsafe { GetWindowLongPtrW(entry.hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0;
        place_content_bounds(entry, state.bounds)?;
        if unsafe { SetWindowPos(entry.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE_NOSIZE_NOACTIVATE) } == 0 {
            let _ = place_frame(entry, original);
            return Err("SetWindowPos(topmost) failed".into());
        }
        entry.compact_rect = Some(original);
        entry.was_topmost = was_topmost;
    }
    if let Ok(mut apps) = ACTIVE_APPS.lock() {
        if let Some((_, full)) = apps.iter_mut().find(|(hwnd, _)| *hwnd == entry.app) { *full = entry.full_screen; }
    }
    Ok(())
}

fn update_splash(entry: &mut FrameEntry) -> Result<(), String> {
    if !entry.splash { return Ok(()); }
    let elapsed = entry.attached_at.elapsed();
    let mut frozen = 1u32;
    let thawed = unsafe {
        DwmGetWindowAttribute(entry.app, DWMWA_FREEZE_REPRESENTATION, (&mut frozen as *mut u32).cast(), 4) >= 0
            && frozen == 0
    };
    if !thawed { entry.wait_unfreeze = true; }
    if elapsed < Duration::from_secs(2) && !(elapsed >= Duration::from_millis(250)
        && unsafe { IsWindowVisible(entry.app) } != 0 && thawed && !entry.wait_layout && !entry.wait_unfreeze) {
        return Ok(());
    }
    let frame = entry.frame.0 as *mut Frame;
    let vt = unsafe { (*frame).vt };
    let hr = unsafe { ((*vt).set_system_visual)(frame, 0) };
    if hr < 0 { return Err(format!("SetSystemVisual(0): {hr:#010x}")); }
    entry.splash = false;
    Ok(())
}

fn sync_model(model: &crate::appmodel::Model, entry: &mut FrameEntry) -> Result<(), String> {
    let mut rect = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetClientRect(entry.hwnd, &mut rect) } == 0 { return Err("GetClientRect(frame) failed".into()); }
    let frame = entry.frame.0 as *mut Frame;
    let vt = unsafe { (*frame).vt };
    let mut chrome = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    let hr = unsafe { ((*vt).get_chrome_offsets)(frame, &mut chrome) };
    if hr < 0 { return Err(format!("GetChromeOffsets: {hr:#010x}")); }
    rect.left += chrome.left;
    rect.top += chrome.top;
    rect.right -= chrome.right;
    rect.bottom -= chrome.bottom;
    // A RECT is two consecutive POINTs; MapWindowPoints moves both corners.
    unsafe { MapWindowPoints(entry.hwnd, 0, (&mut rect as *mut Rect).cast(), 2); }
    let bounds = crate::appmodel::Bounds {
        x: rect.left as f32, y: rect.top as f32,
        width: (rect.right - rect.left) as f32, height: (rect.bottom - rect.top) as f32,
    };
    // The frame leaves the app at its own corner; it belongs under the edge (1 pixel, 8 when maximized).
    let place = unsafe {
        let mut at = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(entry.app, &mut at);
        at
    };
    if unsafe { IsIconic(entry.hwnd) } == 0 && (place.left, place.top) != (rect.left, rect.top) && unsafe { GetAncestor(entry.app, GA_ROOT) } == entry.hwnd {
        // no size, order or activation; not waited for, the app may be busy
        unsafe { SetWindowPos(entry.app, 0, chrome.left, chrome.top, 0, 0, 0x4015); }
    }
    if unsafe { IsIconic(entry.hwnd) } == 0 && rect.right > rect.left && rect.bottom > rect.top && entry.last_bounds != Some(bounds) {
        entry.wait_layout = true;
        model.bounds(entry.window_id, bounds)?;
        entry.last_bounds = Some(bounds);
    }
    let minimized = unsafe { IsIconic(entry.hwnd) } != 0;
    if entry.last_minimized != Some(minimized) {
        model.minimized(entry.window_id, minimized)?;
        entry.last_minimized = Some(minimized);
    }
    let visible = entry.desktop_shown && unsafe { IsWindowVisible(entry.hwnd) } != 0 && !minimized;
    if entry.last_visible != Some(visible) {
        model.visible(entry.window_id, i32::from(visible))?;
        entry.last_visible = Some(visible);
    }
    Ok(())
}

fn sync_importance(entry: &mut FrameEntry) -> Result<(), String> {
    let Some(context) = entry.context.as_ref() else { return Ok(()); };
    let visible = entry.last_visible == Some(true);
    let foreground = unsafe { GetForegroundWindow() };
    if entry.last_running != Some(visible) {
        crate::appmodel::context_visible(context.0, visible)?;
        entry.last_running = Some(visible);
    }
    let active = visible && foreground != 0 && (foreground == entry.app || foreground == entry.hwnd
        || unsafe { GetAncestor(foreground, GA_ROOT) } == entry.hwnd);
    let word = 0x80 | (if visible { 2 } else { 4 }) | (if active { 0x40 } else { 0 });
    if entry.last_importance != Some(word) {
        crate::appmodel::importance(context.0, word)?;
        entry.last_importance = Some(word);
    }
    Ok(())
}

fn detach(manager: *mut FrameManager, mut entry: FrameEntry) {
    if entry.compact_rect.is_some() { let _ = leave_compact_overlay(&mut entry); }
    if entry.full_screen {
        let frame = entry.frame.0 as *mut Frame;
        let vt = unsafe { (*frame).vt };
        unsafe { ((*vt).set_chrome_options)(frame, 0xff, 0x61); }
        if let Some(rect) = entry.normal_rect { let _ = place_frame(&entry, rect); }
        let _ = set_title_bar_visible(&entry, true);
    }
    let mut current_pid = 0;
    unsafe { GetWindowThreadProcessId(entry.app, &mut current_pid); }
    if entry.restore_app_cloak && current_pid == entry.app_pid { let _ = shell_cloak(entry.app, true); }
    let frame = entry.frame.0 as *mut Frame;
    unsafe {
        let frame_vt = (*frame).vt;
        let hr = ((*frame_vt).set_presented_window)(frame, 0);
        if hr < 0 { eprintln!("clear presented window: {hr:#010x}"); }
        let vt = (*manager).vt;
        let hr = ((*vt).destroy_frame)(manager, frame);
        if hr < 0 { eprintln!("DestroyFrame: {hr:#010x}"); }
    }
}

static DESKTOP_CHANGES: Mutex<Vec<(i32, bool)>> = Mutex::new(Vec::new());
static ACTIVE_APPS: Mutex<Vec<(Hwnd, bool)>> = Mutex::new(Vec::new());
static SIZE_REQUESTS: Mutex<Vec<(Hwnd, SizeRequest)>> = Mutex::new(Vec::new());
static TITLE_NOTICES: Mutex<Vec<(Hwnd, TitleNotice)>> = Mutex::new(Vec::new());

pub enum TitleNotice { Color, Drawn, HitTest, Overlay, Icon(Vec<u8>) }

pub fn request_title_notice(app: Hwnd, notice: TitleNotice) -> bool {
    if unsafe { IsWindow(app) } == 0 { return false; }
    TITLE_NOTICES.lock().map(|mut queue| {
        if queue.len() >= 32 { return false; }
        queue.push((app, notice));
        true
    }).unwrap_or(false)
}

fn send_title_notice(entry: &FrameEntry, notice: TitleNotice) -> Result<(), String> {
    let frame = entry.frame.0 as *mut Frame;
    let vt = unsafe { (*frame).vt };
    let mut raw = null_mut();
    let hr = unsafe { ((*vt).get_title_bar)(frame, &mut raw) };
    let bar = Com(raw);
    if hr < 0 || bar.0.is_null() { return Err(format!("GetTitleBar: {hr:#010x}")); }
    let bvt = unsafe { *(bar.0 as *mut *const TitleBarVt) };
    let hr = unsafe { match notice {
        TitleNotice::Color => ((*bvt).on_color)(bar.0),
        TitleNotice::Drawn => ((*bvt).on_drawn)(bar.0),
        TitleNotice::HitTest => ((*bvt).on_hit_test)(bar.0),
        TitleNotice::Overlay => ((*bvt).on_overlay)(bar.0),
        TitleNotice::Icon(bytes) => ((*bvt).on_icon)(bar.0,
            if bytes.is_empty() { std::ptr::null() } else { bytes.as_ptr() }, bytes.len() as u32),
    } };
    if hr < 0 { Err(format!("title notice: {hr:#010x}")) } else { Ok(()) }
}

enum SizeRequest { Resize(i32, i32), Minimum(i32, i32), Position(Rect) }

fn enqueue_size(app: Hwnd, request: SizeRequest) -> bool {
    if !ACTIVE_APPS.lock().is_ok_and(|apps| apps.iter().any(|&(hwnd, _)| hwnd == app)) { return false; }
    SIZE_REQUESTS.lock().map(|mut changes| changes.push((app, request))).is_ok()
}

pub fn request_resize(app: Hwnd, width: i32, height: i32) -> bool {
    if width < 192 || height < 48 { return false; }
    if !ACTIVE_APPS.lock().is_ok_and(|apps| apps.iter().any(|&(hwnd, full)| hwnd == app && !full)) { return false; }
    let monitor = unsafe { MonitorFromWindow(app, 2) };
    if monitor == 0 { return false; }
    let mut info = MonitorInfo { size: size_of::<MonitorInfo>() as u32,
        monitor: Rect { left: 0, top: 0, right: 0, bottom: 0 },
        work: Rect { left: 0, top: 0, right: 0, bottom: 0 }, flags: 0 };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 { return false; }
    if width > info.work.right - info.work.left || height > info.work.bottom - info.work.top { return false; }
    enqueue_size(app, SizeRequest::Resize(width, height))
}

pub fn request_minimum_size(app: Hwnd, width: i32, height: i32) -> bool {
    if width < 0 || height < 0 { return false; }
    enqueue_size(app, SizeRequest::Minimum(width, height))
}

pub fn request_position(app: Hwnd, rect: (i32, i32, i32, i32)) -> bool {
    let (left, top, right, bottom) = rect;
    if right <= left || bottom <= top { return false; }
    enqueue_size(app, SizeRequest::Position(Rect { left, top, right, bottom }))
}

// WindowId belongs to the app CoreWindow; the frame trial owns the frame HWND.
pub fn set_desktop_visible(window_id: i32, shown: bool) {
    if let Ok(mut changes) = DESKTOP_CHANGES.lock() { changes.push((window_id, shown)); }
}

fn serve(seconds: u64, shell_owns: bool, contexts: Option<(*mut c_void, &Arc<Mutex<HashSet<i32>>>)>) -> Result<(), String> {
    if !crate::known_build(build()?) { return Err("this build of Windows was not reviewed".into()); }
    let id_api = if shell_owns { Some(WindowIdApi::new()?) } else { None };
    let _apartment = Apartment::new()?;
    let manager = manager()?;
    let model = model_statics()?;
    let window_model = crate::appmodel::Model::new()?;
    println!("frame host reports {} frames", frame_count(&manager)?);
    let m = manager.0 as *mut FrameManager;
    let handler = Box::into_raw(Box::new(FrameEventHandler {
        vt: &FRAME_EVENT_VT,
        refs: AtomicU32::new(1),
        events: Mutex::new(Vec::new()),
    }));
    let handler_guard = Com(handler as *mut c_void);
    let vt = unsafe { (*m).vt };
    let mut cookie = 0;
    let hr = unsafe { ((*vt).register_for_frame_events)(m, handler, &mut cookie) };
    if hr < 0 { return Err(format!("RegisterForFrameEvents: {hr:#010x}")); }
    let subscription = FrameEventSubscription { manager: m, cookie };
    // for the user, an app that was open before (this process started again after a crash) gets a frame too
    let baseline = if crate::serve::together() { HashSet::new() } else { core_windows() };
    let hook = unsafe { SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, 0, window_event, 0, 0, 0) };
    if hook == 0 { return Err("SetWinEventHook failed".into()); }
    let _hook = Hook(hook);
    let move_hook = unsafe { SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, 0, window_event, 0, 0, 0) };
    if move_hook == 0 { return Err("move/size WinEvent hook failed".into()); }
    let _move_hook = Hook(move_hook);
    let mut pending = HashSet::new();
    let mut pending_contexts: HashMap<Hwnd, (i32, Com)> = HashMap::new();
    let mut rejected = HashSet::new();
    let mut reported_model_errors = HashSet::new();
    let mut session = FrameSession { manager: m, entries: HashMap::new() };
    let mut closing: HashMap<Hwnd, (Com, Instant)> = HashMap::new();
    let mut terminating: HashMap<Hwnd, Com> = HashMap::new();
    let mut pending_notices = Vec::new();
    if let Ok(mut apps) = ACTIVE_APPS.lock() { apps.clear(); }
    if let Ok(mut requests) = SIZE_REQUESTS.lock() { requests.clear(); }
    if let Ok(mut notices) = TITLE_NOTICES.lock() { notices.clear(); }
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut last_trace = Instant::now();
    while Instant::now() < until && !crate::serve::stopping() {
        let mut message: Msg = unsafe { zeroed() };
        while unsafe { PeekMessageW(&mut message, 0, 0, 0, PM_REMOVE) } != 0 {
            unsafe { TranslateMessage(&message); DispatchMessageW(&message); }
        }
        let desktop_changes = DESKTOP_CHANGES.lock().map(|mut changes| std::mem::take(&mut *changes)).unwrap_or_default();
        for (id, shown) in desktop_changes {
            if let Some(entry) = session.entries.values_mut().find(|entry| entry.window_id == id) {
                if entry.desktop_shown != shown {
                    let frame_visible = unsafe { IsWindowVisible(entry.hwnd) } != 0
                        && unsafe { IsIconic(entry.hwnd) } == 0;
                    match window_model.desktop_visibility(id, shown, frame_visible) {
                        Ok(()) => {
                            entry.desktop_shown = shown;
                            entry.last_visible = Some(shown && frame_visible);
                        }
                        Err(error) => eprintln!("desktop visibility: {error}"),
                    }
                }
            }
        }
        let requests = SIZE_REQUESTS.lock().map(|mut requests| std::mem::take(&mut *requests)).unwrap_or_default();
        for (app, request) in requests {
            let Some(entry) = session.entries.get_mut(&app) else { continue; };
            let result = match request {
                SizeRequest::Resize(width, height) if !entry.full_screen => {
                    let mut outer = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                    let mut client = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                    let mut chrome = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                    let frame = entry.frame.0 as *mut Frame;
                    let vt = unsafe { (*frame).vt };
                    if unsafe { GetWindowRect(entry.hwnd, &mut outer) } == 0
                        || unsafe { GetClientRect(entry.hwnd, &mut client) } == 0
                        || unsafe { ((*vt).get_chrome_offsets)(frame, &mut chrome) } < 0 {
                        Err("read frame dimensions failed".to_string())
                    } else {
                        let content_width = client.right - client.left - chrome.left - chrome.right;
                        let content_height = client.bottom - client.top - chrome.top - chrome.bottom;
                        let outer_width = outer.right - outer.left;
                        let outer_height = outer.bottom - outer.top;
                        outer.right = outer.left.saturating_add(width.saturating_add(outer_width - content_width));
                        outer.bottom = outer.top.saturating_add(height.saturating_add(outer_height - content_height));
                        place_frame(entry, outer)
                    }
                }
                SizeRequest::Resize(_, _) => Ok(()),
                SizeRequest::Minimum(width, height) => {
                    let frame = entry.frame.0 as *mut Frame;
                    let vt = unsafe { (*frame).vt };
                    let size = Size { width, height };
                    let hr = unsafe { ((*vt).set_minimum_size)(frame, &size) };
                    if hr < 0 { Err(format!("SetMinimumSize: {hr:#010x}")) } else { Ok(()) }
                }
                SizeRequest::Position(rect) if !entry.full_screen => place_frame(entry, rect),
                SizeRequest::Position(_) => Ok(()),
            };
            if let Err(error) = result { eprintln!("app size: {error}"); }
        }
        let notices = TITLE_NOTICES.lock().map(|mut queue| std::mem::take(&mut *queue)).unwrap_or_default();
        pending_notices.extend(notices);
        let changes = WINDOW_EVENTS.lock().map(|mut events| std::mem::take(&mut *events)).unwrap_or_default();
        for (event, hwnd) in changes {
            if event < 0x100 { crate::trace(|| format!("shell hook {event:#x}")); }
            if event == 0x24 || event == 0x26 {
                if let Some(entry) = session.entries.values_mut().find(|entry| entry.app == hwnd || entry.hwnd == hwnd) {
                    if event == 0x24 { entry.wait_unfreeze = false; }
                    if event == 0x26 { entry.wait_layout = false; }
                }
            } else if event == EVENT_SYSTEM_MOVESIZESTART || event == EVENT_SYSTEM_MOVESIZEEND {
                if let Some(entry) = session.entries.values_mut().find(|entry| entry.hwnd == hwnd) {
                    let resizing = event == EVENT_SYSTEM_MOVESIZESTART;
                    if entry.resizing != resizing {
                        match window_model.resizing(entry.window_id, resizing) {
                            Ok(()) => entry.resizing = resizing,
                            Err(error) => {
                                if reported_model_errors.insert(error.clone()) { eprintln!("app model: {error}"); }
                            }
                        }
                    }
                }
            } else if event == EVENT_OBJECT_DESTROY {
                pending.remove(&hwnd);
                rejected.remove(&hwnd);
                closing.remove(&hwnd);
                terminating.remove(&hwnd);
                if let Ok(mut apps) = ACTIVE_APPS.lock() { apps.retain(|&(app, _)| app != hwnd); }
                if let Some(entry) = session.entries.remove(&hwnd) {
                    if !entry.desktop_shown { let _ = window_model.desktop_visibility(entry.window_id, true, true); }
                    detach(m, entry);
                }
            } else if !shell_owns && !baseline.contains(&hwnd) && !rejected.contains(&hwnd) && core_window(hwnd) {
                pending.insert(hwnd);
            }
        }
        if let (Some((lifecycle, ids)), Some(api)) = (contexts, id_api.as_ref()) {
            let snapshot = ids.lock().map(|set| set.iter().copied().collect::<Vec<_>>()).unwrap_or_default();
            for id in snapshot {
                if let Ok((hwnd, context)) = context_hwnd(lifecycle, id, api) {
                    if let Some(entry) = session.entries.get_mut(&hwnd) {
                        if entry.context.is_none() { entry.context = Some(context); entry.context_id = Some(id); }
                    } else if !baseline.contains(&hwnd) && core_window(hwnd) && !rejected.contains(&hwnd) {
                        pending.insert(hwnd);
                        pending_contexts.insert(hwnd, (id, context));
                    }
                }
            }
        } else {
            for hwnd in core_windows() {
                if !baseline.contains(&hwnd) && !session.entries.contains_key(&hwnd) && !rejected.contains(&hwnd) { pending.insert(hwnd); }
            }
        }
        pending.retain(|hwnd| unsafe { IsWindow(*hwnd) != 0 });
        let candidates: Vec<Hwnd> = pending.iter().copied().collect();
        for app in candidates {
            if session.entries.contains_key(&app) { pending.remove(&app); continue; }
            if app_id(app).is_err() { continue; }
            match attach(m, app, shell_owns) {
                Ok(mut entry) => {
                    if let Some((id, context)) = pending_contexts.remove(&app) {
                        entry.context = Some(context);
                        entry.context_id = Some(id);
                    }
                    let id = app_id(app).unwrap_or_default();
                    println!("presenting app {}", String::from_utf16_lossy(&id).trim_end_matches('\0'));
                    if let Err(error) = sync_presentation(&mut entry) {
                        if reported_model_errors.insert(error.clone()) { eprintln!("app presentation: {error}"); }
                    }
                    if let Err(error) = sync_model(&window_model, &mut entry) {
                        if reported_model_errors.insert(error.clone()) { eprintln!("app model: {error}"); }
                    }
                    if let Err(error) = sync_importance(&mut entry) {
                        if reported_model_errors.insert(error.clone()) { eprintln!("app importance: {error}"); }
                    }
                    if let Err(error) = sync_title(&mut entry) { eprintln!("app title: {error}"); }
                    let full_screen = entry.full_screen;
                    session.entries.insert(app, entry);
                    if let Ok(mut apps) = ACTIVE_APPS.lock() { apps.push((app, full_screen)); }
                }
                Err(error) => { eprintln!("app frame: {error}"); rejected.insert(app); }
            }
            pending_contexts.remove(&app);
            pending.remove(&app);
        }
        pending_notices.retain(|(app, _)| unsafe { IsWindow(*app) } != 0);
        let notices = std::mem::take(&mut pending_notices);
        for (app, notice) in notices {
            if let Some(entry) = session.entries.get(&app) {
                if let Err(error) = send_title_notice(entry, notice) { eprintln!("app title notice: {error}"); }
            } else if pending_notices.len() < 32 { pending_notices.push((app, notice)); }
        }
        let queued = unsafe { &*handler }.events.lock().map(|mut events| std::mem::take(&mut *events)).unwrap_or_default();
        for event in queued {
            match event {
                FrameEvent::Position(frame) => {
                    if let Some(entry) = session.entries.values_mut().find(|entry| entry.frame.0 as usize == frame) {
                        let mut rect = Rect { left: 0, top: 0, right: 0, bottom: 0 };
                        if unsafe { GetWindowRect(entry.hwnd, &mut rect) } != 0 {
                            let position = unsafe { &*(entry.position.0 as *mut Position) };
                            if let Ok(mut current) = position.rect.lock() { *current = rect; }
                        }
                        if let Err(error) = sync_model(&window_model, entry) {
                            if reported_model_errors.insert(error.clone()) { eprintln!("app model: {error}"); }
                        }
                    }
                }
                FrameEvent::Command(frame, command) => {
                    if let Some(entry) = session.entries.values().find(|entry| entry.frame.0 as usize == frame) {
                        if command == CMD_CLOSE && !closing.contains_key(&entry.app) && !terminating.contains_key(&entry.app) {
                            match request_close(&model, entry.app) {
                                Ok(operation) => { closing.insert(entry.app, (operation, Instant::now())); }
                                Err(error) => { eprintln!("app close: {error}"); }
                            }
                        }
                        else if command == CMD_MINIMIZE { unsafe { ShowWindow(entry.hwnd, SW_SHOWMINIMIZED); } }
                        else if command == CMD_MAXIMIZE { unsafe { ShowWindow(entry.hwnd, SW_SHOWMAXIMIZED); } }
                        else if command == CMD_RESTORE { unsafe { ShowWindow(entry.hwnd, SW_SHOWNORMAL); } }
                    }
                }
                FrameEvent::Chrome(_) => {}
            }
        }
        let mut agreed = Vec::new();
        let finished: Vec<Hwnd> = closing.iter().filter_map(|(&app, (operation, started))| match close_result(operation) {
            Ok(None) if started.elapsed() < Duration::from_secs(10) => None,
            Ok(None) => {
                if let Some(entry) = session.entries.get(&app) {
                    let question: Vec<u16> = tr!("This app is not responding to Close. End it?").encode_utf16().chain(Some(0)).collect();
                    let caption: Vec<u16> = "Rusty Shell\0".encode_utf16().collect();
                    let answer = unsafe { MessageBoxW(entry.hwnd, question.as_ptr(), caption.as_ptr(),
                        MB_YESNO_ICONWARNING_DEFAULT_NO) };
                    if answer == IDYES {
                        let result = contexts.map(|(manager, _)| manager).ok_or_else(|| "lifecycle manager is unavailable".to_string())
                            .and_then(|manager| entry.context_id.ok_or_else(|| "missing window context ID".to_string())
                                .and_then(|id| terminate_activity_host(manager, id)));
                        match result {
                            Ok(operation) => { terminating.insert(app, operation); }
                            Err(error) => eprintln!("app terminate: {error}"),
                        }
                    }
                }
                Some(app)
            }
            Ok(Some(cancelled)) => {
                // it agreed: the shell ends it, as it doesn't by itself
                if !cancelled { agreed.push(app); }
                Some(app)
            }
            Err(error) => { eprintln!("app close: {error}"); Some(app) }
        }).collect();
        for app in finished { closing.remove(&app); }
        for app in agreed {
            if unsafe { IsWindow(app) } == 0 { continue; }
            let Some(entry) = session.entries.get(&app) else { continue; };
            let result = contexts.map(|(manager, _)| manager).ok_or_else(|| "lifecycle manager is unavailable".to_string())
                .and_then(|manager| entry.context_id.ok_or_else(|| "missing window context ID".to_string())
                    .and_then(|id| terminate_activity_host(manager, id)));
            match result {
                Ok(operation) => { terminating.insert(app, operation); }
                Err(error) => eprintln!("app terminate: {error}"),
            }
        }
        let ended: Vec<Hwnd> = terminating.iter().filter_map(|(&app, operation)| match close_result(operation) {
            Ok(None) => None,
            Ok(Some(success)) => {
                if !success { eprintln!("HAM declined termination for app {app:#x}"); }
                Some(app)
            }
            Err(error) => { eprintln!("app terminate: {error}"); Some(app) }
        }).collect();
        for app in ended { terminating.remove(&app); }
        if last_trace.elapsed() >= Duration::from_secs(1) {
            last_trace = Instant::now();
            for entry in session.entries.values() {
                crate::trace(|| {
                    let (mut frozen, mut cloak) = (9u32, 9u32);
                    unsafe {
                        DwmGetWindowAttribute(entry.app, DWMWA_FREEZE_REPRESENTATION, (&mut frozen as *mut u32).cast(), 4);
                        DwmGetWindowAttribute(entry.app, DWMWA_CLOAKED, (&mut cloak as *mut u32).cast(), 4);
                    }
                    let model = crate::appmodel::presentation(entry.window_id)
                        .map(|p| format!("view {} presenter {} bounds {},{} {}x{}", p.app_view_mode, p.presenter, p.bounds.x, p.bounds.y, p.bounds.width, p.bounds.height));
                    format!("app splash={} frozen={frozen} cloak={cloak} wait={}/{} context={} states={:?} importance={:?} model={model:?}", entry.splash,
                        entry.wait_layout, entry.wait_unfreeze, entry.context.is_some(),
                        entry.context.as_ref().map(|c| crate::appmodel::states(c.0)), entry.last_importance)
                });
            }
        }
        for entry in session.entries.values_mut() {
            if let Err(error) = update_splash(entry) {
                if reported_model_errors.insert(error.clone()) { eprintln!("app frame: {error}"); }
            }
            if let Err(error) = sync_presentation(entry) {
                if reported_model_errors.insert(error.clone()) { eprintln!("app presentation: {error}"); }
            }
            if let Err(error) = sync_model(&window_model, entry) {
                if reported_model_errors.insert(error.clone()) { eprintln!("app model: {error}"); }
            }
            if let Err(error) = sync_importance(entry) {
                if reported_model_errors.insert(error.clone()) { eprintln!("app importance: {error}"); }
            }
            if let Err(error) = sync_title(entry) {
                if reported_model_errors.insert(error.clone()) { eprintln!("app title: {error}"); }
            }
        }
        // without apps there is nothing to follow: look less often
        let wait = if session.entries.is_empty() && pending.is_empty() { 120 } else { 50 };
        thread::sleep(Duration::from_millis(wait).min(until.saturating_duration_since(Instant::now())));
    }
    for entry in session.entries.values() {
        if !entry.desktop_shown {
            let visible = unsafe { IsWindowVisible(entry.hwnd) } != 0 && unsafe { IsIconic(entry.hwnd) } == 0;
            if let Err(error) = window_model.desktop_visibility(entry.window_id, true, visible) {
                eprintln!("desktop visibility: {error}");
            }
        }
        if entry.resizing {
            if let Err(error) = window_model.resizing(entry.window_id, false) { eprintln!("app model: {error}"); }
        }
    }
    drop(session);
    if let Ok(mut apps) = ACTIVE_APPS.lock() { apps.clear(); }
    if let Ok(mut requests) = SIZE_REQUESTS.lock() { requests.clear(); }
    if let Ok(mut notices) = TITLE_NOTICES.lock() { notices.clear(); }
    println!("frame host now reports {} frames", frame_count(&manager)?);
    drop(subscription);
    drop(handler_guard);
    Ok(())
}

struct FrameEventSubscription { manager: *mut FrameManager, cookie: u32 }
impl Drop for FrameEventSubscription {
    fn drop(&mut self) {
        unsafe {
            let vt = (*self.manager).vt;
            let hr = ((*vt).unregister_for_frame_events)(self.manager, self.cookie);
            if hr < 0 { eprintln!("UnregisterForFrameEvents: {hr:#010x}"); }
        }
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        println!("Windows build {}", build()?);
        let frames = windows();
        println!("{} ApplicationFrameWindow windows", frames.len());
        for hwnd in frames { println!("{}", describe(hwnd)); }
        return Ok(());
    }
    if args.len() == 3 && args[0] == "serve" && args[1] == "--seconds" {
        let n = args[2].parse::<u64>().map_err(|_| "--seconds must be an integer".to_string())?;
        if n == 0 || n > 120 { return Err("--seconds must be 1..120".into()); }
        return serve(n, false, None);
    }
    Err("usage: rusty-shell appviews [serve --seconds 1..120]".into())
}

pub(crate) fn run_with_shell(seconds: u64, manager: *mut c_void, contexts: &Arc<Mutex<HashSet<i32>>>) -> Result<(), String> {
    serve(seconds, true, Some((manager, contexts)))
}
pub(crate) fn count_frames() -> usize { windows().len() }
