//! Windows clipboard history picker. Windows owns the records; only previews live here.
#![allow(dead_code)]

use crate::{gfx, quick};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

type H = *mut c_void;
const CLASS: &str = "Windows.ApplicationModel.DataTransfer.Clipboard";
const WM_APP_OPEN: u32 = 0x8001;
const WM_APP_REFRESH: u32 = 0x8002;
const WM_APP_DESTROY: u32 = 0x8003;
const WM_APP_PASTE: u32 = 0x8004;
const WM_NCCREATE: u32 = 0x0081;
const WM_PAINT: u32 = 0x000f;
const WM_DESTROY: u32 = 2;
const WM_CLOSE: u32 = 0x0010;
const WM_KEYDOWN: u32 = 0x0100;
const WM_CHAR: u32 = 0x0102;
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_RBUTTONDOWN: u32 = 0x0204;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSEWHEEL: u32 = 0x020a;
const WM_ACTIVATE: u32 = 6;
const WM_WTSSESSION_CHANGE: u32 = 0x02b1;
const WTS_SESSION_LOCK: usize = 0x7;
const GWLP_USERDATA: i32 = -21;
const SW_SHOW: i32 = 5;
const SW_HIDE: i32 = 0;
const ROW: i32 = 64;
const HEADER: i32 = 100;
const WIDTH: i32 = 430;
const HEIGHT: i32 = 500;
const IID_ASYNC_INFO: Guid = guid(0x36, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_STATICS2: Guid = guid(0xd2ac1b6a, 0xd29f, 0x554b, [0xb3, 0x03, 0xf0, 0x45, 0x23, 0x45, 0xfe, 0x02]);
const IID_EVENT: Guid = guid(0xdf4aac23, 0x4002, 0x5d4c, [0xa2, 0x37, 0x25, 0x26, 0xe3, 0x44, 0x97, 0x8d]);
const IID_EVENT_ENABLED: Guid = guid(0xc50898f6, 0xc536, 0x5f47, [0x85, 0x83, 0x8b, 0x2c, 0x24, 0x38, 0xa1, 0x3b]);
const IID_DONE_HISTORY: Guid = guid(0x841da82d, 0xa32c, 0x5997, [0x84, 0x50, 0xf5, 0x4a, 0xf1, 0xd5, 0x47, 0x7e]);
const IID_DONE_STRING: Guid = guid(0xb79a741f, 0x7fb5, 0x50ae, [0x9e, 0x99, 0x91, 0x12, 0x01, 0xec, 0x3d, 0x41]);
const IID_DONE_STREAM_REF: Guid = guid(0x3d203732, 0xded7, 0x5d32, [0x87, 0xe6, 0xc1, 0x79, 0x78, 0x1f, 0x79, 0x1f]);
const IID_DONE_STORAGE: Guid = guid(0x51436e75, 0xace1, 0x5a68, [0xb2, 0x60, 0xf8, 0x43, 0xb8, 0x46, 0xf0, 0xdb]);
const IID_DONE_STREAM: Guid = guid(0x3dddecf4, 0x1d39, 0x58e8, [0x83, 0xb1, 0xdb, 0xed, 0x54, 0x1c, 0x7f, 0x35]);
const IID_UNKNOWN: Guid = guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_AGILE: Guid = guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const IID_STREAM: Guid = guid(0xc, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const CLSID_WIC: Guid = guid(0xcacaf262, 0x9370, 0x4615, [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a]);
const IID_WIC: Guid = guid(0xec5ec8a9, 0xc395, 0x4314, [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70]);
const IID_WIC_TRANSFORM: Guid = guid(0x3b16811b, 0x6a43, 0x4ec9, [0xb7, 0x13, 0x3d, 0x5a, 0x0c, 0x13, 0xb9, 0x40]);
const WIC_PBGRA: Guid = guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x10]);
static PICKER: AtomicIsize = AtomicIsize::new(0);
static LAST_PASTE: AtomicU32 = AtomicU32::new(3);
static START_LOCK: Mutex<()> = Mutex::new(());
static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();
static WINDOW_LOCK: Mutex<()> = Mutex::new(());
static OPENING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HOOK_ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> Guid {
    Guid(a, b, c, d)
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}
#[repr(C)]
struct Paint {
    dc: isize,
    erase: i32,
    rect: Rect,
    restore: i32,
    inc: i32,
    reserved: [u8; 32],
}
#[repr(C)]
struct Create {
    params: H,
    instance: isize,
    menu: isize,
    parent: isize,
    cy: i32,
    cx: i32,
    y: i32,
    x: i32,
    style: i32,
    name: *const u16,
    class: *const u16,
    ex: u32,
}
#[repr(C)]
struct Msg {
    hwnd: isize,
    message: u32,
    wp: usize,
    lp: isize,
    time: u32,
    pt: Point,
    private: u32,
}
#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: Rect,
    work: Rect,
    flags: u32,
}
#[repr(C)]
struct GuiThreadInfo {
    size: u32,
    flags: u32,
    active: isize,
    focus: isize,
    capture: isize,
    menu: isize,
    move_size: isize,
    caret: isize,
    rect: Rect,
}
#[repr(C)]
struct BitmapInfo {
    header: BitmapHeader,
    colors: [u32; 3],
}
#[repr(C)]
struct BitmapHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bits: u16,
    compression: u32,
    size_image: u32,
    xppm: i32,
    yppm: i32,
    used: u32,
    important: u32,
}
#[repr(C)]
struct Input {
    kind: u32,
    data: KeyInput,
    pad: [u8; 8],
}
#[repr(C)]
struct KeyInput {
    vk: u16,
    scan: u16,
    flags: u32,
    time: u32,
    extra: usize,
}

#[repr(C)]
struct UnknownVt {
    qi: unsafe extern "system" fn(H, *const Guid, *mut H) -> i32,
    add: unsafe extern "system" fn(H) -> u32,
    release: unsafe extern "system" fn(H) -> u32,
}
#[repr(C)]
struct StaticsVt {
    base: [usize; 6],
    history: unsafe extern "system" fn(H, *mut H) -> i32,
    clear: unsafe extern "system" fn(H, *mut u8) -> i32,
    delete: unsafe extern "system" fn(H, H, *mut u8) -> i32,
    set: unsafe extern "system" fn(H, H, *mut i32) -> i32,
    enabled: unsafe extern "system" fn(H, *mut u8) -> i32,
    rest: [usize; 2],
    add_history: unsafe extern "system" fn(H, H, *mut i64) -> i32,
    remove_history: unsafe extern "system" fn(H, i64) -> i32,
    roaming: [usize; 2],
    add_enabled: unsafe extern "system" fn(H, H, *mut i64) -> i32,
    remove_enabled: unsafe extern "system" fn(H, i64) -> i32,
}
#[repr(C)]
struct AsyncVt {
    base: [usize; 6],
    completed: unsafe extern "system" fn(H, H) -> i32,
    get_completed: usize,
    result: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)]
struct AsyncInfoVt {
    base: [usize; 7],
    status: unsafe extern "system" fn(H, *mut i32) -> i32,
}
#[repr(C)]
struct ResultVt {
    base: [usize; 6],
    status: unsafe extern "system" fn(H, *mut i32) -> i32,
    items: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)]
struct VectorVt {
    base: [usize; 6],
    at: unsafe extern "system" fn(H, u32, *mut H) -> i32,
    size: unsafe extern "system" fn(H, *mut u32) -> i32,
}
#[repr(C)]
struct ItemVt {
    base: [usize; 6],
    id: unsafe extern "system" fn(H, *mut H) -> i32,
    timestamp: unsafe extern "system" fn(H, *mut i64) -> i32,
    content: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)]
struct ContentVt {
    base: [usize; 10],
    contains: unsafe extern "system" fn(H, H, *mut u8) -> i32,
    data: usize,
    text: unsafe extern "system" fn(H, *mut H) -> i32,
    custom_text: usize,
    uri: usize,
    html: unsafe extern "system" fn(H, *mut H) -> i32,
    resource_map: usize,
    rtf: usize,
    bitmap: unsafe extern "system" fn(H, *mut H) -> i32,
    files: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)]
struct EventVt {
    qi: unsafe extern "system" fn(H, *const Guid, *mut H) -> i32,
    add: unsafe extern "system" fn(H) -> u32,
    release: unsafe extern "system" fn(H) -> u32,
    invoke: unsafe extern "system" fn(H, H, H) -> i32,
}
#[repr(C)]
struct EventSink {
    vt: *const EventVt,
    refs: AtomicU32,
    engine: Arc<Engine>,
    enabled_event: bool,
}
static EVENT_VT: EventVt = EventVt {
    qi: event_qi,
    add: event_add,
    release: event_release,
    invoke: event_invoke,
};
#[repr(C)]
struct DoneSink {
    vt: *const EventVt,
    refs: AtomicU32,
    iid: Guid,
    event: isize,
}
impl Drop for DoneSink {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.event);
        }
    }
}
static DONE_VT: EventVt = EventVt {
    qi: done_qi,
    add: done_add,
    release: done_release,
    invoke: done_invoke,
};
#[repr(C)]
struct StorageItemVt {
    base: [usize; 11],
    name: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)]
