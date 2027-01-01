//! Clipboard history picker. textinput.rs calls `pub fn start() -> Result<(), String>` at shell startup
//! and `pub fn open(target: isize)` for Win+V. The picker never prints clipboard contents.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::collections::{HashMap, HashSet};
use std::cell::RefCell;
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
const WM_LBUTTONDOWN: u32 = 0x0201;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSEWHEEL: u32 = 0x020a;
const WM_ACTIVATE: u32 = 6;
const WM_WTSSESSION_CHANGE: u32 = 0x02b1;
const WTS_SESSION_LOCK: usize = 0x7;
const GWLP_USERDATA: i32 = -21;
const SW_SHOW: i32 = 5;
const SW_HIDE: i32 = 0;
const ROW: i32 = 66;
const HEADER: i32 = 48;
const WIDTH: i32 = 430;
const HEIGHT: i32 = 460;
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

#[repr(C)] #[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> Guid { Guid(a, b, c, d) }
#[repr(C)] #[derive(Clone, Copy, Default)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
#[repr(C)] #[derive(Clone, Copy)] struct Point { x: i32, y: i32 }
#[repr(C)] struct Paint { dc: isize, erase: i32, rect: Rect, restore: i32, inc: i32, reserved: [u8; 32] }
#[repr(C)] struct Create {
    params: H, instance: isize, menu: isize, parent: isize, cy: i32, cx: i32, y: i32, x: i32,
    style: i32, name: *const u16, class: *const u16, ex: u32,
}
#[repr(C)] struct WndClass {
    size: u32, style: u32, proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
    cls_extra: i32, wnd_extra: i32,
    instance: isize, icon: isize, cursor: isize, background: isize, menu: *const u16, name: *const u16, small_icon: isize }
#[repr(C)] struct Msg { hwnd: isize, message: u32, wp: usize, lp: isize, time: u32, pt: Point, private: u32 }
#[repr(C)] struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }
#[repr(C)] struct GuiThreadInfo {
    size: u32, flags: u32, active: isize, focus: isize, capture: isize,
    menu: isize, move_size: isize, caret: isize, rect: Rect,
}
#[repr(C)] struct BitmapInfo { header: BitmapHeader, colors: [u32; 3] }
#[repr(C)] struct BitmapHeader { size: u32, width: i32, height: i32, planes: u16, bits: u16, compression: u32, size_image: u32,
    xppm: i32, yppm: i32, used: u32, important: u32 }
#[repr(C)] struct Input { kind: u32, data: KeyInput, pad: [u8; 8] }
#[repr(C)] struct KeyInput { vk: u16, scan: u16, flags: u32, time: u32, extra: usize }

#[repr(C)] struct UnknownVt { qi: unsafe extern "system" fn(H, *const Guid, *mut H) -> i32, add: unsafe extern "system" fn(H) -> u32,
    release: unsafe extern "system" fn(H) -> u32 }
#[repr(C)] struct StaticsVt { base: [usize; 6], history: unsafe extern "system" fn(H, *mut H) -> i32,
    clear: unsafe extern "system" fn(H, *mut u8) -> i32, delete: unsafe extern "system" fn(H, H, *mut u8) -> i32,
    set: unsafe extern "system" fn(H, H, *mut i32) -> i32, enabled: unsafe extern "system" fn(H, *mut u8) -> i32,
    rest: [usize; 2], add_history: unsafe extern "system" fn(H, H, *mut i64) -> i32,
    remove_history: unsafe extern "system" fn(H, i64) -> i32, roaming: [usize; 2],
    add_enabled: unsafe extern "system" fn(H, H, *mut i64) -> i32,
    remove_enabled: unsafe extern "system" fn(H, i64) -> i32 }
#[repr(C)] struct AsyncVt { base: [usize; 6], completed: unsafe extern "system" fn(H, H) -> i32,
    get_completed: usize, result: unsafe extern "system" fn(H, *mut H) -> i32 }
#[repr(C)] struct AsyncInfoVt { base: [usize; 7], status: unsafe extern "system" fn(H, *mut i32) -> i32 }
#[repr(C)] struct ResultVt { base: [usize; 6], status: unsafe extern "system" fn(H, *mut i32) -> i32,
    items: unsafe extern "system" fn(H, *mut H) -> i32 }
#[repr(C)] struct VectorVt { base: [usize; 6], at: unsafe extern "system" fn(H, u32, *mut H) -> i32,
    size: unsafe extern "system" fn(H, *mut u32) -> i32 }
#[repr(C)] struct ItemVt { base: [usize; 6], id: unsafe extern "system" fn(H, *mut H) -> i32,
    timestamp: unsafe extern "system" fn(H, *mut i64) -> i32, content: unsafe extern "system" fn(H, *mut H) -> i32 }
#[repr(C)] struct ContentVt { base: [usize; 10], contains: unsafe extern "system" fn(H, H, *mut u8) -> i32,
    data: usize, text: unsafe extern "system" fn(H, *mut H) -> i32, custom_text: usize, uri: usize,
    html: unsafe extern "system" fn(H, *mut H) -> i32, resource_map: usize, rtf: usize,
    bitmap: unsafe extern "system" fn(H, *mut H) -> i32, files: unsafe extern "system" fn(H, *mut H) -> i32 }
#[repr(C)] struct EventVt { qi: unsafe extern "system" fn(H, *const Guid, *mut H) -> i32,
    add: unsafe extern "system" fn(H) -> u32, release: unsafe extern "system" fn(H) -> u32,
    invoke: unsafe extern "system" fn(H, H, H) -> i32 }
