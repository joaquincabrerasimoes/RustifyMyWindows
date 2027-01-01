//! Temporary toast windows. Only the presenter thread reads notification content.

use std::collections::HashMap;
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const CLSID_WIC: Guid = Guid(0xcacaf262, 0x9370, 0x4615, [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a]);
const IID_WIC: Guid = Guid(0xec5ec8a9, 0xc395, 0x4314, [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70]);
const WIC_BGRA: Guid = Guid(0x6fddc324, 0x4e03, 0x4bfe, [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x10]);

type Hwnd = isize;
type Hdc = isize;
const WS_POPUP: u32 = 0x8000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_CHILD: u32 = 0x4000_0000;
const WS_BORDER: u32 = 0x0080_0000;
const ES_AUTOHSCROLL: u32 = 0x80;
const CBS_DROPDOWNLIST: u32 = 3;
const WS_VSCROLL: u32 = 0x0020_0000;
const WS_EX_TOPMOST: u32 = 0x8;
const WS_EX_LAYERED: u32 = 0x80000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const SWP_NOACTIVATE: u32 = 0x10;
const SWP_SHOWWINDOW: u32 = 0x40;
const SW_SHOWNOACTIVATE: i32 = 4;
const WM_NCCREATE: u32 = 0x81;
const WM_NCDESTROY: u32 = 0x82;
const WM_PAINT: u32 = 0x0f;
const WM_MOUSEMOVE: u32 = 0x200;
const WM_MOUSELEAVE: u32 = 0x2a3;
const WM_LBUTTONUP: u32 = 0x202;
const WM_LBUTTONDOWN: u32 = 0x201;
const WM_TIMER: u32 = 0x113;
const WM_CLOSE: u32 = 0x10;
const WM_MOUSEACTIVATE: u32 = 0x21;
const GWL_EXSTYLE: i32 = -20;
const WM_QUIT: u32 = 0x12;
const WM_APP_WAKE: u32 = 0x8001;
const PM_REMOVE: u32 = 1;
const GWLP_USERDATA: i32 = -21;
const SPI_GETWORKAREA: u32 = 0x30;
const SPI_GETMESSAGEDURATION: u32 = 0x2016;
const SPI_GETNONCLIENTMETRICS: u32 = 0x29;
const SPI_GETHIGHCONTRAST: u32 = 0x42;
const DT_RTLREADING: u32 = 0x20000;
const WS_EX_RTLREADING: u32 = 0x2000;
const LWA_ALPHA: u32 = 2;
const DT_WORDBREAK: u32 = 0x10;
const DT_END_ELLIPSIS: u32 = 0x8000;
const DT_NOPREFIX: u32 = 0x800;
const TRANSPARENT: i32 = 1;
const SND_ASYNC: u32 = 1;
const SND_LOOP: u32 = 8;
const SND_NODEFAULT: u32 = 2;
const SND_ALIAS: u32 = 0x10000;
const SND_FILENAME: u32 = 0x20000;
const SND_SYSTEM: u32 = 0x200000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
#[repr(C)]
struct WndClass {
    size: u32, style: u32, proc: unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize,
    cls_extra: i32, wnd_extra: i32, instance: isize, icon: isize, cursor: isize,
    background: isize, menu_name: *const u16, class_name: *const u16, icon_small: isize,
}
#[repr(C)]
struct Msg { hwnd: Hwnd, message: u32, wparam: usize, lparam: isize, time: u32, pt: Point, private: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct Paint { dc: Hdc, erase: i32, paint: Rect, restore: i32, update: i32, reserved: [u8; 32] }
#[repr(C)]
struct Track { size: u32, flags: u32, hwnd: Hwnd, hover_time: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct LogFont {
    dimensions: [i32; 5], attributes: [u8; 8], face: [u16; 32],
}
#[repr(C)]
struct NonClientMetrics {
    size: u32, border_and_caption: [i32; 5], caption: LogFont, small_caption_sizes: [i32; 2],
    small_caption: LogFont, menu_sizes: [i32; 2], menu: LogFont, status: LogFont, message: LogFont,
    padded_border: i32,
}
#[repr(C)]
struct BitmapHeader { size: u32, width: i32, height: i32, planes: u16, bits: u16, compression: u32,
    image_size: u32, xppm: i32, yppm: i32, used: u32, important: u32 }
#[repr(C)]
struct BitmapInfo { header: BitmapHeader, colors: [u32; 3] }
#[repr(C)]
struct HighContrast { size: u32, flags: u32, scheme: *mut u16 }
#[repr(C)]
struct UnknownVtable { qi: usize, add: usize, release: unsafe extern "system" fn(*mut c_void) -> u32 }
#[repr(C)]
struct WicFactoryVtable { base: [usize; 3], filename: unsafe extern "system" fn(*mut c_void, *const u16,
    *const Guid, u32, u32, *mut *mut c_void) -> i32, other: [usize; 6],
    converter: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    scaler: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 }
#[repr(C)]
struct WicDecoderVtable { base: [usize; 13], frame: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 }
#[repr(C)]
struct WicSourceVtable { base: [usize; 3], size: unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32,
    other: [usize; 3], pixels: unsafe extern "system" fn(*mut c_void, *const Rect, u32, u32, *mut u8) -> i32 }
#[repr(C)]
struct WicConverterVtable { base: WicSourceVtable,
    initialize: unsafe extern "system" fn(*mut c_void, *mut c_void, *const Guid, u32, *mut c_void, f64, u32) -> i32 }
#[repr(C)]
struct WicScalerVtable { base: WicSourceVtable,
    initialize: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> i32 }
struct Com(*mut c_void);
impl Com { unsafe fn vt<T>(&self) -> *const T { *(self.0 as *const *const T) } }
impl Drop for Com { fn drop(&mut self) { unsafe { let vt = self.vt::<UnknownVtable>(); ((*vt).release)(self.0); } } }
pub struct ImageData { width: u32, height: u32, bytes: Vec<u8> }
const _: [(); 92] = [(); std::mem::size_of::<LogFont>()];
const _: [(); 504] = [(); std::mem::size_of::<NonClientMetrics>()];

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterClassExW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: isize) -> i32;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32,
        w: i32, h: i32, parent: Hwnd, menu: isize, instance: isize, param: *mut c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn SetLayeredWindowAttributes(hwnd: Hwnd, color: u32, alpha: u8, flags: u32) -> i32;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
    fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32, remove: u32) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn PostThreadMessageW(thread: u32, message: u32, wp: usize, lp: isize) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn BeginPaint(hwnd: Hwnd, paint: *mut Paint) -> Hdc;
    fn EndPaint(hwnd: Hwnd, paint: *const Paint) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> i32;
    fn DrawTextW(dc: Hdc, text: *const u16, len: i32, rect: *mut Rect, flags: u32) -> i32;
    fn FillRect(dc: Hdc, rect: *const Rect, brush: isize) -> i32;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
    fn SetTimer(hwnd: Hwnd, id: usize, delay: u32, proc: *const c_void) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
    fn TrackMouseEvent(event: *mut Track) -> i32;
    fn SystemParametersInfoW(action: u32, param: u32, value: *mut c_void, flags: u32) -> i32;
    fn SystemParametersInfoForDpi(action: u32, param: u32, value: *mut c_void, flags: u32, dpi: u32) -> i32;
    fn GetDpiForWindow(hwnd: Hwnd) -> u32;
    fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, max: i32) -> i32;
    fn SendMessageW(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> isize;
    fn SetCapture(hwnd: Hwnd) -> Hwnd;
    fn GetCapture() -> Hwnd;
    fn ReleaseCapture() -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn GetForegroundWindow() -> Hwnd;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn SetFocus(hwnd: Hwnd) -> Hwnd;
    fn GetDpiForSystem() -> u32;
    fn GetProcessDefaultLayout(layout: *mut u32) -> i32;
    fn GetSysColor(index: i32) -> u32;
    fn NotifyWinEvent(event: u32, hwnd: Hwnd, object: i32, child: i32);
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn SetTextColor(dc: Hdc, color: u32) -> u32;
    fn SetBkMode(dc: Hdc, mode: i32) -> i32;
    fn DeleteObject(object: isize) -> i32;
    fn CreateFontIndirectW(font: *const LogFont) -> isize;
    fn SelectObject(dc: Hdc, object: isize) -> isize;
    fn StretchDIBits(dc: Hdc, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32, sw: i32, sh: i32,
        pixels: *const c_void, info: *const BitmapInfo, usage: u32, rop: u32) -> i32;
    fn CreateEllipticRgn(left: i32, top: i32, right: i32, bottom: i32) -> isize;
    fn SelectClipRgn(dc: Hdc, region: isize) -> i32;
    fn SaveDC(dc: Hdc) -> i32;
    fn RestoreDC(dc: Hdc, saved: i32) -> i32;
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid,
        out: *mut *mut c_void) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetPackagesByPackageFamily(family: *const u16, count: *mut u32, names: *mut *mut u16,
        buffer_length: *mut u32, buffer: *mut u16) -> i32;
    fn GetPackagePathByFullName(full_name: *const u16, length: *mut u32, path: *mut u16) -> i32;
}
#[link(name = "winmm", kind = "raw-dylib")]
extern "system" { fn PlaySoundW(sound: *const u16, module: isize, flags: u32) -> i32; }
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" { fn GetCurrentThreadId() -> u32; }
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" { fn RegGetValueW(key: isize, subkey: *const u16, value: *const u16, flags: u32,
    kind: *mut u32, data: *mut c_void, size: *mut u32) -> i32; }

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
fn scale(value: i32, dpi: u32) -> i32 { value.saturating_mul(dpi as i32) / 96 }
fn system_font(dpi: u32) -> isize {
    let mut metrics: NonClientMetrics = unsafe { std::mem::zeroed() };
    metrics.size = std::mem::size_of::<NonClientMetrics>() as u32;
    if unsafe { SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, metrics.size,
        (&mut metrics as *mut NonClientMetrics).cast(), 0, dpi) } == 0 { return 0; }
    let mut text_scale = 100u32;
    let mut size = 4u32;
    if unsafe { RegGetValueW(0x8000_0001u32 as i32 as isize,
        wide("Software\\Microsoft\\Accessibility").as_ptr(), wide("TextScaleFactor").as_ptr(),
        0x10, null_mut(), (&mut text_scale as *mut u32).cast(), &mut size) } != 0 || size != 4 {
        text_scale = 100;
    }
    let text_scale = text_scale.clamp(100, 225) as i32;
    metrics.message.dimensions[0] = metrics.message.dimensions[0].saturating_mul(text_scale) / 100;
    unsafe { CreateFontIndirectW(&metrics.message) }
}
fn high_contrast() -> bool {
    let mut state = HighContrast { size: std::mem::size_of::<HighContrast>() as u32, flags: 0, scheme: null_mut() };
    unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, state.size, (&mut state as *mut HighContrast).cast(), 0) != 0
        && state.flags & 1 != 0 }
}
fn rtl() -> bool {
    let mut layout = 0u32;
    unsafe { GetProcessDefaultLayout(&mut layout) != 0 && layout & 1 != 0 }
}