struct StreamRefVt {
    base: [usize; 6],
    open: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)]
struct WicFactoryVt {
    base: [usize; 4],
    decoder_stream: unsafe extern "system" fn(H, H, *const Guid, u32, *mut H) -> i32,
    other: [usize; 5],
    converter: unsafe extern "system" fn(H, *mut H) -> i32,
    scaler: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)]
struct WicDecoderVt {
    base: [usize; 13],
    frame: unsafe extern "system" fn(H, u32, *mut H) -> i32,
}
#[repr(C)]
struct WicSourceVt {
    base: [usize; 3],
    size: unsafe extern "system" fn(H, *mut u32, *mut u32) -> i32,
    other: [usize; 3],
    pixels: unsafe extern "system" fn(H, *const Rect, u32, u32, *mut u8) -> i32,
}
#[repr(C)]
struct WicConverterVt {
    base: WicSourceVt,
    initialize: unsafe extern "system" fn(H, H, *const Guid, u32, H, f64, u32) -> i32,
}
#[repr(C)]
struct WicScalerVt {
    base: WicSourceVt,
    initialize: unsafe extern "system" fn(H, H, u32, u32, u32) -> i32,
}
#[repr(C)]
struct WicTransformVt {
    base: [usize; 3],
    pixels: unsafe extern "system" fn(H, *const Rect, u32, u32, *mut Guid, u32, u32, u32, *mut u8) -> i32,
    closest_size: unsafe extern "system" fn(H, *mut u32, *mut u32) -> i32,
    closest_format: unsafe extern "system" fn(H, *mut Guid) -> i32,
    supports: usize,
}

struct Com(H);
impl Com {
    unsafe fn vt<T>(&self) -> *const T {
        *(self.0 as *const *const T)
    }
    unsafe fn query(&self, iid: &Guid) -> Option<Self> {
        let mut p = null_mut();
        let vt = self.vt::<UnknownVt>();
        if ((*vt).qi)(self.0, iid, &mut p) < 0 || p.is_null() {
            None
        } else {
            Some(Self(p))
        }
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe {
            let vt = self.vt::<UnknownVt>();
            ((*vt).release)(self.0);
        }
    }
}