#[repr(C)] struct EventSink { vt: *const EventVt, refs: AtomicU32, engine: Arc<Engine>, enabled_event: bool }
static EVENT_VT: EventVt = EventVt { qi: event_qi, add: event_add, release: event_release, invoke: event_invoke };
#[repr(C)] struct DoneSink { vt: *const EventVt, refs: AtomicU32, iid: Guid, event: isize }
impl Drop for DoneSink { fn drop(&mut self) { unsafe { CloseHandle(self.event); } } }
static DONE_VT: EventVt = EventVt { qi: done_qi, add: done_add, release: done_release, invoke: done_invoke };
#[repr(C)] struct StorageItemVt { base: [usize; 11], name: unsafe extern "system" fn(H, *mut H) -> i32 }
#[repr(C)] struct StreamRefVt { base: [usize; 6], open: unsafe extern "system" fn(H, *mut H) -> i32 }
#[repr(C)] struct WicFactoryVt {
    base: [usize; 4], decoder_stream: unsafe extern "system" fn(H, H, *const Guid, u32, *mut H) -> i32,
    other: [usize; 5], converter: unsafe extern "system" fn(H, *mut H) -> i32,
    scaler: unsafe extern "system" fn(H, *mut H) -> i32,
}
#[repr(C)] struct WicDecoderVt { base: [usize; 13], frame: unsafe extern "system" fn(H, u32, *mut H) -> i32 }
#[repr(C)] struct WicSourceVt {
    base: [usize; 3], size: unsafe extern "system" fn(H, *mut u32, *mut u32) -> i32,
    other: [usize; 3], pixels: unsafe extern "system" fn(H, *const Rect, u32, u32, *mut u8) -> i32,
}
#[repr(C)] struct WicConverterVt {
    base: WicSourceVt, initialize: unsafe extern "system" fn(H, H, *const Guid, u32, H, f64, u32) -> i32,
}
#[repr(C)] struct WicScalerVt { base: WicSourceVt, initialize: unsafe extern "system" fn(H, H, u32, u32, u32) -> i32 }
#[repr(C)] struct WicTransformVt { base: [usize; 3], pixels: unsafe extern "system" fn(H, *const Rect, u32, u32,
    *mut Guid, u32, u32, u32, *mut u8) -> i32,
    closest_size: unsafe extern "system" fn(H, *mut u32, *mut u32) -> i32,
    closest_format: unsafe extern "system" fn(H, *mut Guid) -> i32, supports: usize }

struct Com(H);
impl Com {
    unsafe fn vt<T>(&self) -> *const T { *(self.0 as *const *const T) }
    unsafe fn query(&self, iid: &Guid) -> Option<Self> {
        let mut p = null_mut(); let vt = self.vt::<UnknownVt>();
        if ((*vt).qi)(self.0, iid, &mut p) < 0 || p.is_null() { None } else { Some(Self(p)) }
    }
}
impl Drop for Com { fn drop(&mut self) { unsafe { let vt = self.vt::<UnknownVt>(); ((*vt).release)(self.0); } } }