#[derive(Clone, Copy)]
pub enum ImageKind { AppIcon, Logo, Hero, Button(usize) }
pub enum Event { New { slot: u32, data: BannerData, duration_ms: u32 },
    Image { slot: u32, id: String, revision: u64, kind: ImageKind, image: ImageData },
    Failed { app: String, id: String }, Empty { slot: u32 }, Stop }
pub struct Presenter { sender: Sender<Event>, thread: Option<std::thread::JoinHandle<()>>, thread_id: Arc<AtomicU32> }
impl Presenter {
    pub fn start() -> Result<Self, String> {
        let (sender, receiver) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let thread_id = Arc::new(AtomicU32::new(0));
        let worker_id = thread_id.clone();
        let emit = sender.clone();
        let thread = std::thread::Builder::new().name("toast banners".into())
            .spawn(move || run(receiver, ready_tx, worker_id, emit))
            .map_err(|e| format!("toast presenter thread: {e}"))?;
        ready_rx.recv().map_err(|e| format!("toast presenter initialization: {e}"))??;
        Ok(Self { sender, thread: Some(thread), thread_id })
    }
    pub fn post(&self, event: Event) {
        if self.sender.send(event).is_ok() {
            let id = self.thread_id.load(Ordering::Acquire);
            if id != 0 { unsafe { PostThreadMessageW(id, WM_APP_WAKE, 0, 0); } }
        }
    }
}
impl Drop for Presenter {
    fn drop(&mut self) {
        self.post(Event::Stop);
        if let Some(thread) = self.thread.take() { let _ = thread.join(); }
    }
}