unsafe extern "system" fn event_qi(this: H, iid: *const Guid, out: *mut H) -> i32 {
    if out.is_null() || iid.is_null() {
        return 0x80004003u32 as i32;
    }
    *out = null_mut();
    if *iid == IID_UNKNOWN || *iid == IID_EVENT || *iid == IID_EVENT_ENABLED || *iid == IID_AGILE {
        *out = this;
        event_add(this);
        0
    } else {
        0x80004002u32 as i32
    }
}
unsafe extern "system" fn event_add(this: H) -> u32 {
    (*(this as *const EventSink)).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn event_release(this: H) -> u32 {
    let b = &*(this as *const EventSink);
    let n = b.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut EventSink));
    }
    n
}
unsafe extern "system" fn event_invoke(this: H, _: H, _: H) -> i32 {
    std::panic::catch_unwind(|| unsafe { event_invoke_inner(this) }).unwrap_or(0x80004005u32 as i32)
}
unsafe fn event_invoke_inner(this: H) -> i32 {
    let b = &*(this as *const EventSink);
    if b.enabled_event {
        let _ = b.engine.paused.compare_exchange(0, 3, Ordering::AcqRel, Ordering::Relaxed);
        b.engine.forget();
    }
    let _ = b.engine.tx.send(Command::Refresh);
    0
}
unsafe extern "system" fn done_qi(this: H, iid: *const Guid, out: *mut H) -> i32 {
    if out.is_null() || iid.is_null() {
        return 0x80004003u32 as i32;
    }
    *out = null_mut();
    let b = &*(this as *const DoneSink);
    if *iid == IID_UNKNOWN || *iid == b.iid || *iid == IID_AGILE {
        *out = this;
        done_add(this);
        0
    } else {
        0x80004002u32 as i32
    }
}
unsafe extern "system" fn done_add(this: H) -> u32 {
    let b = &*(this as *const DoneSink);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn done_release(this: H) -> u32 {
    let b = &*(this as *const DoneSink);
    let n = b.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        drop(Box::from_raw(this as *mut DoneSink));
    }
    n
}
unsafe extern "system" fn done_invoke(this: H, _: H, _: H) -> i32 {
    std::panic::catch_unwind(|| unsafe { done_invoke_inner(this) }).unwrap_or(0x80004005u32 as i32)
}
unsafe fn done_invoke_inner(this: H) -> i32 {
    let b = &*(this as *const DoneSink);
    SetEvent(b.event);
    0
}

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(name: H, iid: *const Guid, out: *mut H) -> i32;
    fn WindowsCreateString(chars: *const u16, len: u32, out: *mut H) -> i32;
    fn WindowsDeleteString(s: H) -> i32;
    fn WindowsGetStringRawBuffer(s: H, len: *mut u32) -> *const u16;
    fn CoCreateInstance(clsid: *const Guid, outer: H, ctx: u32, iid: *const Guid, out: *mut H) -> i32;
}
#[link(name = "shcore", kind = "raw-dylib")]
extern "system" {
    fn CreateStreamOverRandomAccessStream(ras: H, iid: *const Guid, out: *mut H) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn CreateEventW(attributes: H, manual: i32, initial: i32, name: *const u16) -> isize;
    fn SetEvent(event: isize) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn Sleep(ms: u32);
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: H,
    ) -> isize;
    fn MsgWaitForMultipleObjects(count: u32, handles: *const c_void, all: i32, ms: u32, mask: u32) -> u32;
    fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
    fn DefWindowProcW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
    fn PostQuitMessage(code: i32);
    fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
    fn GetForegroundWindow() -> isize;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn IsWindow(hwnd: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn ClientToScreen(hwnd: isize, point: *mut Point) -> i32;
    fn MonitorFromPoint(point: Point, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    fn BeginPaint(hwnd: isize, paint: *mut Paint) -> isize;
    fn EndPaint(hwnd: isize, paint: *const Paint) -> i32;
    fn ValidateRect(hwnd: isize, rect: *const Rect) -> i32;
    fn InvalidateRect(hwnd: isize, rect: *const Rect, erase: i32) -> i32;
    fn FillRect(dc: isize, rect: *const Rect, brush: isize) -> i32;
    fn DrawTextW(dc: isize, text: *const u16, len: i32, rect: *mut Rect, flags: u32) -> i32;
    fn SendInput(count: u32, inputs: *const Input, size: i32) -> u32;
    fn GetAsyncKeyState(vk: i32) -> i16;
}
#[link(name = "wtsapi32", kind = "raw-dylib")]
extern "system" {
    fn WTSRegisterSessionNotification(hwnd: isize, flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: isize) -> i32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateFontW(
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: i32,
        italic: u32,
        underline: u32,
        strike: u32,
        charset: u32,
        precision: u32,
        clip: u32,
        quality: u32,
        pitch: u32,
        face: *const u16,
    ) -> isize;
    fn CreateSolidBrush(color: u32) -> isize;
    fn DeleteObject(obj: isize) -> i32;
    fn SetBkMode(dc: isize, mode: i32) -> i32;
    fn SetTextColor(dc: isize, color: u32) -> u32;
    fn CreateCompatibleDC(dc: isize) -> isize;
    fn DeleteDC(dc: isize) -> i32;
    fn SelectObject(dc: isize, obj: isize) -> isize;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn ShellExecuteW(hwnd: isize, operation: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
fn hstring(s: &str) -> Option<H> {
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut h = null_mut();
    (unsafe { WindowsCreateString(w.as_ptr(), w.len() as u32, &mut h) } >= 0).then_some(h)
}
fn take_string(h: H) -> String {
    if h.is_null() {
        return String::new();
    }
    let mut n = 0;
    let p = unsafe { WindowsGetStringRawBuffer(h, &mut n) };
    let s = if p.is_null() {
        String::new()
    } else {
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n as usize) })
    };
    unsafe {
        WindowsDeleteString(h);
    }
    s
}
fn factory() -> Result<Com, String> {
    let name = hstring(CLASS).ok_or("Cannot make clipboard class name")?;
    let mut p = null_mut();
    let hr = unsafe { RoGetActivationFactory(name, &IID_STATICS2, &mut p) };
    unsafe {
        WindowsDeleteString(name);
    }
    if hr < 0 || p.is_null() {
        Err(format!("Clipboard activation failed: {hr:#x}"))
    } else {
        Ok(Com(p))
    }
}
/// Waits for the event and lets this thread's messages through: the clipboard class lives in a single-threaded apartment,
/// where calls from outside arrive as messages.
fn wait_pumping(event: isize, ms: u32) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms as u64);
    loop {
        let left = if ms == u32::MAX {
            ms
        } else {
            end.saturating_duration_since(std::time::Instant::now()).as_millis() as u32
        };
        match unsafe { MsgWaitForMultipleObjects(1, &event as *const _ as *const c_void, 0, left, 0x04ff) } {
            0 => return true,
            1 => unsafe {
                let mut msg: Msg = zeroed();
                while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 {
                    DispatchMessageW(&msg);
                }
            },
            _ => return false,
        }
    }
}
fn await_ready(op: &Com, iid: Guid) -> bool {
    let event = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
    if event == 0 {
        return false;
    }
    let sink = Box::into_raw(Box::new(DoneSink {
        vt: &DONE_VT,
        refs: AtomicU32::new(1),
        iid,
        event,
    }));
    let vt = unsafe { op.vt::<AsyncVt>() };
    let hr = unsafe { ((*vt).completed)(op.0, sink.cast()) };
    let ready = hr >= 0 && wait_pumping(event, 3000);
    unsafe {
        done_release(sink.cast());
    }
    if !ready {
        return false;
    }
    let Some(info) = (unsafe { op.query(&IID_ASYNC_INFO) }) else {
        return false;
    };
    let vt = unsafe { info.vt::<AsyncInfoVt>() };
    let mut status = 0;
    unsafe { ((*vt).status)(info.0, &mut status) >= 0 && status == 1 }
}
fn await_result(op: Com, iid: Guid) -> Option<Com> {
    if !await_ready(&op, iid) {
        return None;
    }
    let mut p = null_mut();
    let vt = unsafe { op.vt::<AsyncVt>() };
    if unsafe { ((*vt).result)(op.0, &mut p) } >= 0 && !p.is_null() {
        Some(Com(p))
    } else {
        None
    }
}
fn await_string(op: Com) -> Option<String> {
    if !await_ready(&op, IID_DONE_STRING) {
        return None;
    }
    let mut h = null_mut();
    let vt = unsafe { op.vt::<AsyncVt>() };
    (unsafe { ((*vt).result)(op.0, &mut h) } >= 0).then(|| take_string(h))
}
fn get_async(f: impl FnOnce(*mut H) -> i32, iid: Guid) -> Option<Com> {
    let mut p = null_mut();
    if f(&mut p) < 0 || p.is_null() {
        None
    } else {
        await_result(Com(p), iid)
    }
}
fn get_string(f: impl FnOnce(*mut H) -> i32) -> Option<String> {
    let mut h = null_mut();
    if f(&mut h) < 0 {
        None
    } else {
        Some(take_string(h))
    }
}
fn get_async_string(f: impl FnOnce(*mut H) -> i32) -> Option<String> {
    let mut p = null_mut();
    if f(&mut p) < 0 || p.is_null() {
        None
    } else {
        await_string(Com(p))
    }
}
fn key_for(id: &str) -> u64 {
    let mut key = 0xcbf29ce484222325u64;
    for byte in id.as_bytes() {
        key = (key ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
    }
    key
}
fn entries(statics: &Com, cache: &HashMap<String, Item>) -> (i32, Vec<Entry>) {
    let vt = unsafe { statics.vt::<StaticsVt>() };
    let mut op = null_mut();
    if unsafe { ((*vt).history)(statics.0, &mut op) } < 0 || op.is_null() {
        return (-1, vec![]);
    }
    let Some(result) = await_result(Com(op), IID_DONE_HISTORY) else {
        return (-1, vec![]);
    };
    let rv = unsafe { result.vt::<ResultVt>() };
    let mut status = -1;
    if unsafe { ((*rv).status)(result.0, &mut status) } < 0 || status != 0 {
        return (status, vec![]);
    }
    let mut list = null_mut();
    if unsafe { ((*rv).items)(result.0, &mut list) } < 0 || list.is_null() {
        return (-1, vec![]);
    }
    let list = Com(list);
    let vv = unsafe { list.vt::<VectorVt>() };
    let mut len = 0;
    if unsafe { ((*vv).size)(list.0, &mut len) } < 0 {
        return (-1, vec![]);
    }
    let mut rows = Vec::new();
    for i in 0..len.min(100) {
        let mut p = null_mut();
        if unsafe { ((*vv).at)(list.0, i, &mut p) } < 0 || p.is_null() {
            continue;
        }
        let item = Com(p);
        let iv = unsafe { item.vt::<ItemVt>() };
        let id = get_string(|out| unsafe { ((*iv).id)(item.0, out) }).unwrap_or_default();
        let mut timestamp = 0;
        unsafe {
            ((*iv).timestamp)(item.0, &mut timestamp);
        }
        let preview = if let Some(old) = cache.get(&id) {
            old.clone()
        } else {
            let mut content = null_mut();
            if unsafe { ((*iv).content)(item.0, &mut content) } < 0 || content.is_null() {
                continue;
            }
            let content = Com(content);
            let (kind, text) = preview_text(&content);
            Item {
                key: key_for(&id),
                kind,
                text: text.chars().take(300).collect(),
                picture: None,
                time: timestamp,
                pinned: false,
            }
        };
        rows.push(Entry { item, id, preview });
    }
    (0, rows)
}
#[derive(Clone)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub pixels: Arc<Vec<u8>>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Html,
    Files,
    Picture,
    Other,
}
#[derive(Clone)]
pub struct Item {
    pub key: u64,
    pub kind: Kind,
    pub text: String,
    pub picture: Option<Picture>,
    pub time: i64,
    pub pinned: bool,
}
struct Entry {
    item: Com,
    id: String,
    preview: Item,
}
fn preview_text(content: &Com) -> (Kind, String) {
    let vt = unsafe { content.vt::<ContentVt>() };
    for (format, kind) in [("Text", 0), ("HTML Format", 1), ("Shell IDList Array", 2), ("Bitmap", 3)] {
        let Some(f) = hstring(format) else {
            continue;
        };
        let mut has = 0;
        let hr = unsafe { ((*vt).contains)(content.0, f, &mut has) };
        unsafe {
            WindowsDeleteString(f);
        }
        if hr < 0 || has == 0 {
            continue;
        }
        match kind {
            0 => {
                if let Some(text) = get_async_string(|out| unsafe { ((*vt).text)(content.0, out) }) {
                    return (Kind::Text, text);
                }
            }
            1 => {
                if let Some(text) = get_async_string(|out| unsafe { ((*vt).html)(content.0, out) }) {
                    return (Kind::Html, plain_html(&text));
                }
            }
            2 => {
                if let Some(list) = get_async(|out| unsafe { ((*vt).files)(content.0, out) }, IID_DONE_STORAGE) {
                    let vv = unsafe { list.vt::<VectorVt>() };
                    let mut n = 0;
                    if unsafe { ((*vv).size)(list.0, &mut n) } >= 0 {
                        let mut names = Vec::new();
                        for i in 0..n.min(5) {
                            let mut p = null_mut();
                            if unsafe { ((*vv).at)(list.0, i, &mut p) } >= 0 && !p.is_null() {
                                let obj = Com(p);
                                let vt = unsafe { obj.vt::<StorageItemVt>() };
                                if let Some(name) = get_string(|out| unsafe { ((*vt).name)(obj.0, out) }) {
                                    names.push(name);
                                }
                            }
                        }
                        return (Kind::Files, tf!("Files: {0}", names.join(", ") + if n > 5 { "…" } else { "" }));
                    }
                }
            }
            _ => return (Kind::Picture, tr!("Picture").into()),
        }
    }
    (Kind::Other, tr!("Other clipboard content").into())
}
fn plain_html(html: &str) -> String {
    let html = if let Some(start) = html.find("<!--StartFragment-->") {
        let tail = &html[start + "<!--StartFragment-->".len()..];
        tail.split("<!--EndFragment-->").next().unwrap_or(tail)
    } else {
        html
    };
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c {
            '<' => tag = true,
            '>' => {
                tag = false;
                out.push(' ');
            }
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn plain_content(entry: &Entry) -> Option<String> {
    let iv = unsafe { entry.item.vt::<ItemVt>() };
    let mut p = null_mut();
    if unsafe { ((*iv).content)(entry.item.0, &mut p) } < 0 || p.is_null() {
        return None;
    }
    let content = Com(p);
    let vt = unsafe { content.vt::<ContentVt>() };
    match entry.preview.kind {
        Kind::Text => get_async_string(|out| unsafe { ((*vt).text)(content.0, out) }),
        Kind::Html => get_async_string(|out| unsafe { ((*vt).html)(content.0, out) }).map(|s| plain_html(&s)),
        _ => None,
    }
}
fn set_plain_text(text: &str) -> bool {
    let utf16: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let h = crate::sys::GlobalAlloc(crate::sys::GMEM_MOVEABLE, utf16.len() * 2);
        if h == 0 {
            return false;
        }
        let p = crate::sys::GlobalLock(h) as *mut u16;
        if p.is_null() {
            crate::sys::GlobalFree(h);
            return false;
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), p, utf16.len());
        crate::sys::GlobalUnlock(h);
        if crate::sys::OpenClipboard(0) == 0 {
            crate::sys::GlobalFree(h);
            return false;
        }
        let ok = crate::sys::EmptyClipboard() != 0 && crate::sys::SetClipboardData(crate::sys::CF_UNICODETEXT, h) != 0;
        crate::sys::CloseClipboard();
        if !ok {
            crate::sys::GlobalFree(h);
        }
        ok
    }
}
fn picture(reference: &Com) -> Option<Picture> {
    let mut p = null_mut();
    let rv = unsafe { reference.vt::<StreamRefVt>() };
    let ras = get_async(|out| unsafe { ((*rv).open)(reference.0, out) }, IID_DONE_STREAM)?;
    if unsafe { CreateStreamOverRandomAccessStream(ras.0, &IID_STREAM, &mut p) } < 0 || p.is_null() {
        return None;
    }
    let stream = Com(p);
    let mut f = null_mut();
    if unsafe { CoCreateInstance(&CLSID_WIC, null_mut(), 1, &IID_WIC, &mut f) } < 0 || f.is_null() {
        return None;
    }
    let factory = Com(f);
    let fv = unsafe { factory.vt::<WicFactoryVt>() };
    let mut dec = null_mut();
    if unsafe { ((*fv).decoder_stream)(factory.0, stream.0, null(), 1, &mut dec) } < 0 || dec.is_null() {
        return None;
    }
    let dec = Com(dec);
    let dv = unsafe { dec.vt::<WicDecoderVt>() };
    let mut frame = null_mut();
    if unsafe { ((*dv).frame)(dec.0, 0, &mut frame) } < 0 || frame.is_null() {
        return None;
    }
    let frame = Com(frame);
    let mut conv = null_mut();
    let fv_source = unsafe { frame.vt::<WicSourceVt>() };
    let mut source_w = 0;
    let mut source_h = 0;
    if unsafe { ((*fv_source).size)(frame.0, &mut source_w, &mut source_h) } < 0 || source_w == 0 || source_h == 0 {
        return None;
    }
    let scale = (56.0 / source_w.max(source_h) as f64).min(1.0);
    let wanted_w = (source_w as f64 * scale).round().max(1.0) as u32;
    let wanted_h = (source_h as f64 * scale).round().max(1.0) as u32;
    if let Some(transform) = unsafe { frame.query(&IID_WIC_TRANSFORM) } {
        let tv = unsafe { transform.vt::<WicTransformVt>() };
        let mut w = wanted_w;
        let mut h = wanted_h;
        let mut format = WIC_PBGRA;
        let closest = unsafe { ((*tv).closest_size)(transform.0, &mut w, &mut h) } >= 0;
        let aspect_error = (i128::from(w) * i128::from(source_h) - i128::from(h) * i128::from(source_w)).abs();
        if closest
            && w > 0
            && h > 0
            && w <= 56
            && h <= 56
            && aspect_error <= i128::from(source_w.max(source_h))
            && unsafe { ((*tv).closest_format)(transform.0, &mut format) } >= 0
            && format == WIC_PBGRA
        {
            let mut bytes = vec![0u8; (w * h * 4) as usize];
            if unsafe {
                ((*tv).pixels)(
                    transform.0,
                    null(),
                    w,
                    h,
                    &mut format,
                    0,
                    w * 4,
                    bytes.len() as u32,
                    bytes.as_mut_ptr(),
                )
            } >= 0
            {
                return Some(Picture {
                    w,
                    h,
                    pixels: Arc::new(bytes),
                });
            }
        }
    }
    if unsafe { ((*fv).converter)(factory.0, &mut conv) } < 0 || conv.is_null() {
        return None;
    }
    let conv = Com(conv);
    let cv = unsafe { conv.vt::<WicConverterVt>() };
    if unsafe { ((*cv).initialize)(conv.0, frame.0, &WIC_PBGRA, 0, null_mut(), 0.0, 0) } < 0 {
        return None;
    }
    let mut w = 0;
    let mut h = 0;
    if unsafe { ((*cv).base.size)(conv.0, &mut w, &mut h) } < 0 || w == 0 || h == 0 {
        return None;
    }
    let scale = (56.0 / w.max(h) as f64).min(1.0);
    let pw = (w as f64 * scale).round().max(1.0) as u32;
    let ph = (h as f64 * scale).round().max(1.0) as u32;
    let mut scaler = null_mut();
    if unsafe { ((*fv).scaler)(factory.0, &mut scaler) } < 0 || scaler.is_null() {
        return None;
    }
    let scaler = Com(scaler);
    let sv = unsafe { scaler.vt::<WicScalerVt>() };
    if unsafe { ((*sv).initialize)(scaler.0, conv.0, pw, ph, 3) } < 0 {
        return None;
    }
    let mut bytes = vec![0u8; (pw * ph * 4) as usize];
    if unsafe { ((*sv).base.pixels)(scaler.0, null(), pw * 4, bytes.len() as u32, bytes.as_mut_ptr()) } < 0 {
        return None;
    }
    Some(Picture {
        w: pw,
        h: ph,
        pixels: Arc::new(bytes),
    })
}