unsafe extern "system" fn event_qi(this: H, iid: *const Guid, out: *mut H) -> i32 {
    if out.is_null() || iid.is_null() { return 0x80004003u32 as i32; }
    *out = null_mut();
    if *iid == IID_UNKNOWN || *iid == IID_EVENT || *iid == IID_EVENT_ENABLED || *iid == IID_AGILE {
        *out = this; event_add(this); 0
    }
    else { 0x80004002u32 as i32 }
}
unsafe extern "system" fn event_add(this: H) -> u32 { (*(this as *const EventSink)).refs.fetch_add(1, Ordering::Relaxed) + 1 }
unsafe extern "system" fn event_release(this: H) -> u32 {
    let b = &*(this as *const EventSink);
    let n = b.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 { drop(Box::from_raw(this as *mut EventSink)); }
    n
}
unsafe extern "system" fn event_invoke(this: H, _: H, _: H) -> i32 {
    let b = &*(this as *const EventSink);
    if b.enabled_event {
        let _ = b.engine.paused.compare_exchange(0, 3, Ordering::AcqRel, Ordering::Relaxed);
        b.engine.forget();
    }
    let _ = b.engine.tx.send(Command::Refresh); 0
}
unsafe extern "system" fn done_qi(this: H, iid: *const Guid, out: *mut H) -> i32 {
    if out.is_null() || iid.is_null() { return 0x80004003u32 as i32; }
    *out = null_mut();
    let b = &*(this as *const DoneSink);
    if *iid == IID_UNKNOWN || *iid == b.iid || *iid == IID_AGILE { *out = this; done_add(this); 0 }
    else { 0x80004002u32 as i32 }
}
unsafe extern "system" fn done_add(this: H) -> u32 {
    let b = &*(this as *const DoneSink);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn done_release(this: H) -> u32 {
    let b = &*(this as *const DoneSink);
    let n = b.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 { drop(Box::from_raw(this as *mut DoneSink)); }
    n
}
unsafe extern "system" fn done_invoke(this: H, _: H, _: H) -> i32 {
    let b = &*(this as *const DoneSink);
    SetEvent(b.event); 0
}

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> i32; fn RoUninitialize(); fn RoGetActivationFactory(name: H, iid: *const Guid, out: *mut H) -> i32;
    fn WindowsCreateString(chars: *const u16, len: u32, out: *mut H) -> i32;
    fn WindowsDeleteString(s: H) -> i32; fn WindowsGetStringRawBuffer(s: H, len: *mut u32) -> *const u16;
    fn CoCreateInstance(clsid: *const Guid, outer: H, ctx: u32, iid: *const Guid, out: *mut H) -> i32;
}
#[link(name = "shcore", kind = "raw-dylib")]
extern "system" { fn CreateStreamOverRandomAccessStream(ras: H, iid: *const Guid, out: *mut H) -> i32; }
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
    fn RegisterClassExW(cls: *const WndClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
        parent: isize, menu: isize, instance: isize, param: H) -> isize;
    fn MsgWaitForMultipleObjects(count: u32, handles: *const isize, all: i32, ms: u32, mask: u32) -> u32;
    fn PeekMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32, remove: u32) -> i32;
    fn DefWindowProcW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32; fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32; fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostMessageW(hwnd: isize, msg: u32, wp: usize, lp: isize) -> i32;
    fn PostQuitMessage(code: i32); fn SetWindowLongPtrW(hwnd: isize, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: isize, index: i32) -> isize;
    fn GetForegroundWindow() -> isize; fn SetForegroundWindow(hwnd: isize) -> i32;
    fn IsWindow(hwnd: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn GetGUIThreadInfo(thread: u32, info: *mut GuiThreadInfo) -> i32;
    fn ClientToScreen(hwnd: isize, point: *mut Point) -> i32;
    fn MonitorFromPoint(point: Point, flags: u32) -> isize; fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
    fn BeginPaint(hwnd: isize, paint: *mut Paint) -> isize; fn EndPaint(hwnd: isize, paint: *const Paint) -> i32;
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
extern "system" { fn CreateFontW(height: i32, width: i32, escapement: i32, orientation: i32, weight: i32, italic: u32, underline: u32,
        strike: u32, charset: u32, precision: u32, clip: u32, quality: u32, pitch: u32, face: *const u16) -> isize;
    fn CreateSolidBrush(color: u32) -> isize; fn DeleteObject(obj: isize) -> i32;
    fn SetBkMode(dc: isize, mode: i32) -> i32; fn SetTextColor(dc: isize, color: u32) -> u32;
    fn CreateDIBSection(dc: isize, info: *const BitmapInfo, usage: u32, bits: *mut H, section: isize, offset: u32) -> isize;
    fn CreateCompatibleDC(dc: isize) -> isize; fn DeleteDC(dc: isize) -> i32;
    fn SelectObject(dc: isize, obj: isize) -> isize;
}
#[link(name = "msimg32", kind = "raw-dylib")]
extern "system" {
    fn AlphaBlend(dst: isize, x: i32, y: i32, w: i32, h: i32, src: isize, sx: i32, sy: i32,
        sw: i32, sh: i32, blend: u32) -> i32;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" { fn ShellExecuteW(hwnd: isize, operation: *const u16, file: *const u16, params: *const u16,
    dir: *const u16, show: i32) -> isize; }

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }
fn hstring(s: &str) -> Option<H> {
    let w: Vec<u16> = s.encode_utf16().collect(); let mut h = null_mut();
    (unsafe { WindowsCreateString(w.as_ptr(), w.len() as u32, &mut h) } >= 0).then_some(h)
}
fn take_string(h: H) -> String {
    if h.is_null() { return String::new(); }
    let mut n = 0; let p = unsafe { WindowsGetStringRawBuffer(h, &mut n) };
    let s = if p.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n as usize) }) };
    unsafe { WindowsDeleteString(h); } s
}
fn factory() -> Result<Com, String> {
    let name = hstring(CLASS).ok_or("Cannot make clipboard class name")?; let mut p = null_mut();
    let hr = unsafe { RoGetActivationFactory(name, &IID_STATICS2, &mut p) };
    unsafe { WindowsDeleteString(name); }
    if hr < 0 || p.is_null() { Err(format!("Clipboard activation failed: {hr:#x}")) } else { Ok(Com(p)) }
}
/// Waits for the event and lets this thread's messages through: the clipboard class lives in a single-threaded apartment,
/// where calls from outside arrive as messages.
fn wait_pumping(event: isize, ms: u32) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(ms as u64);
    loop {
        let left = if ms == u32::MAX { ms } else { end.saturating_duration_since(std::time::Instant::now()).as_millis() as u32 };
        match unsafe { MsgWaitForMultipleObjects(1, &event, 0, left, 0x04ff) } {
            0 => return true,
            1 => unsafe {
                let mut msg: Msg = zeroed();
                while PeekMessageW(&mut msg, 0, 0, 0, 1) != 0 { DispatchMessageW(&msg); }
            },
            _ => return false,
        }
    }
}
fn await_ready(op: &Com, iid: Guid) -> bool {
    let event = unsafe { CreateEventW(null_mut(), 1, 0, null()) };
    if event == 0 { return false; }
    let sink = Box::into_raw(Box::new(DoneSink { vt: &DONE_VT, refs: AtomicU32::new(1), iid, event }));
    let vt = unsafe { op.vt::<AsyncVt>() };
    let hr = unsafe { ((*vt).completed)(op.0, sink.cast()) };
    let ready = hr >= 0 && wait_pumping(event, 3000);
    unsafe { done_release(sink.cast()); }
    if !ready { return false; }
    let Some(info) = (unsafe { op.query(&IID_ASYNC_INFO) }) else { return false; };
    let vt = unsafe { info.vt::<AsyncInfoVt>() }; let mut status = 0;
    unsafe { ((*vt).status)(info.0, &mut status) >= 0 && status == 1 }
}
fn await_result(op: Com, iid: Guid) -> Option<Com> {
    if !await_ready(&op, iid) { return None; }
    let mut p = null_mut(); let vt = unsafe { op.vt::<AsyncVt>() };
    if unsafe { ((*vt).result)(op.0, &mut p) } >= 0 && !p.is_null() { Some(Com(p)) } else { None }
}
fn await_string(op: Com) -> Option<String> {
    if !await_ready(&op, IID_DONE_STRING) { return None; }
    let mut h = null_mut(); let vt = unsafe { op.vt::<AsyncVt>() };
    (unsafe { ((*vt).result)(op.0, &mut h) } >= 0).then(|| take_string(h))
}
fn get_async(f: impl FnOnce(*mut H) -> i32, iid: Guid) -> Option<Com> {
    let mut p = null_mut(); if f(&mut p) < 0 || p.is_null() { None } else { await_result(Com(p), iid) }
}
fn get_string(f: impl FnOnce(*mut H) -> i32) -> Option<String> {
    let mut h = null_mut(); if f(&mut h) < 0 { None } else { Some(take_string(h)) }
}
fn get_async_string(f: impl FnOnce(*mut H) -> i32) -> Option<String> {
    let mut p = null_mut(); if f(&mut p) < 0 || p.is_null() { None } else { await_string(Com(p)) }
}
fn key_for(id: &str) -> u64 {
    let mut key = 0xcbf29ce484222325u64;
    for byte in id.as_bytes() { key = (key ^ u64::from(*byte)).wrapping_mul(0x100000001b3); }
    key
}
fn entries(statics: &Com, cache: &HashMap<String, Item>) -> (i32, Vec<Entry>) {
    let vt = unsafe { statics.vt::<StaticsVt>() }; let mut op = null_mut();
    if unsafe { ((*vt).history)(statics.0, &mut op) } < 0 || op.is_null() { return (-1, vec![]); }
    let Some(result) = await_result(Com(op), IID_DONE_HISTORY) else { return (-1, vec![]); };
    let rv = unsafe { result.vt::<ResultVt>() }; let mut status = -1;
    if unsafe { ((*rv).status)(result.0, &mut status) } < 0 || status != 0 { return (status, vec![]); }
    let mut list = null_mut();
    if unsafe { ((*rv).items)(result.0, &mut list) } < 0 || list.is_null() { return (-1, vec![]); }
    let list = Com(list); let vv = unsafe { list.vt::<VectorVt>() }; let mut len = 0;
    if unsafe { ((*vv).size)(list.0, &mut len) } < 0 { return (-1, vec![]); }
    let mut rows = Vec::new();
    for i in 0..len.min(100) {
        let mut p = null_mut(); if unsafe { ((*vv).at)(list.0, i, &mut p) } < 0 || p.is_null() { continue; }
        let item = Com(p); let iv = unsafe { item.vt::<ItemVt>() };
        let id = get_string(|out| unsafe { ((*iv).id)(item.0, out) }).unwrap_or_default();
        let mut timestamp = 0; unsafe { ((*iv).timestamp)(item.0, &mut timestamp); }
        let preview = if let Some(old) = cache.get(&id) { old.clone() } else {
            let mut content = null_mut();
            if unsafe { ((*iv).content)(item.0, &mut content) } < 0 || content.is_null() { continue; }
            let content = Com(content); let (kind, text) = preview_text(&content);
            Item { key: key_for(&id), kind, text: text.chars().take(300).collect(), picture: None, time: timestamp }
        };
        rows.push(Entry { item, id, preview });
    }
    (0, rows)
}
#[derive(Clone)]
pub struct Picture { pub w: u32, pub h: u32, pub pixels: Arc<Vec<u8>> }
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind { Text, Html, Files, Picture, Other }
#[derive(Clone)]
pub struct Item { pub key: u64, pub kind: Kind, pub text: String, pub picture: Option<Picture>, pub time: i64 }
struct Entry { item: Com, id: String, preview: Item }
fn preview_text(content: &Com) -> (Kind, String) {
    let vt = unsafe { content.vt::<ContentVt>() };
    for (format, kind) in [("Text", 0), ("HTML Format", 1), ("Shell IDList Array", 2), ("Bitmap", 3)] {
        let Some(f) = hstring(format) else { continue; }; let mut has = 0;
        let hr = unsafe { ((*vt).contains)(content.0, f, &mut has) }; unsafe { WindowsDeleteString(f); }
        if hr < 0 || has == 0 { continue; }
        match kind {
            0 => if let Some(text) = get_async_string(|out| unsafe { ((*vt).text)(content.0, out) }) {
                return (Kind::Text, text);
            },
            1 => if let Some(text) = get_async_string(|out| unsafe { ((*vt).html)(content.0, out) }) {
                return (Kind::Html, plain_html(&text));
            },
            2 => if let Some(list) = get_async(|out| unsafe { ((*vt).files)(content.0, out) }, IID_DONE_STORAGE) {
                let vv = unsafe { list.vt::<VectorVt>() }; let mut n = 0;
                if unsafe { ((*vv).size)(list.0, &mut n) } >= 0 {
                    let mut names = Vec::new();
                    for i in 0..n.min(5) {
                        let mut p = null_mut(); if unsafe { ((*vv).at)(list.0, i, &mut p) } >= 0 && !p.is_null() {
                            let obj = Com(p); let vt = unsafe { obj.vt::<StorageItemVt>() };
                            if let Some(name) = get_string(|out| unsafe { ((*vt).name)(obj.0, out) }) { names.push(name); }
                        }
                    }
                    return (Kind::Files, tf!("Files: {0}", names.join(", ") + if n > 5 { "…" } else { "" }));
                }
            },
            _ => return (Kind::Picture, tr!("Picture").into()),
        }
    }
    (Kind::Other, tr!("Other clipboard content").into())
}
fn plain_html(html: &str) -> String {
    let html = if let Some(start) = html.find("<!--StartFragment-->") {
        let tail = &html[start + "<!--StartFragment-->".len()..];
        tail.split("<!--EndFragment-->").next().unwrap_or(tail)
    } else { html };
    let mut out = String::new(); let mut tag = false;
    for c in html.chars() { match c { '<' => tag = true, '>' => { tag = false; out.push(' '); }, _ if !tag => out.push(c), _ => {} } }
    out.split_whitespace().take(100).collect::<Vec<_>>().join(" ")
}
fn picture(reference: &Com) -> Option<Picture> {
    let mut p = null_mut(); let rv = unsafe { reference.vt::<StreamRefVt>() };
    let ras = get_async(|out| unsafe { ((*rv).open)(reference.0, out) }, IID_DONE_STREAM)?;
    if unsafe { CreateStreamOverRandomAccessStream(ras.0, &IID_STREAM, &mut p) } < 0 || p.is_null() { return None; }
    let stream = Com(p); let mut f = null_mut();
    if unsafe { CoCreateInstance(&CLSID_WIC, null_mut(), 1, &IID_WIC, &mut f) } < 0 || f.is_null() { return None; }
    let factory = Com(f); let fv = unsafe { factory.vt::<WicFactoryVt>() };
    let mut dec = null_mut();
    if unsafe { ((*fv).decoder_stream)(factory.0, stream.0, null(), 1, &mut dec) } < 0 || dec.is_null() { return None; }
    let dec = Com(dec); let dv = unsafe { dec.vt::<WicDecoderVt>() };
    let mut frame = null_mut(); if unsafe { ((*dv).frame)(dec.0, 0, &mut frame) } < 0 || frame.is_null() { return None; }
    let frame = Com(frame); let mut conv = null_mut();
    let fv_source = unsafe { frame.vt::<WicSourceVt>() };
    let mut source_w = 0; let mut source_h = 0;
    if unsafe { ((*fv_source).size)(frame.0, &mut source_w, &mut source_h) } < 0 || source_w == 0 || source_h == 0 { return None; }
    let scale = (56.0 / source_w.max(source_h) as f64).min(1.0);
    let wanted_w = (source_w as f64 * scale).round().max(1.0) as u32;
    let wanted_h = (source_h as f64 * scale).round().max(1.0) as u32;
    if let Some(transform) = unsafe { frame.query(&IID_WIC_TRANSFORM) } {
        let tv = unsafe { transform.vt::<WicTransformVt>() };
        let mut w = wanted_w; let mut h = wanted_h; let mut format = WIC_PBGRA;
        let closest = unsafe { ((*tv).closest_size)(transform.0, &mut w, &mut h) } >= 0;
        let aspect_error = (i128::from(w) * i128::from(source_h) - i128::from(h) * i128::from(source_w)).abs();
        if closest && w > 0 && h > 0 &&
            w <= 56 && h <= 56 && aspect_error <= i128::from(source_w.max(source_h)) &&
            unsafe { ((*tv).closest_format)(transform.0, &mut format) } >= 0 && format == WIC_PBGRA {
            let mut bytes = vec![0u8; (w * h * 4) as usize];
            if unsafe { ((*tv).pixels)(transform.0, null(), w, h, &mut format, 0, w * 4,
                bytes.len() as u32, bytes.as_mut_ptr()) } >= 0 {
                return Some(Picture { w, h, pixels: Arc::new(bytes) });
            }
        }
    }
    if unsafe { ((*fv).converter)(factory.0, &mut conv) } < 0 || conv.is_null() { return None; }
    let conv = Com(conv); let cv = unsafe { conv.vt::<WicConverterVt>() };
    if unsafe { ((*cv).initialize)(conv.0, frame.0, &WIC_PBGRA, 0, null_mut(), 0.0, 0) } < 0 { return None; }
    let mut w = 0; let mut h = 0;
    if unsafe { ((*cv).base.size)(conv.0, &mut w, &mut h) } < 0 || w == 0 || h == 0 { return None; }
    let scale = (56.0 / w.max(h) as f64).min(1.0);
    let pw = (w as f64 * scale).round().max(1.0) as u32;
    let ph = (h as f64 * scale).round().max(1.0) as u32;
    let mut scaler = null_mut();
    if unsafe { ((*fv).scaler)(factory.0, &mut scaler) } < 0 || scaler.is_null() { return None; }
    let scaler = Com(scaler); let sv = unsafe { scaler.vt::<WicScalerVt>() };
    if unsafe { ((*sv).initialize)(scaler.0, conv.0, pw, ph, 3) } < 0 { return None; }
    let mut bytes = vec![0u8; (pw * ph * 4) as usize];
    if unsafe { ((*sv).base.pixels)(scaler.0, null(), pw * 4, bytes.len() as u32, bytes.as_mut_ptr()) } < 0 { return None; }
    Some(Picture { w: pw, h: ph, pixels: Arc::new(bytes) })
}