#[derive(Clone)]
pub struct BannerData {
    pub app: String, pub source: String, pub id: String, pub title: String, pub body: String, pub launch: String,
    pub buttons: Vec<(String, String, String, String)>, pub input: Option<(String, String)>,
    pub scenario: String, pub sound: Option<String>, pub silent: bool, pub looped: bool,
    pub attribution: String, pub app_icon: String, pub logo: String, pub hero: String,
    pub progress: Option<(f32, String)>,
    pub selection: Option<(String, Vec<(String, String)>)>,
}
fn input_top(data: &BannerData) -> i32 {
    184 + (if data.attribution.is_empty() { 0 } else { 24 })
        + (if data.hero.is_empty() { 0 } else { 130 })
        + (if data.progress.is_some() { 40 } else { 0 })
}
fn button_top(data: &BannerData) -> i32 {
    input_top(data) + (if data.input.is_some() { 40 } else { 0 })
        + (if data.selection.is_some() { 40 } else { 0 })
}
fn button_rows(count: usize) -> i32 { if count == 0 { 0 } else if count <= 2 { 1 } else { 2 } }
fn button_rect(index: usize, count: usize, width: i32, top: i32) -> Rect {
    let first = if count <= 2 { count } else { 3 };
    let (row, column, columns) = if index < first { (0, index, first) }
        else { (1, index - first, count - first) };
    let usable = width - 32;
    let cell = usable / columns as i32;
    let left = 16 + column as i32 * cell;
    Rect { left, top: top + row * 40, right: if column + 1 == columns { width - 16 } else { left + cell - 4 },
        bottom: top + row * 40 + 34 }
}

struct Card { slot: u32, order: u64, data: BannerData, deadline: Option<Instant>, hover: bool,
    hover_since: Option<Instant>, reported: bool,
    edit: Hwnd, combo: Hwnd, font: isize, dpi: u32, x: i32, final_x: i32, y: i32, width: i32, height: i32,
    drag_x: i32, drag_base_x: i32, previous_foreground: Hwnd,
    app_icon_image: Option<ImageData>, logo_image: Option<ImageData>, hero_image: Option<ImageData>,
    button_images: Vec<Option<ImageData>> }