struct Snapshot {
    rows: Vec<Item>,
    status: i32,
    enabled: bool,
}
struct Engine {
    state: Mutex<Snapshot>,
    tx: mpsc::Sender<Command>,
    listener: Mutex<Option<fn()>>,
    paused: AtomicU32,
}
enum Command {
    Refresh,
    Picture(usize, u64),
    Choose(u64, bool),
    Remove(u64),
    Pin(u64),
    Clear,
    Lock,
    Unlock,
    Stop,
}
impl Engine {
    fn publish(&self, rows: &[Entry], status: i32, enabled: bool) {
        if let Ok(mut state) = self.state.lock() {
            if self.paused.load(Ordering::Acquire) != 0 {
                return;
            }
            state.rows = rows.iter().map(|entry| entry.preview.clone()).collect();
            state.status = status;
            state.enabled = enabled;
        }
        let hwnd = PICKER.load(Ordering::Acquire);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_APP_REFRESH, 0, 0);
            }
        }
        let callback = self.listener.lock().ok().and_then(|listener| *listener);
        if let Some(f) = callback {
            let _ = std::panic::catch_unwind(f);
        }
    }
    fn forget(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.rows.clear();
            state.enabled = false;
        }
        let hwnd = PICKER.load(Ordering::Acquire);
        if hwnd != 0 {
            unsafe {
                PostMessageW(hwnd, WM_APP_REFRESH, 0, 0);
            }
        }
        let callback = self.listener.lock().ok().and_then(|listener| *listener);
        if let Some(f) = callback {
            let _ = std::panic::catch_unwind(f);
        }
    }
}
fn worker(engine: Arc<Engine>, outside: mpsc::Receiver<Command>, ready: mpsc::Sender<Result<(), String>>) {
    // Windows refuses to make the class in a multithreaded apartment (RO_E_UNSUPPORTED_FROM_MTA).
    let hr = unsafe { RoInitialize(0) };
    if hr < 0 {
        let _ = ready.send(Err(format!("RoInitialize: {hr:#x}")));
        return;
    }
    let statics = match factory() {
        Ok(s) => s,
        Err(e) => {
            let _ = ready.send(Err(e));
            unsafe {
                RoUninitialize();
            }
            return;
        }
    };
    let history_sink = Box::into_raw(Box::new(EventSink {
        vt: &EVENT_VT,
        refs: AtomicU32::new(1),
        engine: engine.clone(),
        enabled_event: false,
    }));
    let enabled_sink = Box::into_raw(Box::new(EventSink {
        vt: &EVENT_VT,
        refs: AtomicU32::new(1),
        engine: engine.clone(),
        enabled_event: true,
    }));
    let vt = unsafe { statics.vt::<StaticsVt>() };
    let mut history_token = 0;
    let mut enabled_token = 0;
    let history_registered = unsafe { ((*vt).add_history)(statics.0, history_sink.cast(), &mut history_token) } >= 0;
    let enabled_registered = unsafe { ((*vt).add_enabled)(statics.0, enabled_sink.cast(), &mut enabled_token) } >= 0;
    let _ = ready.send(Ok(()));
    let mut rows: Vec<Entry> = Vec::new();
    let mut cache: HashMap<String, Item> = HashMap::new();
    let mut attempted_pictures: HashSet<String> = HashSet::new();
    let mut pins: HashSet<String> = HashSet::new();
    let mut generation = 0u64;
    let mut locked = false;
    let _ = engine.tx.send(Command::Refresh);
    // The commands come through a thread that wakes this one, which can't block on the channel and take messages too.
    let wake = unsafe { CreateEventW(null_mut(), 0, 0, null()) };
    let (inner, rx) = mpsc::channel();
    let bridge = std::thread::spawn(move || {
        while let Ok(cmd) = outside.recv() {
            let stop = matches!(cmd, Command::Stop);
            let sent = inner.send(cmd).is_ok();
            unsafe {
                SetEvent(wake);
            }
            if !sent || stop {
                break;
            }
        }
    });
    loop {
        let cmd = match rx.try_recv() {
            Ok(cmd) => cmd,
            Err(mpsc::TryRecvError::Empty) => {
                if wait_pumping(wake, u32::MAX) {
                    continue;
                } else {
                    break;
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => break,
        };
        match cmd {
            Command::Refresh => {
                if locked {
                    continue;
                }
                generation = generation.wrapping_add(1);
                let mut enabled = 0;
                let hr = unsafe { ((*vt).enabled)(statics.0, &mut enabled) };
                let _ = engine.paused.compare_exchange(3, 0, Ordering::AcqRel, Ordering::Relaxed);
                if hr < 0 || enabled == 0 {
                    rows.clear();
                    cache.clear();
                    attempted_pictures.clear();
                    engine.publish(&rows, if hr < 0 { -1 } else { 2 }, false);
                    continue;
                }
                let (status, next) = entries(&statics, &cache);
                rows = next;
                pins.retain(|id| rows.iter().any(|e| &e.id == id));
                for row in &mut rows {
                    row.preview.pinned = pins.contains(&row.id);
                }
                rows.sort_by_key(|e| !e.preview.pinned);
                cache = rows.iter().map(|e| (e.id.clone(), e.preview.clone())).collect();
                attempted_pictures.retain(|id| cache.contains_key(id));
                engine.publish(&rows, status, true);
                let _ = engine.tx.send(Command::Picture(0, generation));
            }
            Command::Picture(i, stamp) => {
                if stamp != generation || locked || i >= rows.len() {
                    continue;
                }
                if rows[i].preview.kind == Kind::Picture && rows[i].preview.picture.is_none() && !attempted_pictures.contains(&rows[i].id) {
                    attempted_pictures.insert(rows[i].id.clone());
                    let entry = &rows[i];
                    let iv = unsafe { entry.item.vt::<ItemVt>() };
                    let mut content = null_mut();
                    if unsafe { ((*iv).content)(entry.item.0, &mut content) } >= 0 && !content.is_null() {
                        let content = Com(content);
                        let cv = unsafe { content.vt::<ContentVt>() };
                        if let Some(reference) = get_async(|out| unsafe { ((*cv).bitmap)(content.0, out) }, IID_DONE_STREAM_REF) {
                            rows[i].preview.picture = picture(&reference);
                            cache.insert(rows[i].id.clone(), rows[i].preview.clone());
                            engine.publish(&rows, 0, true);
                        }
                    }
                }
                let _ = engine.tx.send(Command::Picture(i + 1, stamp));
            }
            Command::Choose(key, plain) => {
                let mut result = 3;
                if let Some(entry) = rows.iter().find(|e| e.preview.key == key) {
                    let mut status = 3;
                    let hr = unsafe { ((*vt).set)(statics.0, entry.item.0, &mut status) };
                    if hr >= 0 {
                        result = status;
                    }
                    if result == 0 && plain && matches!(entry.preview.kind, Kind::Text | Kind::Html) {
                        result = if plain_content(entry).is_some_and(|text| set_plain_text(&text)) {
                            0
                        } else {
                            3
                        };
                    }
                }
                let hwnd = PICKER.load(Ordering::Acquire);
                if hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd, WM_APP_PASTE, result as usize, key as isize);
                    }
                }
                if result != 0 {
                    let _ = engine.tx.send(Command::Refresh);
                }
            }
            Command::Remove(key) => {
                if let Some(entry) = rows.iter().find(|e| e.preview.key == key) {
                    pins.remove(&entry.id);
                    let mut ok = 0;
                    unsafe {
                        ((*vt).delete)(statics.0, entry.item.0, &mut ok);
                    }
                }
                let _ = engine.tx.send(Command::Refresh);
            }
            Command::Pin(key) => {
                if let Some(entry) = rows.iter().find(|e| e.preview.key == key) {
                    if !pins.insert(entry.id.clone()) {
                        pins.remove(&entry.id);
                    }
                }
                let _ = engine.tx.send(Command::Refresh);
            }
            Command::Clear => {
                if pins.is_empty() {
                    let mut ok = 0;
                    unsafe {
                        ((*vt).clear)(statics.0, &mut ok);
                    }
                } else {
                    for entry in &rows {
                        if !pins.contains(&entry.id) {
                            let mut ok = 0;
                            unsafe {
                                ((*vt).delete)(statics.0, entry.item.0, &mut ok);
                            }
                        }
                    }
                }
                rows.clear();
                cache.clear();
                attempted_pictures.clear();
                if !locked {
                    engine.paused.store(0, Ordering::Release);
                    engine.publish(&rows, 0, true);
                }
                let _ = engine.tx.send(Command::Refresh);
            }
            Command::Lock => {
                locked = true;
                generation = generation.wrapping_add(1);
                rows.clear();
                cache.clear();
                attempted_pictures.clear();
                engine.publish(&rows, 0, false);
            }
            Command::Unlock => {
                locked = false;
                engine.paused.store(0, Ordering::Release);
                let _ = engine.tx.send(Command::Refresh);
            }
            Command::Stop => break,
        }
    }
    let _ = engine.tx.send(Command::Stop);
    let _ = bridge.join();
    unsafe {
        CloseHandle(wake);
    }
    if history_registered {
        unsafe {
            ((*vt).remove_history)(statics.0, history_token);
        }
    }
    if enabled_registered {
        unsafe {
            ((*vt).remove_enabled)(statics.0, enabled_token);
        }
    }
    unsafe {
        event_release(history_sink.cast());
        event_release(enabled_sink.cast());
        RoUninitialize();
    }
}
pub fn items() -> Vec<Item> {
    ENGINE
        .get()
        .and_then(|engine| engine.state.lock().ok().map(|s| s.rows.clone()))
        .unwrap_or_default()
}
pub fn enabled() -> bool {
    ENGINE
        .get()
        .and_then(|engine| engine.state.lock().ok().map(|s| s.enabled))
        .unwrap_or(false)
}
pub fn set_listener(listener: fn()) {
    if let Some(engine) = ENGINE.get() {
        if let Ok(mut slot) = engine.listener.lock() {
            *slot = Some(listener);
        }
    }
}
pub fn choose(key: u64, plain: bool) -> bool {
    ENGINE
        .get()
        .is_some_and(|engine| engine.tx.send(Command::Choose(key, plain)).is_ok())
}
pub fn remove(key: u64) -> bool {
    ENGINE.get().is_some_and(|engine| engine.tx.send(Command::Remove(key)).is_ok())
}
pub fn pin(key: u64) -> bool {
    ENGINE.get().is_some_and(|engine| engine.tx.send(Command::Pin(key)).is_ok())
}
pub fn clear() -> bool {
    ENGINE.get().is_some_and(|engine| {
        engine.paused.store(2, Ordering::Release);
        engine.forget();
        engine.tx.send(Command::Clear).is_ok()
    })
}
pub fn session_locked() {
    if let Some(engine) = ENGINE.get() {
        engine.paused.store(1, Ordering::Release);
        engine.forget();
        let _ = engine.tx.send(Command::Lock);
    }
}
pub fn shutdown() {
    let hwnd = PICKER.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe {
            PostMessageW(hwnd, WM_APP_DESTROY, 0, 0);
        }
    }
    if let Some(engine) = ENGINE.get() {
        let _ = engine.tx.send(Command::Stop);
    }
}
pub fn last_paste_result() -> u32 {
    LAST_PASTE.load(Ordering::Acquire)
}