struct Snapshot { rows: Vec<Item>, status: i32, enabled: bool }
struct Engine { state: Mutex<Snapshot>, tx: mpsc::Sender<Command>, listener: Mutex<Option<fn()>>, paused: AtomicU32 }
enum Command { Refresh, Picture(usize, u64), Choose(u64), Remove(u64), Clear, Lock, Unlock, Stop }
impl Engine {
    fn publish(&self, rows: &[Entry], status: i32, enabled: bool) {
        if let Ok(mut state) = self.state.lock() {
            if self.paused.load(Ordering::Acquire) != 0 { return; }
            state.rows = rows.iter().map(|entry| entry.preview.clone()).collect();
            state.status = status; state.enabled = enabled;
        }
        let hwnd = PICKER.load(Ordering::Acquire);
        if hwnd != 0 { unsafe { PostMessageW(hwnd, WM_APP_REFRESH, 0, 0); } }
        let callback = self.listener.lock().ok().and_then(|listener| *listener);
        if let Some(f) = callback { let _ = std::panic::catch_unwind(f); }
    }
    fn forget(&self) {
        if let Ok(mut state) = self.state.lock() { state.rows.clear(); state.enabled = false; }
        let hwnd = PICKER.load(Ordering::Acquire);
        if hwnd != 0 { unsafe { PostMessageW(hwnd, WM_APP_REFRESH, 0, 0); } }
        let callback = self.listener.lock().ok().and_then(|listener| *listener);
        if let Some(f) = callback { let _ = std::panic::catch_unwind(f); }
    }
}
fn worker(engine: Arc<Engine>, outside: mpsc::Receiver<Command>, ready: mpsc::Sender<Result<(), String>>) {
    // Windows refuses to make the class in a multithreaded apartment (RO_E_UNSUPPORTED_FROM_MTA).
    let hr = unsafe { RoInitialize(0) };
    if hr < 0 { let _ = ready.send(Err(format!("RoInitialize: {hr:#x}"))); return; }
    let statics = match factory() { Ok(s) => s, Err(e) => {
        let _ = ready.send(Err(e)); unsafe { RoUninitialize(); } return;
    } };
    let history_sink = Box::into_raw(Box::new(EventSink { vt: &EVENT_VT, refs: AtomicU32::new(1),
        engine: engine.clone(), enabled_event: false }));
    let enabled_sink = Box::into_raw(Box::new(EventSink { vt: &EVENT_VT, refs: AtomicU32::new(1),
        engine: engine.clone(), enabled_event: true }));
    let vt = unsafe { statics.vt::<StaticsVt>() };
    let mut history_token = 0; let mut enabled_token = 0;
    let history_registered = unsafe { ((*vt).add_history)(statics.0, history_sink.cast(), &mut history_token) } >= 0;
    let enabled_registered = unsafe { ((*vt).add_enabled)(statics.0, enabled_sink.cast(), &mut enabled_token) } >= 0;
    let _ = ready.send(Ok(()));
    let mut rows: Vec<Entry> = Vec::new();
    let mut cache: HashMap<String, Item> = HashMap::new();
    let mut attempted_pictures: HashSet<String> = HashSet::new();
    let mut generation = 0u64;
    let mut locked = false;
    let _ = engine.tx.send(Command::Refresh);
    // The commands come through a thread that wakes this one, which can't block on the channel and take messages too.
    let wake = unsafe { CreateEventW(null_mut(), 0, 0, null()) };
    let (inner, rx) = mpsc::channel();
    std::thread::spawn(move || {
        while let Ok(cmd) = outside.recv() {
            let sent = inner.send(cmd).is_ok();
            unsafe { SetEvent(wake); }
            if !sent { break; }
        }
    });
    loop {
        let cmd = match rx.try_recv() {
            Ok(cmd) => cmd,
            Err(mpsc::TryRecvError::Empty) => if wait_pumping(wake, u32::MAX) { continue } else { break },
            Err(mpsc::TryRecvError::Disconnected) => break,
        };
        match cmd {
            Command::Refresh => {
                if locked { continue; }
                generation = generation.wrapping_add(1);
                let mut enabled = 0;
                let ok = unsafe { ((*vt).enabled)(statics.0, &mut enabled) } >= 0 && enabled != 0;
                let _ = engine.paused.compare_exchange(3, 0, Ordering::AcqRel, Ordering::Relaxed);
                if !ok {
                    rows.clear(); cache.clear(); attempted_pictures.clear(); engine.publish(&rows, 2, false); continue;
                }
                let (status, next) = entries(&statics, &cache);
                rows = next;
                cache = rows.iter().map(|e| (e.id.clone(), e.preview.clone())).collect();
                attempted_pictures.retain(|id| cache.contains_key(id));
                engine.publish(&rows, status, true);
                let _ = engine.tx.send(Command::Picture(0, generation));
            }
            Command::Picture(i, stamp) => {
                if stamp != generation || locked || i >= rows.len() { continue; }
                if rows[i].preview.kind == Kind::Picture && rows[i].preview.picture.is_none() &&
                    !attempted_pictures.contains(&rows[i].id) {
                    attempted_pictures.insert(rows[i].id.clone());
                    let entry = &rows[i];
                    let iv = unsafe { entry.item.vt::<ItemVt>() }; let mut content = null_mut();
                    if unsafe { ((*iv).content)(entry.item.0, &mut content) } >= 0 && !content.is_null() {
                        let content = Com(content); let cv = unsafe { content.vt::<ContentVt>() };
                        if let Some(reference) = get_async(|out| unsafe { ((*cv).bitmap)(content.0, out) }, IID_DONE_STREAM_REF) {
                            rows[i].preview.picture = picture(&reference);
                            cache.insert(rows[i].id.clone(), rows[i].preview.clone());
                            engine.publish(&rows, 0, true);
                        }
                    }
                }
                let _ = engine.tx.send(Command::Picture(i + 1, stamp));
            }
            Command::Choose(key) => {
                let mut result = 3;
                if let Some(entry) = rows.iter().find(|e| e.preview.key == key) {
                    let mut status = 3;
                    let hr = unsafe { ((*vt).set)(statics.0, entry.item.0, &mut status) };
                    if hr >= 0 { result = status; }
                }
                let hwnd = PICKER.load(Ordering::Acquire);
                if hwnd != 0 { unsafe { PostMessageW(hwnd, WM_APP_PASTE, result as usize, key as isize); } }
                if result != 0 { let _ = engine.tx.send(Command::Refresh); }
            }
            Command::Remove(key) => {
                if let Some(entry) = rows.iter().find(|e| e.preview.key == key) {
                    let mut ok = 0; unsafe { ((*vt).delete)(statics.0, entry.item.0, &mut ok); }
                }
                let _ = engine.tx.send(Command::Refresh);
            }
            Command::Clear => {
                let mut ok = 0; unsafe { ((*vt).clear)(statics.0, &mut ok); }
                rows.clear(); cache.clear(); attempted_pictures.clear();
                if !locked { engine.paused.store(0, Ordering::Release); engine.publish(&rows, 0, true); }
                let _ = engine.tx.send(Command::Refresh);
            }
            Command::Lock => { locked = true; generation = generation.wrapping_add(1);
                rows.clear(); cache.clear(); attempted_pictures.clear(); engine.publish(&rows, 0, false); }
            Command::Unlock => { locked = false; engine.paused.store(0, Ordering::Release);
                let _ = engine.tx.send(Command::Refresh); }
            Command::Stop => break,
        }
    }
    if history_registered { unsafe { ((*vt).remove_history)(statics.0, history_token); } }
    if enabled_registered { unsafe { ((*vt).remove_enabled)(statics.0, enabled_token); } }
    unsafe { event_release(history_sink.cast()); event_release(enabled_sink.cast()); RoUninitialize(); }
}
pub fn items() -> Vec<Item> {
    ENGINE.get().and_then(|engine| engine.state.lock().ok().map(|s| s.rows.clone())).unwrap_or_default()
}
pub fn enabled() -> bool {
    ENGINE.get().and_then(|engine| engine.state.lock().ok().map(|s| s.enabled)).unwrap_or(false)
}
pub fn set_listener(listener: fn()) {
    if let Some(engine) = ENGINE.get() { if let Ok(mut slot) = engine.listener.lock() { *slot = Some(listener); } }
}
pub fn choose(key: u64) -> bool { ENGINE.get().is_some_and(|engine| engine.tx.send(Command::Choose(key)).is_ok()) }
pub fn remove(key: u64) -> bool { ENGINE.get().is_some_and(|engine| engine.tx.send(Command::Remove(key)).is_ok()) }
pub fn clear() -> bool { ENGINE.get().is_some_and(|engine| {
    engine.paused.store(2, Ordering::Release); engine.forget(); engine.tx.send(Command::Clear).is_ok()
}) }
pub fn session_locked() { if let Some(engine) = ENGINE.get() {
    engine.paused.store(1, Ordering::Release); engine.forget(); let _ = engine.tx.send(Command::Lock);
} }
pub fn shutdown() { if let Some(engine) = ENGINE.get() { let _ = engine.tx.send(Command::Stop); } }
pub fn last_paste_result() -> u32 { LAST_PASTE.load(Ordering::Acquire) }