unsafe fn card(hwnd: Hwnd) -> Option<&'static mut Card> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Card;
    if ptr.is_null() { None } else { Some(&mut *ptr) }
}
fn receipt(data: &BannerData, status: u32) { let _ = crate::toasts::report_status(&data.app, &data.id, status); }
thread_local! { static SOUND_OWNER: RefCell<Option<(String, bool)>> = RefCell::new(None); }
fn stop_sound() {
    SOUND_OWNER.with(|owner| { *owner.borrow_mut() = None; });
    unsafe { PlaySoundW(null(), 0, 0); }
}
fn stop_sound_for(id: &str) {
    let owned = SOUND_OWNER.with(|owner| {
        let mut owner = owner.borrow_mut();
        if owner.as_ref().is_some_and(|(current, _)| current == id) { *owner = None; true } else { false }
    });
    if owned { unsafe { PlaySoundW(null(), 0, 0); } }
}
fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hex = |byte: u8| -> Option<u8> {
                match byte { b'0'..=b'9' => Some(byte - b'0'), b'a'..=b'f' => Some(byte - b'a' + 10),
                    b'A'..=b'F' => Some(byte - b'A' + 10), _ => None }
            };
            out.push(hex(*bytes.get(index + 1)?)? * 16 + hex(*bytes.get(index + 2)?)?);
            index += 3;
        } else { out.push(bytes[index]); index += 1; }
    }
    String::from_utf8(out).ok()
}
fn source_path(data: &BannerData, source: &str) -> Option<String> {
    let bytes = source.as_bytes();
    let drive_path = bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    if source.len() <= 32768 && !source.contains('\0') && (source.starts_with("\\\\?\\") || drive_path) {
        if source.split(|c| c == '\\' || c == '/').any(|part| part == "..") { return None; }
        return Some(source.to_string());
    }
    let lower = source.to_ascii_lowercase();
    let (base, tail) = if lower.starts_with("ms-appx:///") {
        let family = data.app.split_once('!')?.0;
        let mut count = 0u32; let mut length = 0u32;
        unsafe { GetPackagesByPackageFamily(wide(family).as_ptr(), &mut count, null_mut(), &mut length, null_mut()); }
        if count == 0 || count > 32 || length == 0 || length > 32768 { return None; }
        let mut names = vec![null_mut(); count as usize];
        let mut buffer = vec![0u16; length as usize];
        if unsafe { GetPackagesByPackageFamily(wide(family).as_ptr(), &mut count, names.as_mut_ptr(),
            &mut length, buffer.as_mut_ptr()) } != 0 { return None; }
        let full = unsafe { names.first().copied()? };
        if full.is_null() { return None; }
        let mut length = 0u32;
        unsafe { GetPackagePathByFullName(full, &mut length, null_mut()); }
        if length == 0 || length > 32768 { return None; }
        let mut path = vec![0u16; length as usize];
        if unsafe { GetPackagePathByFullName(full, &mut length, path.as_mut_ptr()) } != 0 { return None; }
        (String::from_utf16_lossy(&path[..path.iter().position(|&x| x == 0)?]), &source[11..])
    } else if lower.starts_with("ms-appdata:///") {
        let family = data.app.split_once('!')?.0;
        if family.contains('/') || family.contains('\\') || family.contains(':') || family.contains("..") { return None; }
        let base = std::env::var("LOCALAPPDATA").ok()? + "\\Packages\\" + family;
        let tail = &source[14..];
        let (place, file) = tail.split_once('/')?;
        let folder = match place.to_ascii_lowercase().as_str() {
            "local" => "LocalState", "roaming" => "RoamingState", "temp" => "TempState",
            "localcache" => "LocalCache", _ => return None,
        };
        (base + "\\" + folder, file)
    } else if lower.starts_with("file:///") { (String::new(), &source[8..]) }
    else { return None };
    let tail = percent_decode(tail)?.replace('/', "\\");
    if tail.contains('\0') { return None; }
    if tail.split('\\').enumerate().any(|(index, part)| {
        part == ".." || (part.contains(':') && !(base.is_empty() && index == 0 && part.len() == 2
            && part.as_bytes()[0].is_ascii_alphabetic() && part.as_bytes()[1] == b':'))
    }) { return None; }
    Some(if base.is_empty() { tail } else { base + "\\" + &tail })
}
fn decode_image(data: &BannerData, uri: &str, kind: ImageKind) -> Option<ImageData> {
    let path = source_path(data, uri)?;
    if std::fs::metadata(&path).ok()?.len() > 16 * 1024 * 1024 { return None; }
    let hr = unsafe { CoInitializeEx(null_mut(), 0) };
    if hr < 0 { return None; }
    struct Apartment;
    impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
    let _apartment = Apartment;
    let mut raw = null_mut();
    if unsafe { CoCreateInstance(&CLSID_WIC, null_mut(), 1, &IID_WIC, &mut raw) } < 0 || raw.is_null() { return None; }
    let factory = Com(raw);
    let vt = unsafe { factory.vt::<WicFactoryVtable>() };
    let mut raw = null_mut();
    if unsafe { ((*vt).filename)(factory.0, wide(&path).as_ptr(), null(), 0x8000_0000, 1, &mut raw) } < 0
        || raw.is_null() { return None; }
    let decoder = Com(raw);
    let dv = unsafe { decoder.vt::<WicDecoderVtable>() };
    let mut raw = null_mut();
    if unsafe { ((*dv).frame)(decoder.0, 0, &mut raw) } < 0 || raw.is_null() { return None; }
    let frame = Com(raw);
    let source = unsafe { frame.vt::<WicSourceVtable>() };
    let (mut width, mut height) = (0, 0);
    if unsafe { ((*source).size)(frame.0, &mut width, &mut height) } < 0 || width == 0 || height == 0
        || width > 8192 || height > 8192 { return None; }
    let mut raw = null_mut();
    if unsafe { ((*vt).converter)(factory.0, &mut raw) } < 0 || raw.is_null() { return None; }
    let converter = Com(raw);
    let cv = unsafe { converter.vt::<WicConverterVtable>() };
    if unsafe { ((*cv).initialize)(converter.0, frame.0, &WIC_BGRA, 0, null_mut(), 0.0, 0) } < 0 { return None; }
    let (target_width, target_height) = match kind {
        ImageKind::AppIcon => (32, 32), ImageKind::Logo => (48, 48),
        ImageKind::Hero => (320, 120), ImageKind::Button(_) => (24, 24),
    };
    let mut raw = null_mut();
    if unsafe { ((*vt).scaler)(factory.0, &mut raw) } < 0 || raw.is_null() { return None; }
    let scaler = Com(raw);
    let sv = unsafe { scaler.vt::<WicScalerVtable>() };
    if unsafe { ((*sv).initialize)(scaler.0, converter.0, target_width, target_height, 3) } < 0 { return None; }
    let mut bytes = vec![0u8; (target_width * target_height * 4) as usize];
    if unsafe { ((*sv).base.pixels)(scaler.0, null(), target_width * 4, bytes.len() as u32,
        bytes.as_mut_ptr()) } < 0 { return None; }
    Some(ImageData { width: target_width, height: target_height, bytes })
}
fn request_images(data: BannerData, slot: u32, revision: u64, sender: Sender<Event>, thread_id: Arc<AtomicU32>) {
    if data.app_icon.is_empty() && data.logo.is_empty() && data.hero.is_empty()
        && data.buttons.iter().all(|button| button.2.is_empty()) { return; }
    let _ = std::thread::Builder::new().name("toast image".into()).spawn(move || {
        let mut sources = vec![(ImageKind::AppIcon, data.app_icon.as_str()),
            (ImageKind::Logo, data.logo.as_str()), (ImageKind::Hero, data.hero.as_str())];
        sources.extend(data.buttons.iter().enumerate().map(|(index, button)| (ImageKind::Button(index), button.2.as_str())));
        for (kind, uri) in sources {
            if uri.is_empty() { continue; }
            if let Some(image) = decode_image(&data, uri, kind) {
                if sender.send(Event::Image { slot, id: data.id.clone(), revision, kind, image }).is_ok() {
                    let id = thread_id.load(Ordering::Acquire);
                    if id != 0 { unsafe { PostThreadMessageW(id, WM_APP_WAKE, 0, 0); } }
                }
            }
        }
    });
}
unsafe fn draw_image(dc: Hdc, image: &ImageData, rect: Rect, circle: bool) {
    let info = BitmapInfo { header: BitmapHeader { size: std::mem::size_of::<BitmapHeader>() as u32,
        width: image.width as i32, height: -(image.height as i32), planes: 1, bits: 32,
        compression: 0, image_size: image.bytes.len() as u32, xppm: 0, yppm: 0, used: 0, important: 0 },
        colors: [0; 3] };
    let saved = if circle { SaveDC(dc) } else { 0 };
    if circle {
        let region = CreateEllipticRgn(rect.left, rect.top, rect.right, rect.bottom);
        if region != 0 { SelectClipRgn(dc, region); DeleteObject(region); }
    }
    StretchDIBits(dc, rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top,
        0, 0, image.width as i32, image.height as i32, image.bytes.as_ptr().cast(), &info, 0, 0x00cc0020);
    if saved != 0 { RestoreDC(dc, saved); }
}
fn play_sound(data: &BannerData) {
    let choice = crate::toasts::choose_sound(data.silent, data.sound.as_deref(), data.looped, true, true, &data.scenario);
    let (custom, looped) = match choice {
        crate::toasts::SoundChoice::None => return,
        crate::toasts::SoundChoice::Custom { source, looped } => (Some(source), looped),
        crate::toasts::SoundChoice::Default { looped, .. } => (None, looped),
    };
    let source = custom.unwrap_or(match data.scenario.to_ascii_lowercase().as_str() {
        "alarm" => "ms-winsoundevent:Notification.Looping.Alarm",
        "incomingcall" => "ms-winsoundevent:Notification.Looping.Call",
        "reminder" => "ms-winsoundevent:Notification.Reminder",
        _ => "ms-winsoundevent:Notification.Default",
    });
    let looping = looped || matches!(data.scenario.to_ascii_lowercase().as_str(), "alarm" | "incomingcall");
    if SOUND_OWNER.with(|owner| owner.borrow().as_ref().is_some_and(|(_, active_loop)| *active_loop)) && !looping { return; }
    let flags = SND_ASYNC | SND_SYSTEM | SND_NODEFAULT | if looping { SND_LOOP } else { 0 };
    let mut played = false;
    if let Some(alias) = source.strip_prefix("ms-winsoundevent:") {
        played = unsafe { PlaySoundW(wide(alias).as_ptr(), 0, flags | SND_ALIAS) != 0 };
    } else if let Some(path) = source_path(data, source) {
        if unsafe { PlaySoundW(wide(&path).as_ptr(), 0, flags | SND_FILENAME) } == 0 {
            played = unsafe { PlaySoundW(wide("Notification.Default").as_ptr(), 0, flags | SND_ALIAS) != 0 };
        } else {
            played = true;
        }
    }
    if played { SOUND_OWNER.with(|owner| *owner.borrow_mut() = Some((data.id.clone(), looping))); }
}
unsafe extern "system" fn window_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_NCCREATE {
        let create_param = *(lp as *const *mut Option<Box<Card>>);
        let state = &mut *create_param;
        let Some(owned) = state.take() else { return 0 };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(owned) as isize);
        return 1;
    }
    if msg == WM_NCDESTROY {
        let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut Card;
        if !ptr.is_null() {
            let previous = (*ptr).previous_foreground;
            if (*ptr).font != 0 { DeleteObject((*ptr).font); }
            drop(Box::from_raw(ptr));
            if previous != 0 { SetForegroundWindow(previous); }
        }
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Card;
    if ptr.is_null() { return DefWindowProcW(hwnd, msg, wp, lp); }
    match msg {
        WM_PAINT => {
            let c = &*ptr;
            let mut paint: Paint = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut paint);
            let mut area = Rect::default();
            GetClientRect(hwnd, &mut area);
            let contrast = high_contrast();
            let brush = CreateSolidBrush(if contrast { GetSysColor(5) } else { 0x002d_2926 });
            FillRect(dc, &area, brush); DeleteObject(brush);
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, if contrast { GetSysColor(8) } else { 0x00e8_e8e8 });
            let old_font = if c.font != 0 { SelectObject(dc, c.font) } else { 0 };
            let pad = scale(16, c.dpi); let width = area.right - pad * 2;
            if let Some(image) = &c.app_icon_image {
                let rect = Rect { left: pad, top: pad, right: pad + scale(32, c.dpi), bottom: pad + scale(32, c.dpi) };
                draw_image(dc, image, rect, false);
            }
            if let Some(image) = &c.logo_image {
                let left = pad + (if c.app_icon_image.is_some() { scale(40, c.dpi) } else { 0 });
                let rect = Rect { left, top: pad, right: left + scale(48, c.dpi), bottom: pad + scale(48, c.dpi) };
                draw_image(dc, image, rect, true);
            }
            let app_left = pad + (if c.app_icon_image.is_some() { scale(40, c.dpi) } else { 0 })
                + (if c.logo_image.is_some() { scale(58, c.dpi) } else { 0 });
            let mut app = Rect { left: app_left, top: pad, right: area.right - scale(32, c.dpi), bottom: scale(40, c.dpi) };
            draw(dc, &c.data.source, &mut app, DT_END_ELLIPSIS | DT_NOPREFIX);
            let mut close = Rect { left: area.right - scale(30, c.dpi), top: pad, right: area.right, bottom: scale(38, c.dpi) };
            draw(dc, "×", &mut close, DT_NOPREFIX);
            let mut title = Rect { left: app_left, top: scale(44, c.dpi), right: pad + width, bottom: scale(82, c.dpi) };
            draw(dc, &c.data.title, &mut title, DT_WORDBREAK | DT_NOPREFIX);
            let mut body = Rect { left: pad, top: scale(86, c.dpi), right: pad + width, bottom: scale(174, c.dpi) };
            draw(dc, &c.data.body, &mut body, DT_WORDBREAK | DT_NOPREFIX);
            let mut extra_y = 184;
            if !c.data.attribution.is_empty() {
                let mut r = Rect { left: pad, top: scale(extra_y, c.dpi), right: area.right - pad,
                    bottom: scale(extra_y + 22, c.dpi) };
                draw(dc, &c.data.attribution, &mut r, DT_END_ELLIPSIS | DT_NOPREFIX);
                extra_y += 24;
            }
            if !c.data.hero.is_empty() {
                if let Some(image) = &c.hero_image {
                    let r = Rect { left: pad, top: scale(extra_y, c.dpi), right: area.right - pad,
                        bottom: scale(extra_y + 120, c.dpi) };
                    draw_image(dc, image, r, false);
                }
                extra_y += 130;
            }
            if let Some((value, label)) = &c.data.progress {
                let mut r = Rect { left: pad, top: scale(extra_y, c.dpi), right: area.right - pad,
                    bottom: scale(extra_y + 20, c.dpi) };
                draw(dc, label, &mut r, DT_END_ELLIPSIS | DT_NOPREFIX);
                let r = Rect { left: pad, top: scale(extra_y + 24, c.dpi), right: area.right - pad,
                    bottom: scale(extra_y + 30, c.dpi) };
                let brush = CreateSolidBrush(0x0050_5050);
                FillRect(dc, &r, brush); DeleteObject(brush);
                let filled = Rect { right: r.left + ((r.right - r.left) as f32 * value.clamp(0.0, 1.0)) as i32, ..r };
                let brush = CreateSolidBrush(0x00dd_9944);
                FillRect(dc, &filled, brush); DeleteObject(brush);
            }
            let button_top = button_top(&c.data);
            for (index, (label, _, _, style)) in c.data.buttons.iter().enumerate() {
                let logical = button_rect(index, c.data.buttons.len(), 360, button_top);
                let mut r = Rect { left: scale(logical.left, c.dpi), top: scale(logical.top, c.dpi),
                    right: scale(logical.right, c.dpi), bottom: scale(logical.bottom, c.dpi) };
                let color = if contrast { GetSysColor(15) } else {
                    match style.to_ascii_lowercase().as_str() {
                        "critical" => 0x0044_388e, "success" => 0x0040_7540,
                        "accent" => 0x00a8_6527, _ => 0x0048_4340,
                    }
                };
                let brush = CreateSolidBrush(color);
                FillRect(dc, &r, brush); DeleteObject(brush);
                r.left += scale(8, c.dpi); r.top += scale(5, c.dpi);
                if let Some(Some(image)) = c.button_images.get(index) {
                    let image_rect = Rect { left: r.left, top: r.top, right: r.left + scale(24, c.dpi),
                        bottom: r.top + scale(24, c.dpi) };
                    draw_image(dc, image, image_rect, false);
                    r.left += scale(28, c.dpi);
                }
                if contrast { SetTextColor(dc, GetSysColor(18)); }
                draw(dc, label, &mut r, DT_END_ELLIPSIS | DT_NOPREFIX);
            }
            if old_font != 0 { SelectObject(dc, old_font); }
            EndPaint(hwnd, &paint);
            0
        }
        WM_MOUSEMOVE => {
            if GetCapture() == hwnd {
                let mut point = Point { x: 0, y: 0 };
                if GetCursorPos(&mut point) != 0 {
                    let c = &mut *ptr;
                    let x = c.drag_base_x.saturating_add(point.x.saturating_sub(c.drag_x));
                    c.x = x;
                    let y = c.y;
                    let _ = c;
                    SetWindowPos(hwnd, -1, x, y, 0, 0, SWP_NOACTIVATE | 0x1);
                }
                return 0;
            }
            let c = &mut *ptr;
            if !c.hover {
                c.hover = true;
                c.hover_since = Some(Instant::now());
                let mut track = Track { size: std::mem::size_of::<Track>() as u32, flags: 2, hwnd, hover_time: 0 };
                let _ = c;
                KillTimer(hwnd, 2);
                TrackMouseEvent(&mut track);
            }
            0
        }
        WM_MOUSELEAVE => {
            let c = &mut *ptr;
            c.hover = false;
            if let (Some(since), Some(deadline)) = (c.hover_since.take(), c.deadline) {
                c.deadline = deadline.checked_add(since.elapsed());
            }
            let delay = c.deadline.map(|deadline| deadline.saturating_duration_since(Instant::now())
                .as_millis().clamp(1, u32::MAX as u128) as u32);
            let _ = c;
            if let Some(delay) = delay { SetTimer(hwnd, 2, delay, null()); }
            0
        }
        WM_LBUTTONDOWN => {
            let mut point = Point { x: 0, y: 0 };
            if GetCursorPos(&mut point) != 0 { (*ptr).drag_x = point.x; (*ptr).drag_base_x = (*ptr).x; }
            SetCapture(hwnd); 0
        }
        WM_LBUTTONUP => {
            let x = (lp as u32 & 0xffff) as i16 as i32;
            let y = ((lp as u32 >> 16) & 0xffff) as i16 as i32;
            let c = &*ptr;
            let data = c.data.clone();
            let edit = c.edit;
            let combo = c.combo;
            let dpi = c.dpi;
            let width = c.width;
            let drag_x = c.drag_x;
            let mut point = Point { x: 0, y: 0 };
            GetCursorPos(&mut point);
            let mut status = 0;
            let mut invoke = data.launch.clone();
            let drag = point.x - drag_x;
            if drag >= scale(80, dpi) { status = 2; }
            else if drag.abs() >= scale(20, dpi) { status = 0; }
            else if x >= width - scale(44, dpi) && y < scale(42, dpi) { status = 2; }
            else if y >= scale(button_top(&data), dpi) {
                for (index, (_, args, _, _)) in data.buttons.iter().enumerate() {
                    let r = button_rect(index, data.buttons.len(), 360, button_top(&data));
                    if x >= scale(r.left, dpi) && x < scale(r.right, dpi) && y >= scale(r.top, dpi)
                        && y < scale(r.bottom, dpi) { invoke = args.clone(); status = 1; break; }
                }
            } else if (edit == 0 && combo == 0) || y < scale(input_top(&data) - 8, dpi) { status = 1; }
            ReleaseCapture();
            if GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Card != ptr { return 0; }
            if status == 1 {
                let mut inputs = Vec::new();
                if let Some((id, _)) = &data.input {
                    if edit != 0 {
                        let mut value = vec![0u16; 1024];
                        let n = GetWindowTextW(edit, value.as_mut_ptr(), value.len() as i32);
                        if n >= 0 { inputs.push((id.clone(), String::from_utf16_lossy(&value[..n as usize]))); }
                    }
                }
                if let Some((id, choices)) = &data.selection {
                    if combo != 0 {
                        let index = SendMessageW(combo, 0x147, 0, 0);
                        if index >= 0 {
                            if let Some((value, _)) = choices.get(index as usize) { inputs.push((id.clone(), value.clone())); }
                        }
                    }
                }
                if crate::toasts::activate_item(&data.app, &data.id, &invoke, &inputs).is_err() { return 0; }
            }
            if GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Card != ptr { return 0; }
            let report = if status != 0 && !(*ptr).reported { (*ptr).reported = true; true } else { false };
            if report { receipt(&data, status); stop_sound_for(&data.id); DestroyWindow(hwnd); }
            else if (*ptr).x != (*ptr).final_x { SetTimer(hwnd, 1, 50, null()); }
            0
        }
        WM_MOUSEACTIVATE => {
            let edit = (*ptr).edit;
            let combo = (*ptr).combo;
            if edit != 0 || combo != 0 {
                let previous = GetForegroundWindow();
                if GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Card != ptr { return 3; }
                (*ptr).previous_foreground = previous;
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (style & !WS_EX_NOACTIVATE) as isize);
                SetForegroundWindow(hwnd);
                SetFocus(if edit != 0 { edit } else { combo });
                1
            } else { 3 }
        }
        WM_TIMER => {
            let c = &mut *ptr;
            let mut move_to = None;
            if wp == 1 && c.x != c.final_x {
                let step = scale(8, c.dpi);
                c.x = if c.x > c.final_x { (c.x - step).max(c.final_x) }
                    else { (c.x + step).min(c.final_x) };
                move_to = Some((c.x, c.y));
            }
            let slide_done = wp == 1 && c.x == c.final_x;
            let mut expired = None;
            if wp == 2 && !c.hover && c.deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                if !c.reported { c.reported = true; expired = Some(c.data.clone()); }
            }
            let _ = c;
            if slide_done { KillTimer(hwnd, 1); }
            if let Some((x, y)) = move_to { SetWindowPos(hwnd, -1, x, y, 0, 0, SWP_NOACTIVATE | 0x1); }
            if let Some(data) = expired { KillTimer(hwnd, 2); receipt(&data, 3); stop_sound_for(&data.id); DestroyWindow(hwnd); }
            0
        }
        WM_CLOSE => {
            let data = (*ptr).data.clone();
            let report = !(*ptr).reported;
            (*ptr).reported = true;
            if report { receipt(&data, 2); }
            stop_sound_for(&data.id);
            DestroyWindow(hwnd);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
unsafe fn draw(dc: Hdc, text: &str, rect: &mut Rect, flags: u32) {
    let words = wide(text);
    DrawTextW(dc, words.as_ptr(), -1, rect, flags | if rtl() { DT_RTLREADING } else { 0 });
}

fn run(receiver: Receiver<Event>, ready: mpsc::SyncSender<Result<(), String>>, thread_id: Arc<AtomicU32>, emit: Sender<Event>) {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class_name = wide("RustyShellToastBanner");
        let class = WndClass { size: std::mem::size_of::<WndClass>() as u32, style: 0, proc: window_proc,
            cls_extra: 0, wnd_extra: 0, instance, icon: 0, cursor: 0, background: 0, menu_name: null(),
            class_name: class_name.as_ptr(), icon_small: 0 };
        if RegisterClassExW(&class) == 0 { let _ = ready.send(Err("toast window class registration failed".into())); return; }
        let mut msg: Msg = std::mem::zeroed();
        PeekMessageW(&mut msg, 0, 0, 0, 0);
        thread_id.store(GetCurrentThreadId(), Ordering::Release);
        let _ = ready.send(Ok(()));
        let mut windows: HashMap<(u32, String), Hwnd> = HashMap::new();
        let mut pending: Vec<(u32, BannerData, u32)> = Vec::new();
        let mut next_order = 0u64;
        let mut running = true;
        while running {
            while let Ok(event) = receiver.try_recv() {
                match event {
                    Event::New { slot, data, duration_ms } => pending.push((slot, data, duration_ms)),
                    Event::Image { slot, id, revision, kind, image } => {
                        if let Some(hwnd) = windows.get(&(slot, id)) {
                            if let Some(c) = card(*hwnd) {
                                if c.order != revision { continue; }
                                match kind {
                                    ImageKind::AppIcon => c.app_icon_image = Some(image),
                                    ImageKind::Logo => c.logo_image = Some(image),
                                    ImageKind::Hero => c.hero_image = Some(image),
                                    ImageKind::Button(index) => if let Some(entry) = c.button_images.get_mut(index) {
                                        *entry = Some(image);
                                    },
                                }
                                let _ = c;
                                InvalidateRect(*hwnd, null(), 0);
                            }
                        }
                    }
                    Event::Empty { slot } => {
                        pending.retain(|x| x.0 != slot);
                        let keys: Vec<_> = windows.keys().filter(|(number, _)| *number == slot).cloned().collect();
                        for key in keys { if let Some(hwnd) = windows.remove(&key) { stop_sound_for(&key.1); DestroyWindow(hwnd); } }
                    },
                    Event::Failed { app, id } => { let _ = crate::toasts::report_status(&app, &id, 5); },
                    Event::Stop => running = false,
                }
            }
            while !pending.is_empty() {
                let (slot, data, duration) = pending.remove(0);
                if let Some(previous) = windows.remove(&(slot, data.id.clone())) {
                    stop_sound_for(&data.id); DestroyWindow(previous);
                }
                    let mut work = Rect::default(); SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut Rect).cast(), 0);
                    let dpi = GetDpiForSystem().max(96);
                    let width = scale(360, dpi);
                    let height = scale(button_top(&data) + button_rows(data.buttons.len()) * 40 + 2, dpi);
                    if height > work.bottom - work.top - scale(24, dpi) {
                        let _ = crate::toasts::report_status(&data.app, &data.id, 5);
                        continue;
                    }
                    let occupied: i32 = windows.values().filter_map(|hwnd| card(*hwnd).map(|c| c.height + scale(8, dpi))).sum();
                    let y = work.bottom - scale(12, dpi) - height - occupied;
                    if y < work.top + scale(12, dpi) { pending.insert(0, (slot, data, duration)); break; }
                    let final_x = work.right - width - scale(12, dpi);
                    let mut min_seconds = 5u32;
                    SystemParametersInfoW(SPI_GETMESSAGEDURATION, 0, (&mut min_seconds as *mut u32).cast(), 0);
                    let stay = matches!(data.scenario.to_ascii_lowercase().as_str(), "reminder" | "alarm" | "incomingcall");
                    let deadline = (!stay).then(|| {
                        Instant::now() + Duration::from_millis((duration as u64).max(min_seconds as u64 * 1000).max(5000))
                    });
                    let failed_key = (data.app.clone(), data.id.clone());
                    let button_count = data.buttons.len();
                    next_order = next_order.wrapping_add(1);
                    let mut state = Some(Box::new(Card { slot, order: next_order, data, deadline, hover: false,
                        hover_since: None, reported: false,
                        edit: 0, combo: 0, font: 0, dpi, x: final_x + scale(40, dpi), final_x, y, width, height,
                        drag_x: 0, drag_base_x: 0, previous_foreground: 0,
                        app_icon_image: None, logo_image: None, hero_image: None,
                        button_images: std::iter::repeat_with(|| None).take(button_count).collect() }));
                    let content = &state.as_ref().unwrap().data;
                    let accessible = format!("{}: {}. {}. {}", content.source, content.title,
                        content.body, content.attribution);
                    let title = wide(&accessible.chars().take(2048).collect::<String>());
                    let hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED
                        | if rtl() { WS_EX_RTLREADING } else { 0 }, class_name.as_ptr(), title.as_ptr(),
                        WS_POPUP | WS_VISIBLE, final_x + scale(40, dpi), y, width, height, 0, 0, instance,
                        (&mut state as *mut Option<Box<Card>>).cast());
                    if hwnd != 0 {
                        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Card;
                        if ptr.is_null() { DestroyWindow(hwnd); continue; }
                        (*ptr).dpi = GetDpiForWindow(hwnd).max(96);
                        (*ptr).font = system_font((*ptr).dpi);
                        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                        if (*ptr).data.input.is_some() {
                            let edit_class = wide("EDIT");
                            let edit = CreateWindowExW(
                                0, edit_class.as_ptr(), null(), WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL,
                                scale(16, dpi), scale(input_top(&(*ptr).data), dpi), width - scale(32, dpi),
                                scale(30, dpi), hwnd, 0, instance, null_mut());
                            (*ptr).edit = edit;
                            let hint = (*ptr).data.input.as_ref().map(|x| x.1.clone());
                            if let Some(hint) = hint {
                                SendMessageW(edit, 0x1501, 1, wide(&hint).as_ptr() as isize);
                            }
                            if (*ptr).font != 0 { SendMessageW(edit, 0x30, (*ptr).font as usize, 1); }
                        }
                        if let Some((_, choices)) = &(*ptr).data.selection {
                            let choices = choices.clone();
                            let class = wide("COMBOBOX");
                            let top = input_top(&(*ptr).data) + if (*ptr).edit != 0 { 40 } else { 0 };
                            let combo = CreateWindowExW(0, class.as_ptr(), null(),
                                WS_CHILD | WS_VISIBLE | WS_VSCROLL | CBS_DROPDOWNLIST,
                                scale(16, dpi), scale(top, dpi), width - scale(32, dpi), scale(200, dpi),
                                hwnd, 0, instance, null_mut());
                            (*ptr).combo = combo;
                            for (_, label) in choices { SendMessageW(combo, 0x143, 0, wide(&label).as_ptr() as isize); }
                            if !(*ptr).data.selection.as_ref().is_none_or(|(_, values)| values.is_empty()) {
                                SendMessageW(combo, 0x14e, 0, 0);
                            }
                            if (*ptr).font != 0 { SendMessageW(combo, 0x30, (*ptr).font as usize, 1); }
                        }
                        let sound = (*ptr).data.clone();
                        let images = sound.clone();
                        ShowWindow(hwnd, SW_SHOWNOACTIVATE); SetTimer(hwnd, 1, 50, null());
                        NotifyWinEvent(2, hwnd, 0, 0);
                        if let Some(deadline) = (*ptr).deadline {
                            let delay = deadline.saturating_duration_since(Instant::now()).as_millis()
                                .clamp(1, u32::MAX as u128) as u32;
                            SetTimer(hwnd, 2, delay, null());
                        }
                        play_sound(&sound);
                        windows.insert((slot, (*ptr).data.id.clone()), hwnd);
                        request_images(images, slot, (*ptr).order, emit.clone(), thread_id.clone());
                    } else {
                        let _ = crate::toasts::report_status(&failed_key.0, &failed_key.1, 5);
                    }
            }
            if !running { break; }
            let result = GetMessageW(&mut msg, 0, 0, 0);
            if result <= 0 { running = false; continue; }
            TranslateMessage(&msg); DispatchMessageW(&msg);
            windows.retain(|_, hwnd| GetWindowLongPtrW(*hwnd, GWLP_USERDATA) != 0);
            let mut work = Rect::default();
            SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut Rect).cast(), 0);
            let dpi = GetDpiForSystem().max(96);
            let mut ordered = windows.iter().map(|(key, hwnd)| (key.clone(), *hwnd)).collect::<Vec<_>>();
            ordered.sort_by_key(|(_, hwnd)| card(*hwnd).map(|c| c.order).unwrap_or(u64::MAX));
            let mut bottom = work.bottom - scale(12, dpi);
            for (_, hwnd) in ordered {
                let Some(c) = card(hwnd) else { continue };
                let y = bottom - c.height;
                bottom = y - scale(8, dpi);
                if c.y != y {
                    c.y = y;
                    let x = c.x;
                    let width = c.width;
                    let height = c.height;
                    let _ = c;
                    SetWindowPos(hwnd, -1, x, y, width, height, SWP_NOACTIVATE);
                }
            }
        }
        for (_, hwnd) in windows { KillTimer(hwnd, 1); KillTimer(hwnd, 2); DestroyWindow(hwnd); }
        stop_sound(); UnregisterClassW(class_name.as_ptr(), instance);
    }
}