struct State {
    rows: Vec<Item>,
    status: i32,
    selected: usize,
    scroll: usize,
    target: isize,
    standalone: bool,
    visible: bool,
    pending: Option<u64>,
    query: String,
    search_active: bool,
    dpi: u32,
    notice: bool,
    bb: gfx::BackBuf,
    /// When it came up and where it goes: it fades in and rises into its place.
    born: std::time::Instant,
    at: Point,
}
impl State {
    fn s(&self, n: i32) -> i32 {
        gfx::sc(n, self.dpi)
    }
    fn shown(&self) -> Vec<usize> {
        let q = self.query.to_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, r)| q.is_empty() || r.text.to_lowercase().contains(&q))
            .map(|(i, _)| i)
            .collect()
    }
    fn selected_row(&self) -> Option<&Item> {
        self.shown().get(self.selected).and_then(|&i| self.rows.get(i))
    }
    fn refresh(&mut self, hwnd: isize) {
        if let Some(engine) = ENGINE.get() {
            if let Ok(state) = engine.state.lock() {
                self.status = state.status;
                self.rows = state.rows.clone();
            }
        }
        self.selected = self.selected.min(self.shown().len().saturating_sub(1));
        self.scroll = self.scroll.min(self.shown().len().saturating_sub(1));
        unsafe {
            InvalidateRect(hwnd, null(), 1);
        }
    }
    fn hide(&mut self, hwnd: isize) {
        self.visible = false;
        let standalone = self.standalone;
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
        if standalone {
            unsafe {
                PostMessageW(hwnd, WM_APP_DESTROY, 0, 0);
            }
        }
    }
    fn paste(&mut self, plain: bool) {
        let Some(key) = self.selected_row().map(|e| e.key) else {
            return;
        };
        self.pending = Some(key);
        LAST_PASTE.store(3, Ordering::Release);
        if !choose(key, plain) {
            self.pending = None;
        }
    }
    fn paste_ready(&mut self, hwnd: isize, key: u64, status: u32) {
        if self.pending != Some(key) {
            return;
        }
        self.pending = None;
        if status != 0 {
            LAST_PASTE.store(3, Ordering::Release);
            self.refresh(hwnd);
            return;
        }
        let target = self.target;
        self.hide(hwnd);
        if target == 0 || unsafe { IsWindow(target) } == 0 || unsafe { SetForegroundWindow(target) } == 0 {
            LAST_PASTE.store(2, Ordering::Release);
            clipboard_only();
            return;
        }
        let mut focused = false;
        let target_thread = unsafe { GetWindowThreadProcessId(target, null_mut()) };
        if unsafe { GetForegroundWindow() } == target && target_thread != 0 {
            let mut info: GuiThreadInfo = unsafe { zeroed() };
            info.size = size_of::<GuiThreadInfo>() as u32;
            if unsafe { crate::sys::GetGUIThreadInfo(target_thread, &mut info as *mut _ as *mut c_void) } != 0
                && info.focus != 0
                && unsafe { GetWindowThreadProcessId(info.focus, null_mut()) } == target_thread
            {
                focused = true;
            }
        }
        if !focused || unsafe { IsWindow(target) } == 0 {
            LAST_PASTE.store(2, Ordering::Release);
            clipboard_only();
            return;
        }
        let mut keys = Vec::new();
        // A harmless masked key prevents a released Win key from opening Start.
        keys.push(key_input(0xe8, 0));
        keys.push(key_input(0xe8, 2));
        for vk in [0x5b, 0x5c, 0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5] {
            let extended = matches!(vk, 0x5b | 0x5c | 0xa3 | 0xa5);
            if unsafe { GetAsyncKeyState(vk) } < 0 {
                keys.push(key_input(vk as u16, 2 | u32::from(extended)));
            }
        }
        for (vk, flags) in [(0x11, 0), (0x56, 0), (0x56, 2), (0x11, 2)] {
            keys.push(key_input(vk, flags));
        }
        let sent = unsafe { SendInput(keys.len() as u32, keys.as_ptr(), size_of::<Input>() as i32) };
        let ok = sent == keys.len() as u32;
        LAST_PASTE.store(if ok { 1 } else { 2 }, Ordering::Release);
        if !ok {
            clipboard_only();
        }
    }
    fn delete(&mut self) {
        if let Some(entry) = self.selected_row() {
            remove(entry.key);
        }
    }
    fn pin(&mut self) {
        if let Some(entry) = self.selected_row() {
            pin(entry.key);
        }
    }
}
fn clipboard_only() {
    crate::util::message_box(
        0,
        tr!("The item is on the clipboard. A window running as administrator may block automatic paste; press Ctrl+V there."),
        tr!("Clipboard history"),
        crate::sys::MB_ICONINFORMATION,
    );
}
fn key_input(vk: u16, flags: u32) -> Input {
    Input {
        kind: 1,
        data: KeyInput {
            vk,
            scan: 0,
            flags,
            time: 0,
            extra: 0xB5E11,
        },
        pad: [0; 8],
    }
}
unsafe extern "system" fn wndproc(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
    std::panic::catch_unwind(|| unsafe { wndproc_inner(hwnd, msg, wp, lp) })
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}
unsafe fn wndproc_inner(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_NCCREATE {
        let create = &*(lp as *const Create);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.params as isize);
        return 1;
    }
    if msg == WM_APP_DESTROY {
        DestroyWindow(hwnd);
        return 0;
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut RefCell<State>;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if msg == WM_DESTROY {
        PICKER.compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Relaxed).ok();
        WTSUnRegisterSessionNotification(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(p));
        PostQuitMessage(0);
        return 0;
    }
    let cell = &*p;
    let Ok(mut s) = cell.try_borrow_mut() else {
        if msg == WM_PAINT {
            let mut ps: Paint = zeroed();
            if BeginPaint(hwnd, &mut ps) != 0 {
                EndPaint(hwnd, &ps);
            } else {
                ValidateRect(hwnd, null());
            }
            PostMessageW(hwnd, WM_APP_REFRESH, 0, 0);
            return 0;
        }
        if msg == WM_ACTIVATE && (wp & 0xffff) == 0 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_APP_OPEN => {
            if s.visible {
                s.hide(hwnd);
                return 0;
            }
            s.target = if lp == 0 { GetForegroundWindow() } else { lp };
            let mut pos = Point { x: 80, y: 80 };
            GetCursorPos(&mut pos);
            let thread = GetWindowThreadProcessId(s.target, null_mut());
            let mut info: GuiThreadInfo = zeroed();
            info.size = size_of::<GuiThreadInfo>() as u32;
            if thread != 0 && crate::sys::GetGUIThreadInfo(thread, &mut info as *mut _ as *mut c_void) != 0 && info.caret != 0 {
                pos = Point {
                    x: info.rect.left,
                    y: info.rect.bottom,
                };
                ClientToScreen(info.caret, &mut pos);
            }
            let mon = if s.target != 0 {
                let mut r: crate::sys::RECT = zeroed();
                crate::sys::GetWindowRect(s.target, &mut r);
                MonitorFromPoint(
                    Point {
                        x: (r.left + r.right) / 2,
                        y: (r.top + r.bottom) / 2,
                    },
                    2,
                )
            } else {
                MonitorFromPoint(pos, 2)
            };
            s.dpi = crate::taskbar::monitor_dpi(mon);
            let width = s.s(WIDTH);
            let height = s.s(HEIGHT);
            let mut mi: MonitorInfo = zeroed();
            mi.size = size_of::<MonitorInfo>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                pos.x = pos.x.clamp(mi.work.left, (mi.work.right - width).max(mi.work.left));
                pos.y = pos.y.clamp(mi.work.top, (mi.work.bottom - height).max(mi.work.top));
            }
            s.visible = true;
            s.query.clear();
            s.search_active = false;
            s.selected = 0;
            s.scroll = 0;
            s.notice = false;
            s.refresh(hwnd);
            s.at = pos;
            s.born = std::time::Instant::now();
            let moves = crate::util::animations();
            crate::sys::SetLayeredWindowAttributes(hwnd, 0, if moves { 0 } else { 255 }, 2);
            SetWindowPos(hwnd, -1, pos.x, pos.y + if moves { s.s(12) } else { 0 }, width, height, 0x0010);
            if moves {
                crate::sys::SetTimer(hwnd, 1, 15, null());
            }
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            if let Some(engine) = ENGINE.get() {
                let _ = engine.tx.send(Command::Refresh);
            }
            0
        }
        crate::sys::WM_TIMER => {
            let part = (s.born.elapsed().as_millis() as f32 / 160.0).min(1.0);
            let left = (1.0 - part).powi(3);
            crate::sys::SetLayeredWindowAttributes(hwnd, 0, (255.0 * (1.0 - left)) as u8, 2);
            let y = s.at.y + (s.s(12) as f32 * left).round() as i32;
            SetWindowPos(hwnd, 0, s.at.x, y, 0, 0, 0x0001 | 0x0004 | 0x0010);
            if part >= 1.0 {
                crate::sys::KillTimer(hwnd, 1);
            }
            0
        }
        WM_APP_REFRESH => {
            if s.visible {
                s.refresh(hwnd);
            }
            0
        }
        WM_APP_PASTE => {
            s.paste_ready(hwnd, lp as u64, wp as u32);
            0
        }
        WM_WTSSESSION_CHANGE => {
            if wp == WTS_SESSION_LOCK {
                s.rows.clear();
                s.hide(hwnd);
                session_locked();
            } else if wp == 0x8 {
                if let Some(engine) = ENGINE.get() {
                    let _ = engine.tx.send(Command::Unlock);
                }
            }
            0
        }
        WM_KEYDOWN => {
            match wp as u32 {
                0x1b => {
                    s.hide(hwnd);
                    return 0;
                }
                0x0d => {
                    s.paste(GetAsyncKeyState(0x10) < 0);
                    return 0;
                }
                0x2e => s.delete(),
                0x46 if GetAsyncKeyState(0x11) < 0 => {
                    s.search_active = true;
                    return 0;
                }
                0x26 => s.selected = s.selected.saturating_sub(1),
                0x28 => s.selected = (s.selected + 1).min(s.shown().len().saturating_sub(1)),
                0x24 => s.selected = 0,
                0x23 => s.selected = s.shown().len().saturating_sub(1),
                _ => {}
            }
            if s.selected < s.scroll {
                s.scroll = s.selected;
            }
            if s.selected >= s.scroll + 6 {
                s.scroll = s.selected.saturating_sub(5);
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_CHAR => {
            match wp as u32 {
                8 => {
                    s.query.pop();
                    s.selected = 0;
                    s.scroll = 0;
                }
                0x70 | 0x50 if !s.search_active && s.query.is_empty() => s.pin(),
                n if n >= 32 && n != 127 => {
                    if let Some(c) = char::from_u32(n) {
                        s.search_active = true;
                        s.query.push(c);
                        s.selected = 0;
                        s.scroll = 0;
                    }
                }
                _ => {}
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            if delta > 0 {
                s.scroll = s.scroll.saturating_sub(1);
            } else {
                s.scroll = (s.scroll + 1).min(s.shown().len().saturating_sub(1));
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEMOVE => {
            let y = ((lp as u32 >> 16) as i16) as i32;
            if y >= s.s(HEADER) {
                let index = s.scroll + ((y - s.s(HEADER)) / s.s(ROW)) as usize;
                if index < s.shown().len() && index != s.selected {
                    s.selected = index;
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp as u16) as i32;
            let y = ((lp as u32 >> 16) as i16) as i32;
            if y >= s.s(52) && y < s.s(88) {
                s.search_active = true;
                return 0;
            }
            if y < s.s(48) && x > s.s(WIDTH - 112) {
                if s.status == 2 {
                    std::thread::spawn(|| {
                        let _ = crate::util::reg_put(
                            crate::sys::HKEY_CURRENT_USER,
                            "Software\\Microsoft\\Clipboard",
                            "EnableClipboardHistory",
                            crate::sys::REG_DWORD,
                            &1u32.to_le_bytes(),
                        );
                        if let Some(engine) = ENGINE.get() {
                            let _ = engine.tx.send(Command::Refresh);
                        }
                    });
                } else {
                    clear();
                }
            } else if y >= s.s(HEADER) {
                let index = s.scroll + ((y - s.s(HEADER)) / s.s(ROW)) as usize;
                if index < s.shown().len() {
                    s.selected = index;
                    if x > s.s(WIDTH - 76) {
                        if y - s.s(HEADER + ((index - s.scroll) as i32) * ROW) < s.s(30) {
                            s.pin();
                        } else {
                            s.delete();
                        }
                    } else {
                        s.paste(GetAsyncKeyState(0x10) < 0);
                    }
                }
            }
            0
        }
        WM_RBUTTONDOWN => {
            let x = (lp as u16) as i32;
            let y = ((lp as u32 >> 16) as i16) as i32;
            if y >= s.s(HEADER) {
                let index = s.scroll + ((y - s.s(HEADER)) / s.s(ROW)) as usize;
                if index < s.shown().len() {
                    s.selected = index;
                    let menu = crate::sys::CreatePopupMenu();
                    if menu != 0 {
                        if s.selected_row().is_some_and(|r| matches!(r.kind, Kind::Text | Kind::Html)) {
                            crate::sys::AppendMenuW(menu, 0, 1, wide(tr!("Paste as plain text")).as_ptr());
                        }
                        crate::sys::AppendMenuW(
                            menu,
                            0,
                            2,
                            wide(if s.selected_row().is_some_and(|r| r.pinned) {
                                tr!("Unpin")
                            } else {
                                tr!("Pin")
                            })
                            .as_ptr(),
                        );
                        crate::sys::AppendMenuW(menu, 0, 3, wide(tr!("Delete")).as_ptr());
                        let mut pt = Point { x, y };
                        ClientToScreen(hwnd, &mut pt);
                        let choice = crate::sys::TrackPopupMenuEx(menu, crate::sys::TPM_RETURNCMD, pt.x, pt.y, hwnd, null());
                        crate::sys::DestroyMenu(menu);
                        match choice {
                            1 => s.paste(true),
                            2 => s.pin(),
                            3 => s.delete(),
                            _ => {}
                        }
                    }
                }
            }
            0
        }
        WM_ACTIVATE if (wp & 0xffff) == 0 => {
            s.hide(hwnd);
            0
        }
        WM_CLOSE => {
            s.hide(hwnd);
            0
        }
        WM_PAINT => {
            let mut bb = std::mem::replace(&mut s.bb, gfx::BackBuf::plain());
            gfx::paint(hwnd, &mut bb, |dc, _| draw_panel(dc, &s));
            s.bb = bb;
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe fn draw_panel(dc: isize, s: &State) {
    let t = gfx::theme();
    let pal = quick::pal(&t);
    let fonts = gfx::Fonts::new(s.dpi);
    let w = s.s(WIDTH);
    let h = s.s(HEIGHT);
    let sc = |n| s.s(n);
    gfx::fill(dc, &gfx::rc(0, 0, w, h), t.bg);
    gfx::fill(dc, &gfx::rc(0, 0, w, h), pal.card);
    gfx::label(
        dc,
        tr!("Clipboard history"),
        &gfx::rc(sc(16), sc(10), sc(290), sc(42)),
        t.text,
        fonts.title,
    );
    let action = if s.status == 2 { tr!("Turn on") } else { tr!("Clear all") };
    gfx::round_fill(dc, &gfx::rc(w - sc(112), sc(9), w - sc(12), sc(41)), sc(6), pal.button);
    gfx::label(dc, action, &gfx::rc(w - sc(106), sc(9), w - sc(15), sc(41)), t.text, fonts.ui);
    gfx::round_fill(dc, &gfx::rc(sc(12), sc(52), w - sc(12), sc(88)), sc(6), t.input);
    gfx::round_frame(dc, &gfx::rc(sc(12), sc(52), w - sc(12), sc(88)), sc(6), t.border);
    let query = if s.query.is_empty() {
        tr!("Search clipboard history").to_string()
    } else {
        s.query.clone()
    };
    let query_w: Vec<u16> = query.encode_utf16().collect();
    gfx::text_w(
        dc,
        &query_w,
        &gfx::rc(sc(24), sc(52), w - sc(24), sc(88)),
        if s.query.is_empty() { t.dim } else { t.text },
        fonts.ui,
        crate::sys::DT_SINGLELINE | crate::sys::DT_VCENTER | crate::sys::DT_END_ELLIPSIS,
    );
    let shown = s.shown();
    if s.status != 0 || shown.is_empty() {
        let msg = match s.status {
            1 => tr!("Clipboard access denied"),
            2 => tr!("Clipboard history is off"),
            -1 => tr!("Clipboard history is unavailable on this PC"),
            _ => tr!("Nothing in clipboard history"),
        };
        gfx::label(dc, msg, &gfx::rc(sc(18), sc(130), w - sc(18), sc(190)), t.dim, fonts.ui);
    }
    for (i, &index) in shown.iter().enumerate().skip(s.scroll).take(6) {
        let row = &s.rows[index];
        let y = sc(HEADER + ((i - s.scroll) as i32) * ROW);
        let card = gfx::rc(sc(8), y, w - sc(8), y + sc(ROW - 4));
        gfx::round_fill(dc, &card, sc(7), if i == s.selected { pal.tile_hover } else { pal.tile });
        gfx::round_frame(dc, &card, sc(7), pal.tile_border);
        let left = if let Some(pic) = &row.picture {
            let mut info: crate::sys::BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<crate::sys::BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = pic.w as i32;
            info.bmiHeader.biHeight = -(pic.h as i32);
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = null_mut();
            let bitmap = crate::sys::CreateDIBSection(0, &info, 0, &mut bits, 0, 0);
            if bitmap != 0 && !bits.is_null() {
                std::ptr::copy_nonoverlapping(pic.pixels.as_ptr(), bits.cast::<u8>(), pic.pixels.len());
                let mem = CreateCompatibleDC(dc);
                if mem != 0 {
                    let old = SelectObject(mem, bitmap);
                    crate::sys::AlphaBlend(
                        dc,
                        sc(14),
                        y + sc(5),
                        sc(50),
                        sc(50),
                        mem,
                        0,
                        0,
                        pic.w as i32,
                        pic.h as i32,
                        crate::sys::BLENDFUNCTION {
                            BlendOp: 0,
                            BlendFlags: 0,
                            SourceConstantAlpha: 255,
                            AlphaFormat: 1,
                        },
                    );
                    SelectObject(mem, old);
                    DeleteDC(mem);
                }
                DeleteObject(bitmap);
            }
            76
        } else {
            18
        };
        let content = row.text.replace('\r', " ");
        let chars: Vec<u16> = content.encode_utf16().collect();
        gfx::text_w(
            dc,
            &chars,
            &gfx::rc(sc(left), y + sc(7), w - sc(78), y + sc(ROW - 6)),
            t.text,
            fonts.ui,
            0x10 | 0x20,
        );
        gfx::label(
            dc,
            if row.pinned { tr!("Unpin") } else { tr!("Pin") },
            &gfx::rc(w - sc(74), y + sc(4), w - sc(8), y + sc(28)),
            t.dim,
            fonts.small,
        );
        gfx::label(
            dc,
            tr!("Delete"),
            &gfx::rc(w - sc(74), y + sc(28), w - sc(8), y + sc(55)),
            t.dim,
            fonts.small,
        );
    }
    if s.notice {
        gfx::label(
            dc,
            tr!("The item is on the clipboard. A window running as administrator may block automatic paste; press Ctrl+V there."),
            &gfx::rc(sc(12), h - sc(42), w - sc(12), h - sc(8)),
            t.text,
            fonts.small,
        );
    }
}

fn window_thread(target: isize, standalone: bool, ready: Option<mpsc::Sender<Result<isize, String>>>) -> Result<(), String> {
    let class = wide("RustyShellClipboardHistory");
    let instance = unsafe { GetModuleHandleW(null()) };
    let cls = crate::sys::WNDCLASSEXW {
        cbSize: size_of::<crate::sys::WNDCLASSEXW>() as u32,
        style: 0,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance,
        hIcon: 0,
        hCursor: unsafe { crate::sys::LoadCursorW(0, crate::sys::IDC_ARROW) },
        hbrBackground: 0,
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
        hIconSm: 0,
    };
    unsafe {
        crate::sys::RegisterClassExW(&cls);
    }
    let state = Box::new(RefCell::new(State {
        rows: Vec::new(),
        status: -1,
        selected: 0,
        scroll: 0,
        target: 0,
        standalone,
        visible: false,
        pending: None,
        query: String::new(),
        search_active: false,
        dpi: 96,
        notice: false,
        bb: gfx::BackBuf::plain(),
        born: std::time::Instant::now(),
        at: Point { x: 0, y: 0 },
    }));
    let p = Box::into_raw(state);
    let hwnd = unsafe {
        CreateWindowExW(
            0x80 | 0x8 | 0x80000, // (layered, to fade in)
            class.as_ptr(),
            class.as_ptr(),
            0x80000000,
            0,
            0,
            WIDTH,
            HEIGHT,
            0,
            0,
            instance,
            p.cast(),
        )
    };
    if hwnd == 0 {
        unsafe {
            drop(Box::from_raw(p));
        }
        return Err("CreateWindowExW failed".into());
    }
    if unsafe { WTSRegisterSessionNotification(hwnd, 0) } == 0 {
        session_locked();
        if let Some(tx) = ready {
            let _ = tx.send(Err("Session lock notification registration failed".into()));
        }
        unsafe {
            DestroyWindow(hwnd);
        }
        return Err("Session lock notification registration failed".into());
    }
    crate::taskbar::keep_above(hwnd);
    unsafe {
        let (round, line): (u32, u32) = (2, gfx::theme().border);
        crate::sys::DwmSetWindowAttribute(hwnd, crate::sys::DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const u32 as *const c_void, 4);
        crate::sys::DwmSetWindowAttribute(hwnd, 34 /*DWMWA_BORDER_COLOR*/, &line as *const u32 as *const c_void, 4);
    }
    PICKER.store(hwnd, Ordering::Release);
    std::thread::spawn(|| {
        if start_engine().is_ok() {
            let hwnd = PICKER.load(Ordering::Acquire);
            if hwnd != 0 {
                unsafe {
                    PostMessageW(hwnd, WM_APP_REFRESH, 0, 0);
                }
            }
        }
    });
    if let Some(tx) = ready {
        let _ = tx.send(Ok(hwnd));
    }
    if target != 0 {
        unsafe {
            PostMessageW(hwnd, WM_APP_OPEN, 0, target);
        }
    }
    let mut msg: Msg = unsafe { zeroed() };
    while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 {
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if standalone {
        shutdown();
    }
    Ok(())
}

fn start_engine() -> Result<(), String> {
    let _lock = START_LOCK.lock().map_err(|_| "Clipboard engine start lock poisoned".to_string())?;
    if ENGINE.get().is_some() {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    let engine = Arc::new(Engine {
        state: Mutex::new(Snapshot {
            rows: Vec::new(),
            status: -1,
            enabled: false,
        }),
        tx,
        listener: Mutex::new(None),
        paused: AtomicU32::new(0),
    });
    let (ready_tx, ready_rx) = mpsc::channel();
    let worker_engine = engine.clone();
    std::thread::spawn(move || worker(worker_engine, rx, ready_tx));
    ready_rx.recv().map_err(|_| "Clipboard worker stopped".to_string())??;
    ENGINE.set(engine).map_err(|_| "Clipboard engine already started".to_string())?;
    Ok(())
}

fn start_inner() -> Result<(), String> {
    start_engine()?;
    let _lock = WINDOW_LOCK.lock().map_err(|_| "Clipboard window start lock poisoned".to_string())?;
    if PICKER.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = window_thread(0, false, Some(tx));
    });
    rx.recv().map_err(|_| "Clipboard picker thread stopped".to_string())??;
    Ok(())
}
pub fn open(target: isize) {
    if PICKER.load(Ordering::Acquire) == 0 && start_inner().is_err() {
        return;
    }
    let hwnd = PICKER.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe {
            PostMessageW(hwnd, WM_APP_OPEN, 0, target);
        }
    }
}
/// No startup work is needed. The first shortcut starts a dedicated window and STA worker.
pub fn start() {}
pub fn config_changed() {
    HOOK_ENABLED.store(crate::config::snapshot().clip_history, Ordering::Release);
}
pub fn hook_enabled() -> bool {
    HOOK_ENABLED.load(Ordering::Acquire)
}
pub fn toggle(_mon: crate::sys::HMONITOR) {
    if !hook_enabled() {
        return;
    }
    let hwnd = PICKER.load(Ordering::Acquire);
    if hwnd != 0 {
        unsafe {
            PostMessageW(hwnd, WM_APP_OPEN, 0, GetForegroundWindow());
        }
    } else if !OPENING.swap(true, Ordering::AcqRel) {
        let target = unsafe { GetForegroundWindow() };
        std::thread::spawn(move || {
            let _ = window_thread(target, false, None);
            OPENING.store(false, Ordering::Release);
        });
    }
}
/// Development render with invented content; no clipboard or history call is made.
pub fn screenshots(dir: &str) {
    let Ok(cwd) = std::env::current_dir() else { return };
    let rel = std::path::Path::new(dir);
    if rel.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return;
    }
    let path = if rel.is_absolute() { rel.to_path_buf() } else { cwd.join(rel) };
    if !path.starts_with(&cwd) || std::fs::create_dir_all(&path).is_err() {
        return;
    }
    let mut pixels = Vec::new();
    for y in 0..48u8 {
        for x in 0..48u8 {
            pixels.extend_from_slice(&[x.saturating_mul(4), y.saturating_mul(4), 170, 255]);
        }
    }
    let picture = Picture {
        w: 48,
        h: 48,
        pixels: Arc::new(pixels),
    };
    for dark in [true, false] {
        gfx::refresh_theme(Some(dark));
        let state = State {
            rows: vec![
                Item {
                    key: 1,
                    kind: Kind::Text,
                    text: "A short note for tomorrow morning".into(),
                    picture: None,
                    time: 3,
                    pinned: true,
                },
                Item {
                    key: 2,
                    kind: Kind::Html,
                    text: "A sample heading and a paragraph from a web page".into(),
                    picture: None,
                    time: 2,
                    pinned: false,
                },
                Item {
                    key: 3,
                    kind: Kind::Picture,
                    text: tr!("Picture").into(),
                    picture: Some(picture.clone()),
                    time: 1,
                    pinned: false,
                },
            ],
            status: 0,
            selected: 1,
            scroll: 0,
            target: 0,
            standalone: false,
            visible: true,
            pending: None,
            query: String::new(),
            search_active: false,
            dpi: 96,
            notice: false,
            bb: gfx::BackBuf::plain(),
            born: std::time::Instant::now(),
            at: Point { x: 0, y: 0 },
        };
        let name = if dark { "clip-dark.png" } else { "clip-light.png" };
        gfx::draw_to_png(&path.join(name).to_string_lossy(), WIDTH, HEIGHT, |dc, _| unsafe {
            draw_panel(dc, &state);
        });
    }
}
pub fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        let hr = unsafe { RoInitialize(0) };
        if hr < 0 {
            return Err(format!("RoInitialize: {hr:#x}"));
        }
        let result = factory().map(|st| {
            let vt = unsafe { st.vt::<StaticsVt>() };
            let mut enabled = 0;
            let hr = unsafe { ((*vt).enabled)(st.0, &mut enabled) };
            println!(
                "Clipboard history API: {}; enabled: {}",
                if hr < 0 { "unavailable" } else { "present" },
                hr >= 0 && enabled != 0
            );
        });
        unsafe {
            RoUninitialize();
        }
        result
    } else if args.len() == 1 && args[0] == "open" {
        let target = unsafe { GetForegroundWindow() };
        window_thread(target, true, None)
    } else {
        Err("clip [open]".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html_without_reconstructing_tags() {
        assert_eq!(plain_html("<b>Hello</b> <i>world</i>"), "Hello world");
        assert_eq!(
            plain_html("prefix<!--StartFragment--><p>Selected</p><!--EndFragment-->suffix"),
            "Selected"
        );
    }

    #[test]
    fn search_is_case_insensitive_and_keeps_order() {
        let item = |key, text: &str| Item {
            key,
            kind: Kind::Text,
            text: text.into(),
            picture: None,
            time: 0,
            pinned: false,
        };
        let state = State {
            rows: vec![item(1, "First note"), item(2, "Other"), item(3, "last NOTE")],
            status: 0,
            selected: 0,
            scroll: 0,
            target: 0,
            standalone: false,
            visible: false,
            pending: None,
            query: "NOTE".into(),
            search_active: true,
            dpi: 96,
            notice: false,
            bb: gfx::BackBuf::plain(),
            born: std::time::Instant::now(),
            at: Point { x: 0, y: 0 },
        };
        assert_eq!(state.shown(), vec![0, 2]);
    }
}