struct State { rows: Vec<Item>, status: i32, selected: usize, scroll: usize, target: isize,
    standalone: bool, visible: bool, pending: Option<u64> }
impl State {
    fn refresh(&mut self, hwnd: isize) {
        if let Some(engine) = ENGINE.get() { if let Ok(state) = engine.state.lock() {
            self.status = state.status; self.rows = state.rows.clone();
        } }
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
        self.scroll = self.scroll.min(self.rows.len().saturating_sub(1));
        unsafe { InvalidateRect(hwnd, null(), 1); }
    }
    fn hide(&mut self, hwnd: isize) {
        self.visible = false;
        let standalone = self.standalone;
        unsafe { ShowWindow(hwnd, SW_HIDE); }
        if standalone { unsafe { PostMessageW(hwnd, WM_APP_DESTROY, 0, 0); } }
    }
    fn paste(&mut self) {
        let Some(entry) = self.rows.get(self.selected) else { return; };
        self.pending = Some(entry.key);
        LAST_PASTE.store(3, Ordering::Release);
        if !choose(entry.key) { self.pending = None; }
    }
    fn paste_ready(&mut self, hwnd: isize, key: u64, status: u32) {
        if self.pending != Some(key) { return; }
        self.pending = None;
        if status != 0 { LAST_PASTE.store(3, Ordering::Release); self.refresh(hwnd); return; }
        let target = self.target;
        self.hide(hwnd);
        if target == 0 || unsafe { IsWindow(target) } == 0 || unsafe { SetForegroundWindow(target) } == 0 {
            LAST_PASTE.store(2, Ordering::Release); return;
        }
        let mut focused = false;
        let target_thread = unsafe { GetWindowThreadProcessId(target, null_mut()) };
        for _ in 0..10 {
            if unsafe { GetForegroundWindow() } == target && target_thread != 0 {
                let mut info: GuiThreadInfo = unsafe { zeroed() };
                info.size = size_of::<GuiThreadInfo>() as u32;
                if unsafe { GetGUIThreadInfo(target_thread, &mut info) } != 0 && info.focus != 0 &&
                    unsafe { GetWindowThreadProcessId(info.focus, null_mut()) } == target_thread {
                    focused = true; break;
                }
            }
            unsafe { Sleep(10); }
        }
        if !focused || unsafe { IsWindow(target) } == 0 { LAST_PASTE.store(2, Ordering::Release); return; }
        let mut keys = Vec::new();
        // A harmless masked key prevents a released Win key from opening Start.
        keys.push(key_input(0xe8, 0)); keys.push(key_input(0xe8, 2));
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
        LAST_PASTE.store(if sent == keys.len() as u32 { 1 } else { 2 }, Ordering::Release);
    }
    fn delete(&mut self) {
        if let Some(entry) = self.rows.get(self.selected) { remove(entry.key); }
    }
}
fn key_input(vk: u16, flags: u32) -> Input {
    Input { kind: 1, data: KeyInput { vk, scan: 0, flags, time: 0, extra: 0xB5E11 }, pad: [0; 8] }
}
unsafe extern "system" fn wndproc(hwnd: isize, msg: u32, wp: usize, lp: isize) -> isize {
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
    if p.is_null() { return DefWindowProcW(hwnd, msg, wp, lp); }
    if msg == WM_DESTROY {
        PICKER.compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Relaxed).ok();
        WTSUnRegisterSessionNotification(hwnd);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(p)); PostQuitMessage(0); return 0;
    }
    let cell = &*p;
    let Ok(mut s) = cell.try_borrow_mut() else {
        if msg == WM_PAINT {
            let mut ps: Paint = zeroed();
            if BeginPaint(hwnd, &mut ps) != 0 { EndPaint(hwnd, &ps); }
            else { ValidateRect(hwnd, null()); }
            PostMessageW(hwnd, WM_APP_REFRESH, 0, 0);
            return 0;
        }
        if msg == WM_ACTIVATE && (wp & 0xffff) == 0 { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
        return DefWindowProcW(hwnd, msg, wp, lp);
    };
    match msg {
        WM_APP_OPEN => {
            s.target = if lp == 0 { GetForegroundWindow() } else { lp };
            let mut pos = Point { x: 80, y: 80 };
            let thread = GetWindowThreadProcessId(s.target, null_mut());
            let mut info: GuiThreadInfo = zeroed(); info.size = size_of::<GuiThreadInfo>() as u32;
            if thread != 0 && GetGUIThreadInfo(thread, &mut info) != 0 && info.caret != 0 {
                pos = Point { x: info.rect.left, y: info.rect.bottom }; ClientToScreen(info.caret, &mut pos);
            }
            let mon = MonitorFromPoint(pos, 2); let mut mi: MonitorInfo = zeroed(); mi.size = size_of::<MonitorInfo>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                pos.x = pos.x.clamp(mi.work.left, (mi.work.right - WIDTH).max(mi.work.left));
                pos.y = pos.y.clamp(mi.work.top, (mi.work.bottom - HEIGHT).max(mi.work.top));
            }
            s.visible = true; s.refresh(hwnd);
            SetWindowPos(hwnd, -1, pos.x, pos.y, WIDTH, HEIGHT, 0x0040);
            ShowWindow(hwnd, SW_SHOW); SetForegroundWindow(hwnd);
            if let Some(engine) = ENGINE.get() { let _ = engine.tx.send(Command::Refresh); }
            0
        }
        WM_APP_REFRESH => { if s.visible { s.refresh(hwnd); } 0 }
        WM_APP_PASTE => { s.paste_ready(hwnd, lp as u64, wp as u32); 0 }
        WM_WTSSESSION_CHANGE => {
            if wp == WTS_SESSION_LOCK { s.rows.clear(); s.hide(hwnd); session_locked(); }
            else if wp == 0x8 { if let Some(engine) = ENGINE.get() { let _ = engine.tx.send(Command::Unlock); } }
            0
        }
        WM_KEYDOWN => {
            match wp as u32 {
                0x1b => { s.hide(hwnd); return 0; }
                0x0d => { s.paste(); return 0; }
                0x2e => s.delete(),
                0x26 => s.selected = s.selected.saturating_sub(1),
                0x28 => s.selected = (s.selected + 1).min(s.rows.len().saturating_sub(1)),
                0x24 => s.selected = 0, 0x23 => s.selected = s.rows.len().saturating_sub(1), _ => {}
            }
            if s.selected < s.scroll { s.scroll = s.selected; }
            if s.selected >= s.scroll + 6 { s.scroll = s.selected.saturating_sub(5); }
            InvalidateRect(hwnd, null(), 0); 0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) as i16) as i32;
            if delta > 0 { s.scroll = s.scroll.saturating_sub(1); }
            else { s.scroll = (s.scroll + 1).min(s.rows.len().saturating_sub(1)); }
            InvalidateRect(hwnd, null(), 0); 0
        }
        WM_MOUSEMOVE => { let y = ((lp as u32 >> 16) as i16) as i32;
            if y >= HEADER { let index = s.scroll + ((y - HEADER) / ROW) as usize;
                if index < s.rows.len() && index != s.selected { s.selected = index; InvalidateRect(hwnd, null(), 0); } } 0 }
        WM_LBUTTONDOWN => { let x = (lp as u16) as i32; let y = ((lp as u32 >> 16) as i16) as i32;
            if y < HEADER && x > WIDTH - 110 {
                if s.status == 2 {
                    let page = wide("ms-settings:clipboard");
                    ShellExecuteW(hwnd, null(), page.as_ptr(), null(), null(), SW_SHOW);
                }
                else { clear(); }
            } else if y >= HEADER { let index = s.scroll + ((y - HEADER) / ROW) as usize;
                if index < s.rows.len() { s.selected = index; s.paste(); } } 0 }
        WM_ACTIVATE if (wp & 0xffff) == 0 => { s.hide(hwnd); 0 }
        WM_CLOSE => { s.hide(hwnd); 0 }
        WM_PAINT => { paint(hwnd, &s); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe fn paint(hwnd: isize, s: &State) {
    let mut ps: Paint = zeroed(); let dc = BeginPaint(hwnd, &mut ps);
    if dc == 0 { ValidateRect(hwnd, null()); return; }
    let bg = CreateSolidBrush(0x202020); let chosen = CreateSolidBrush(0x484848);
    let mut all = Rect { left: 0, top: 0, right: WIDTH, bottom: HEIGHT }; FillRect(dc, &all, bg);
    // the window has a fixed size in pixels, so the letters do too
    let font = CreateFontW(-15, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
    let old_font = if font != 0 { SelectObject(dc, font) } else { 0 };
    SetBkMode(dc, 1); SetTextColor(dc, 0xffffff);
    draw(dc, tr!("Clipboard history"), Rect { left: 14, top: 10, right: 300, bottom: 42 });
    draw(dc, if s.status == 2 { tr!("Settings") } else { tr!("Clear all") }, Rect { left: WIDTH - 110, top: 10, right: WIDTH - 8, bottom: 42 });
    if s.status != 0 || s.rows.is_empty() {
        let msg = match s.status {
            1 => tr!("Clipboard access denied"), 2 => tr!("Clipboard history is off"),
            -1 => tr!("Clipboard history unavailable"), _ => tr!("Nothing in history"),
        };
        draw(dc, msg, Rect { left: 16, top: 80, right: WIDTH - 16, bottom: 170 });
    }
    for (i, row) in s.rows.iter().enumerate().skip(s.scroll).take(6) {
        let y = HEADER + ((i - s.scroll) as i32) * ROW;
        if i == s.selected { all = Rect { left: 6, top: y, right: WIDTH - 6, bottom: y + ROW - 3 }; FillRect(dc, &all, chosen); }
        let left = if let Some(pic) = &row.picture {
            let info = BitmapInfo { header: BitmapHeader { size: size_of::<BitmapHeader>() as u32,
                width: pic.w as i32, height: -(pic.h as i32), planes: 1, bits: 32, compression: 0,
                size_image: (pic.w * pic.h * 4), xppm: 0, yppm: 0, used: 0, important: 0 }, colors: [0; 3] };
            let mut bits = null_mut(); let bitmap = CreateDIBSection(0, &info, 0, &mut bits, 0, 0);
            if bitmap != 0 && !bits.is_null() {
                std::ptr::copy_nonoverlapping(pic.pixels.as_ptr(), bits.cast::<u8>(), pic.pixels.len());
                let mem = CreateCompatibleDC(dc);
                if mem != 0 {
                    let old = SelectObject(mem, bitmap);
                    AlphaBlend(dc, 12 + (56 - pic.w as i32) / 2, y + 4 + (56 - pic.h as i32) / 2,
                        pic.w as i32, pic.h as i32, mem, 0, 0, pic.w as i32, pic.h as i32, 0x01ff0000);
                    SelectObject(mem, old); DeleteDC(mem);
                }
                DeleteObject(bitmap);
            }
            76
        } else { 16 };
        draw(dc, &row.text.replace('\r', " ").replace('\n', " "), Rect { left, top: y + 12, right: WIDTH - 12, bottom: y + ROW - 5 });
    }
    if font != 0 { SelectObject(dc, old_font); DeleteObject(font); }
    DeleteObject(chosen); DeleteObject(bg); EndPaint(hwnd, &ps);
}
unsafe fn draw(dc: isize, s: &str, mut r: Rect) { let w = wide(s); DrawTextW(dc, w.as_ptr(), -1, &mut r, 0x8000 | 0x20 | 0x4); }

fn window_thread(target: isize, standalone: bool, ready: Option<mpsc::Sender<Result<isize, String>>>) -> Result<(), String> {
    start_engine()?;
    let class = wide("RustyShellClipboardHistory");
    let instance = unsafe { GetModuleHandleW(null()) };
    let cls = WndClass {
        size: size_of::<WndClass>() as u32, style: 0, proc: wndproc, cls_extra: 0, wnd_extra: 0,
        instance, icon: 0, cursor: 0,
        background: 0, menu: null(), name: class.as_ptr(), small_icon: 0 };
    unsafe { RegisterClassExW(&cls); }
    let state = Box::new(RefCell::new(State { rows: Vec::new(), status: -1, selected: 0, scroll: 0, target: 0,
        standalone, visible: false, pending: None }));
    let p = Box::into_raw(state);
    let hwnd = unsafe { CreateWindowExW(0x80 | 0x8, class.as_ptr(), class.as_ptr(), 0x80000000,
        0, 0, WIDTH, HEIGHT, 0, 0, instance, p.cast()) };
    if hwnd == 0 { unsafe { drop(Box::from_raw(p)); } return Err("CreateWindowExW failed".into()); }
    if unsafe { WTSRegisterSessionNotification(hwnd, 0) } == 0 {
        session_locked();
        if let Some(tx) = ready { let _ = tx.send(Err("Session lock notification registration failed".into())); }
        unsafe { DestroyWindow(hwnd); }
        return Err("Session lock notification registration failed".into());
    }
    PICKER.store(hwnd, Ordering::Release);
    if let Some(tx) = ready { let _ = tx.send(Ok(hwnd)); }
    if standalone { unsafe { PostMessageW(hwnd, WM_APP_OPEN, 0, target); } }
    let mut msg: Msg = unsafe { zeroed() };
    while unsafe { GetMessageW(&mut msg, 0, 0, 0) } > 0 { unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); } }
    if standalone { shutdown(); }
    Ok(())
}

fn start_engine() -> Result<(), String> {
    let _lock = START_LOCK.lock().map_err(|_| "Clipboard engine start lock poisoned".to_string())?;
    if ENGINE.get().is_some() { return Ok(()); }
    let (tx, rx) = mpsc::channel();
    let engine = Arc::new(Engine { state: Mutex::new(Snapshot { rows: Vec::new(), status: -1, enabled: false }),
        tx, listener: Mutex::new(None), paused: AtomicU32::new(0) });
    let (ready_tx, ready_rx) = mpsc::channel();
    let worker_engine = engine.clone();
    std::thread::spawn(move || worker(worker_engine, rx, ready_tx));
    ready_rx.recv().map_err(|_| "Clipboard worker stopped".to_string())??;
    ENGINE.set(engine).map_err(|_| "Clipboard engine already started".to_string())?;
    Ok(())
}

pub fn start() -> Result<(), String> {
    start_engine()?;
    let _lock = WINDOW_LOCK.lock().map_err(|_| "Clipboard window start lock poisoned".to_string())?;
    if PICKER.load(Ordering::Acquire) != 0 { return Ok(()); }
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || { let _ = window_thread(0, false, Some(tx)); });
    rx.recv().map_err(|_| "Clipboard picker thread stopped".to_string())??;
    Ok(())
}
pub fn open(target: isize) {
    if PICKER.load(Ordering::Acquire) == 0 && start().is_err() { return; }
    let hwnd = PICKER.load(Ordering::Acquire);
    if hwnd != 0 { unsafe { PostMessageW(hwnd, WM_APP_OPEN, 0, target); } }
}
pub fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        let hr = unsafe { RoInitialize(0) }; if hr < 0 { return Err(format!("RoInitialize: {hr:#x}")); }
        let result = factory().map(|st| { let vt = unsafe { st.vt::<StaticsVt>() }; let mut enabled = 0;
            let hr = unsafe { ((*vt).enabled)(st.0, &mut enabled) };
            println!("Clipboard history API: {}; enabled: {}", if hr < 0 { "unavailable" } else { "present" }, hr >= 0 && enabled != 0);
        });
        unsafe { RoUninitialize(); } result
    } else if args.len() == 1 && args[0] == "open" {
        let target = unsafe { GetForegroundWindow() }; window_thread(target, true, None)
    } else { Err("clip [open]".into()) }
}
