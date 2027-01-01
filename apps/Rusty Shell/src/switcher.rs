//! A small GDI and DWM window switcher owned by our shell.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::sync::OnceLock;

type Hwnd = isize;
type Bool = i32;

const GW_OWNER: u32 = 4;
const GWL_EXSTYLE: i32 = -20;
const GWLP_USERDATA: i32 = -21;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const WS_EX_APPWINDOW: u32 = 0x40000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const GWL_STYLE: i32 = -16;
const WS_MAXIMIZEBOX: u32 = 0x10000;
const WS_THICKFRAME: u32 = 0x40000;
const DWMWA_CLOAKED: u32 = 14;
const WM_PAINT: u32 = 15;
const WM_NCDESTROY: u32 = 0x82;
const WM_KEYDOWN: u32 = 0x100;
const WM_SYSKEYDOWN: u32 = 0x104;
const WM_KEYUP: u32 = 0x101;
const WM_SYSKEYUP: u32 = 0x105;
const WM_LBUTTONUP: u32 = 0x202;
const WM_LBUTTONDOWN: u32 = 0x201;
const WM_CHAR: u32 = 0x102;
const WM_MBUTTONUP: u32 = 0x208;
const WM_MOUSEWHEEL: u32 = 0x20a;
const WM_TIMER: u32 = 0x113;
const VK_MENU: i32 = 18;
const VK_SHIFT: i32 = 16;
const VK_TAB: usize = 9;
const VK_ESCAPE: usize = 27;
const VK_LEFT: usize = 37;
const VK_UP: usize = 38;
const VK_RIGHT: usize = 39;
const VK_DOWN: usize = 40;
const GCLP_HICON: i32 = -14;
const GCLP_HICONSM: i32 = -34;
const WM_GETICON: u32 = 0x7f;
const DT_SINGLELINE: u32 = 0x20;
const DT_END_ELLIPSIS: u32 = 0x8000;
const DT_VCENTER: u32 = 4;
const SW_RESTORE: i32 = 9;
const WM_CLOSE: u32 = 0x10;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct Paint { hdc: isize, erase: Bool, paint: Rect, restore: Bool, update: Bool, reserved: [u8; 32] }
#[repr(C)]
struct WndClass {
    style: u32, proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>, extra_class: i32,
    extra_window: i32, instance: isize, icon: isize, cursor: isize, background: isize,
    menu_name: *const u16, class_name: *const u16,
}
#[repr(C, packed)]
struct ThumbnailProperties {
    flags: u32, destination: Rect, source: Rect, opacity: u8, visible: Bool, client_only: Bool,
}
#[repr(C)]
struct Size { width: i32, height: i32 }
#[repr(C)]
struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }
#[repr(C)]
struct HighContrast { size: u32, flags: u32, default_scheme: *mut u16 }
#[repr(C)]
struct LogFont { height: i32, width: i32, escapement: i32, orientation: i32, weight: i32,
    italic: u8, underline: u8, strike_out: u8, char_set: u8, out_precision: u8,
    clip_precision: u8, quality: u8, pitch_and_family: u8, face: [u16; 32] }

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> Bool, param: isize) -> Bool;
    fn IsWindow(hwnd: Hwnd) -> Bool;
    fn IsWindowVisible(hwnd: Hwnd) -> Bool;
    fn IsWindowEnabled(hwnd: Hwnd) -> Bool;
    fn IsIconic(hwnd: Hwnd) -> Bool;
    fn GetWindow(hwnd: Hwnd, command: u32) -> Hwnd;
    fn GetPropW(hwnd: Hwnd, name: *const u16) -> isize;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
    fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    fn GetClassLongPtrW(hwnd: Hwnd, index: i32) -> usize;
    fn GetClassNameW(hwnd: Hwnd, name: *mut u16, limit: i32) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, text: *mut u16, limit: i32) -> i32;
    fn GetAncestor(hwnd: Hwnd, flags: u32) -> Hwnd;
    fn GetLastActivePopup(hwnd: Hwnd) -> Hwnd;
    fn GetCursorPos(point: *mut Point) -> Bool;
    fn MonitorFromPoint(point: Point, flags: u32) -> isize;
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> Bool;
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindowRect(hwnd: Hwnd, rect: *mut Rect) -> Bool;
    fn IsHungAppWindow(hwnd: Hwnd) -> Bool;
    fn ShowWindowAsync(hwnd: Hwnd, command: i32) -> Bool;
    fn SwitchToThisWindow(hwnd: Hwnd, alt_tab: Bool);
    fn AttachThreadInput(from: u32, to: u32, attach: Bool) -> Bool;
    fn GetWindowThreadProcessId(hwnd: Hwnd, process: *mut u32) -> u32;
    fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
    fn SetWindowTextW(hwnd: Hwnd, text: *const u16) -> Bool;
    fn NotifyWinEvent(event: u32, hwnd: Hwnd, object: i32, child: i32);
    fn ShowWindow(hwnd: Hwnd, command: i32) -> Bool;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, width: i32, height: i32, flags: u32) -> Bool;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: isize) -> Bool;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32,
        width: i32, height: i32, parent: Hwnd, menu: isize, instance: isize, param: *const c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> Bool;
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> isize;
    fn BeginPaint(hwnd: Hwnd, paint: *mut Paint) -> isize;
    fn EndPaint(hwnd: Hwnd, paint: *const Paint) -> Bool;
    fn FillRect(dc: isize, rect: *const Rect, brush: isize) -> i32;
    fn DrawTextW(dc: isize, text: *const u16, length: i32, rect: *mut Rect, flags: u32) -> i32;
    fn DrawIconEx(dc: isize, x: i32, y: i32, icon: isize, width: i32, height: i32, step: u32, brush: isize, flags: u32) -> Bool;
    fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: Bool) -> Bool;
    fn UpdateWindow(hwnd: Hwnd) -> Bool;
    fn PostMessageW(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> Bool;
    fn SendMessageCallbackW(hwnd: Hwnd, message: u32, wp: usize, lp: isize,
        callback: unsafe extern "system" fn(Hwnd, u32, usize, isize), data: usize) -> Bool;
    fn SetTimer(hwnd: Hwnd, id: usize, delay: u32, callback: *const c_void) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> Bool;
    fn GetMessageW(message: *mut Msg, hwnd: Hwnd, first: u32, last: u32) -> i32;
    fn TranslateMessage(message: *const Msg) -> Bool;
    fn DispatchMessageW(message: *const Msg) -> isize;
    fn GetSysColor(index: i32) -> u32;
    fn GetDpiForWindow(hwnd: Hwnd) -> u32;
    fn SystemParametersInfoW(action: u32, parameter: u32, data: *mut c_void, flags: u32) -> Bool;
    fn SystemParametersInfoForDpi(action: u32, parameter: u32, data: *mut c_void, flags: u32, dpi: u32) -> Bool;
    fn SetWindowsHookExW(kind: i32, callback: unsafe extern "system" fn(i32, usize, isize) -> isize,
        module: isize, thread: u32) -> isize;
    fn CallNextHookEx(hook: isize, code: i32, wp: usize, lp: isize) -> isize;
    fn UnhookWindowsHookEx(hook: isize) -> Bool;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(key: isize, subkey: *const u16, value: *const u16, flags: u32,
        kind: *mut u32, data: *mut c_void, bytes: *mut u32) -> i32;
}
#[repr(C)]
struct Msg { hwnd: Hwnd, message: u32, wp: usize, lp: isize, time: u32, point: Point, private: u32 }
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentThreadId() -> u32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateSolidBrush(color: u32) -> isize;
    fn DeleteObject(object: isize) -> Bool;
    fn SetTextColor(dc: isize, color: u32) -> u32;
    fn SetBkMode(dc: isize, mode: i32) -> i32;
    fn CreateCompatibleDC(dc: isize) -> isize;
    fn CreateCompatibleBitmap(dc: isize, width: i32, height: i32) -> isize;
    fn SelectObject(dc: isize, object: isize) -> isize;
    fn BitBlt(destination: isize, x: i32, y: i32, width: i32, height: i32,
        source: isize, source_x: i32, source_y: i32, operation: u32) -> Bool;
    fn DeleteDC(dc: isize) -> Bool;
    fn CreateFontIndirectW(font: *const LogFont) -> isize;
    fn SaveDC(dc: isize) -> i32;
    fn RestoreDC(dc: isize, saved: i32) -> Bool;
    fn IntersectClipRect(dc: isize, left: i32, top: i32, right: i32, bottom: i32) -> i32;
}
#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *mut c_void, size: u32) -> i32;
    fn DwmSetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *const c_void, size: u32) -> i32;
    fn DwmRegisterThumbnail(destination: Hwnd, source: Hwnd, thumbnail: *mut isize) -> i32;
    fn DwmUnregisterThumbnail(thumbnail: isize) -> i32;
    fn DwmUpdateThumbnailProperties(thumbnail: isize, properties: *const ThumbnailProperties) -> i32;
    fn DwmQueryThumbnailSourceSize(thumbnail: isize, size: *mut Size) -> i32;
}

static RECENT: Mutex<Vec<Hwnd>> = Mutex::new(Vec::new());
static DELETED_TABS: Mutex<Vec<Hwnd>> = Mutex::new(Vec::new());
static ACTIVE: AtomicIsize = AtomicIsize::new(0);
static PICKER: AtomicIsize = AtomicIsize::new(0);
static PICKER_CLASS: OnceLock<bool> = OnceLock::new();
static SWITCHER_CLASS: OnceLock<bool> = OnceLock::new();
static SWITCHER_WINDOW: AtomicIsize = AtomicIsize::new(0);
static KEY_HOOK: AtomicIsize = AtomicIsize::new(0);
static ICON_GENERATION: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn key_hook(code: i32, wp: usize, lp: isize) -> isize {
    if code >= 0 && matches!(wp as u32, WM_KEYUP | WM_SYSKEYUP) && lp != 0 {
        let vk = std::ptr::read_unaligned(lp as *const u32);
        let hwnd = ACTIVE.load(Ordering::Relaxed);
        if vk == VK_MENU as u32 && hwnd != 0 { PostMessageW(hwnd, WM_SYSKEYUP, VK_MENU as usize, 0); }
    }
    CallNextHookEx(KEY_HOOK.load(Ordering::Relaxed), code, wp, lp)
}

unsafe extern "system" fn icon_reply(source: Hwnd, _message: u32, data: usize, result: isize) {
    if result == 0 || data != ICON_GENERATION.load(Ordering::Relaxed) { return; }
    let hwnd = ACTIVE.load(Ordering::Relaxed);
    if hwnd == 0 { return; }
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    if ptr.is_null() { return; }
    let state = &mut *ptr;
    if let Some(card) = state.cards.iter_mut().find(|card| card.hwnd == source) {
        card.icon = result;
        InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

const LAYOUTS: [&[(i32, i32, i32, i32)]; 6] = [
    &[(0, 0, 6, 12), (6, 0, 12, 12)],
    &[(0, 0, 8, 12), (8, 0, 12, 12)],
    &[(0, 0, 6, 12), (6, 0, 12, 6), (6, 6, 12, 12)],
    &[(0, 0, 6, 6), (6, 0, 12, 6), (0, 6, 6, 12), (6, 6, 12, 12)],
    &[(0, 0, 4, 12), (4, 0, 8, 12), (8, 0, 12, 12)],
    &[(0, 0, 3, 12), (3, 0, 9, 12), (9, 0, 12, 12)],
];

/// `origin`: where the pointer was, on the button that asked for it. `away`: since when it is neither there nor here.
struct Picker { receiver: Hwnd, target: Hwnd, origin: Point, away: Option<std::time::Instant> }

pub fn layout_zone(layout: usize, zone: usize, work: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let &(left, top, right, bottom) = LAYOUTS.get(layout)?.get(zone)?;
    let (wx, wy, wr, wb) = work;
    let width = wr - wx;
    let height = wb - wy;
    Some((wx + width * left / 12, wy + height * top / 12,
        wx + width * right / 12, wy + height * bottom / 12))
}

fn picker_hit(x: i32, y: i32) -> Option<(usize, usize)> {
    if x < 8 || y < 8 { return None; }
    let column = (x - 8) / 82;
    let row = (y - 8) / 64;
    if !(0..3).contains(&column) || !(0..2).contains(&row) { return None; }
    let layout = (row * 3 + column) as usize;
    let local_x = (x - 8) % 82;
    let local_y = (y - 8) % 64;
    if local_x >= 72 || local_y >= 52 { return None; }
    let grid_x = local_x * 12 / 72;
    let grid_y = local_y * 12 / 52;
    LAYOUTS[layout].iter().position(|&(left, top, right, bottom)|
        grid_x >= left && grid_x < right && grid_y >= top && grid_y < bottom).map(|zone| (layout, zone))
}

unsafe fn paint_picker(hwnd: Hwnd) {
    let mut data: Paint = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut data);
    if dc == 0 { return; }
    let background = CreateSolidBrush(0x202020);
    let zone = CreateSolidBrush(0x806030);
    FillRect(dc, &Rect { left: 0, top: 0, right: 260, bottom: 140 }, background);
    for (layout, parts) in LAYOUTS.iter().enumerate() {
        let x = 8 + (layout % 3) as i32 * 82;
        let y = 8 + (layout / 3) as i32 * 64;
        for &(left, top, right, bottom) in *parts {
            let rect = Rect { left: x + left * 72 / 12 + 2, top: y + top * 52 / 12 + 2,
                right: x + right * 72 / 12 - 2, bottom: y + bottom * 52 / 12 - 2 };
            FillRect(dc, &rect, zone);
        }
    }
    DeleteObject(zone);
    DeleteObject(background);
    EndPaint(hwnd, &data);
}

unsafe extern "system" fn picker_proc(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> isize {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Picker;
    match message {
        WM_PAINT => { paint_picker(hwnd); 0 }
        // the notice that the pointer left the button doesn't come when it leaves through here, or the window changed
        WM_TIMER if !ptr.is_null() => {
            let picker = &mut *ptr;
            let (mut point, mut own) = (Point::default(), Rect::default());
            GetCursorPos(&mut point);
            GetWindowRect(hwnd, &mut own);
            let inside = point.x >= own.left - 12 && point.x < own.right + 12 && point.y >= own.top - 24 && point.y < own.bottom + 12;
            let button = (point.x - picker.origin.x).abs() < 30 && (point.y - picker.origin.y).abs() < 24;
            if IsWindowVisible(picker.target) == 0 || IsIconic(picker.target) != 0 { DestroyWindow(hwnd); return 0; }
            if inside || button { picker.away = None; return 0; }
            if picker.away.get_or_insert_with(std::time::Instant::now).elapsed().as_millis() > 300 { DestroyWindow(hwnd); }
            0
        }
        WM_LBUTTONUP if !ptr.is_null() => {
            let picker = &*ptr;
            if let Some((layout, zone)) = picker_hit(lp as i16 as i32, (lp >> 16) as i16 as i32) {
                PostMessageW(picker.receiver, super::WM_APP_SNAP_PICK, layout * 4 + zone, picker.target);
            }
            DestroyWindow(hwnd);
            0
        }
        WM_NCDESTROY => {
            PICKER.store(0, Ordering::Relaxed);
            if !ptr.is_null() { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); drop(Box::from_raw(ptr)); }
            DefWindowProcW(hwnd, message, wp, lp)
        }
        _ => DefWindowProcW(hwnd, message, wp, lp),
    }
}

pub fn snap_hit_test(receiver: Hwnd, target: Hwnd, entering: bool) {
    if !entering {
        let current = PICKER.load(Ordering::Relaxed);
        if current != 0 {
            let ptr = unsafe { GetWindowLongPtrW(current, GWLP_USERDATA) } as *mut Picker;
            if !ptr.is_null() && (target == 0 || unsafe { (*ptr).target } == target) {
                unsafe { DestroyWindow(current); }
            }
        }
        return;
    }
    if receiver == 0 || target == 0 || unsafe { IsWindowVisible(target) } == 0
        || unsafe { IsWindowEnabled(target) } == 0 { return; }
    let style = unsafe { GetWindowLongPtrW(target, GWL_STYLE) } as u32;
    if style & (WS_MAXIMIZEBOX | WS_THICKFRAME) != (WS_MAXIMIZEBOX | WS_THICKFRAME) { return; }
    let mut arranging = 0i32;
    if unsafe { SystemParametersInfoW(0x82, 0, (&mut arranging as *mut i32).cast(), 0) } == 0
        || arranging == 0 { return; }
    let mut point = Point::default();
    if unsafe { GetCursorPos(&mut point) } == 0 { return; }
    let current = PICKER.load(Ordering::Relaxed);
    if current != 0 {
        let ptr = unsafe { GetWindowLongPtrW(current, GWLP_USERDATA) } as *mut Picker;
        if ptr.is_null() { return; }
        let picker = unsafe { &mut *ptr };
        if target == picker.target { return; }
        unsafe { DestroyWindow(current); }
    }
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let class = wide("RustyShellSnapPicker");
    let registered = PICKER_CLASS.get_or_init(|| {
        let wc = WndClass { style: 0, proc: Some(picker_proc), extra_class: 0, extra_window: 0, instance,
            icon: 0, cursor: 0, background: 0, menu_name: std::ptr::null(), class_name: class.as_ptr() };
        unsafe { RegisterClassW(&wc) != 0 }
    });
    if !*registered { return; }
    let width = 260;
    let height = 140;
    let monitor = unsafe { MonitorFromPoint(point, 2) };
    let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32,
        monitor: Rect::default(), work: Rect::default(), flags: 0 };
    if monitor == 0 || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 { return; }
    let x = point.x.clamp(info.work.left, (info.work.right - width).max(info.work.left));
    let y = (point.y + 18).clamp(info.work.top, (info.work.bottom - height).max(info.work.top));
    let hwnd = unsafe { CreateWindowExW(0x0800_0088, class.as_ptr(), std::ptr::null(), 0x8000_0000,
        x, y, width, height, 0, 0, instance, std::ptr::null()) };
    if hwnd == 0 { return; }
    let picker = Box::new(Picker { receiver, target, origin: point, away: None });
    unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(picker) as isize); ShowWindow(hwnd, 4); SetTimer(hwnd, 1, 100, std::ptr::null()); }
    PICKER.store(hwnd, Ordering::Relaxed);
}

pub fn close_snap_picker() {
    let hwnd = PICKER.load(Ordering::Relaxed);
    if hwnd != 0 { unsafe { DestroyWindow(hwnd); } }
}

pub fn shutdown() {
    close_snap_picker();
    let hwnd = SWITCHER_WINDOW.swap(0, Ordering::Relaxed);
    if hwnd != 0 { unsafe { DestroyWindow(hwnd); } }
    if SWITCHER_CLASS.get() == Some(&true) {
        unsafe { UnregisterClassW(wide("RustyShellSwitcher").as_ptr(), GetModuleHandleW(std::ptr::null())); }
    }
}

pub fn forward_hotkey(id: usize) -> bool {
    let hwnd = ACTIVE.load(Ordering::Relaxed);
    if hwnd == 0 { return false; }
    if matches!(id, 11 | 14 | 15) { unsafe { PostMessageW(hwnd, WM_KEYDOWN, VK_TAB, 0); } }
    true
}

pub fn note_foreground(hwnd: Hwnd) {
    if hwnd == 0 { return; }
    if let Ok(mut recent) = RECENT.lock() {
        recent.retain(|&old| old != hwnd);
        recent.insert(0, hwnd);
        recent.truncate(256);
    }
}

struct Card { hwnd: Hwnd, title: Vec<u16>, icon: isize, thumbnail: isize }

pub enum DesktopChoice { Switch(usize), New, Close(usize), Rename(usize, String), Move(Hwnd, usize) }

pub fn note_taskbar_tab(hwnd: Hwnd, present: bool) {
    if let Ok(mut tabs) = DELETED_TABS.lock() {
        tabs.retain(|&old| old != hwnd);
        if !present { tabs.push(hwnd); }
    }
}

#[derive(Clone, Copy)]
struct WindowFacts { visible: bool, owned: bool, tool: bool, app: bool, no_activate: bool,
    cloaked: u32, deleted_tab: bool, own_process: bool, empty_frame: bool, active_popup: bool,
    allow_shell_cloak: bool }

fn eligible(facts: WindowFacts) -> bool {
    facts.visible && !facts.no_activate && !facts.deleted_tab && !facts.own_process && !facts.empty_frame
        && (facts.cloaked == 0 || (facts.allow_shell_cloak && facts.cloaked == 2))
        && ((!facts.owned && !facts.tool) || facts.app || facts.active_popup)
}
struct State {
    cards: Vec<Card>, selected: usize, task_view: bool, original: Hwnd, width: i32, height: i32,
    names: Vec<String>, active_desktop: usize, choice: Option<DesktopChoice>, sticky: bool,
    deadline: std::time::Instant, finished: bool, before: Hwnd, scroll_rows: usize,
    drag_card: Option<usize>, edit: Option<(usize, String)>, dpi: u32,
}

fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() }
fn scale(value: i32, dpi: u32) -> i32 { ((value as i64 * dpi as i64) / 96).clamp(1, i32::MAX as i64) as i32 }
fn palette() -> (u32, u32, u32, u32, u32) {
    let mut contrast = HighContrast { size: std::mem::size_of::<HighContrast>() as u32,
        flags: 0, default_scheme: std::ptr::null_mut() };
    if unsafe { SystemParametersInfoW(0x42, contrast.size, (&mut contrast as *mut HighContrast).cast(), 0) } != 0
        && contrast.flags & 1 != 0 {
        return unsafe { (GetSysColor(5), GetSysColor(5), GetSysColor(13), GetSysColor(8), GetSysColor(14)) };
    }
    let mut light = 1u32;
    let mut bytes = 4u32;
    let _ = unsafe { RegGetValueW(0x8000_0001u32 as i32 as isize,
        wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
        wide("AppsUseLightTheme").as_ptr(), 0x10, std::ptr::null_mut(),
        (&mut light as *mut u32).cast(), &mut bytes) };
    if light == 0 { (0x202020, 0x383838, 0x806030, 0xffffff, 0xffffff) }
    else { (0xf2f2f2, 0xffffff, 0xffbb77, 0x202020, 0x202020) }
}

pub fn show_all_desktops() -> bool {
    let mut filter = 1u32;
    let mut bytes = 4u32;
    let status = unsafe { RegGetValueW(0x8000_0001u32 as i32 as isize,
        wide(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced").as_ptr(),
        wide("VirtualDesktopAltTabFilter").as_ptr(), 0x10, std::ptr::null_mut(),
        (&mut filter as *mut u32).cast(), &mut bytes) };
    status == 0 && bytes == 4 && filter == 0
}
unsafe fn announce_selection(hwnd: Hwnd, state: &State) {
    if let Some(card) = state.cards.get(state.selected) {
        let mut title = card.title.clone();
        title.push(0);
        SetWindowTextW(hwnd, title.as_ptr());
        NotifyWinEvent(0x800c, hwnd, -4, 0);
    }
}
fn card_rect(index: usize, width: i32, task_view: bool, scroll_rows: usize, dpi: u32) -> Rect {
    let columns = ((width - scale(24, dpi)) / scale(224, dpi)).max(1) as usize;
    let column = (index % columns) as i32;
    let row = (index / columns) as i32 - scroll_rows as i32;
    let top = scale(if task_view { 76 } else { 20 }, dpi);
    let left = scale(12, dpi) + column * scale(224, dpi);
    let upper = top + row * scale(164, dpi);
    Rect { left, top: upper, right: left + scale(216, dpi), bottom: upper + scale(156, dpi) }
}
fn candidate(hwnd: Hwnd, active_popup: bool, allow_shell_cloak: bool) -> bool {
    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let mut process = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut process); }
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let mut cloak = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloak as *mut u32).cast(), 4) };
    let mut class = [0u16; 64];
    let count = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) } as usize;
    let frame_class = wide("ApplicationFrameWindow");
    eligible(WindowFacts { visible, owned: unsafe { GetWindow(hwnd, GW_OWNER) } != 0,
        tool: ex & WS_EX_TOOLWINDOW != 0, app: ex & WS_EX_APPWINDOW != 0,
        no_activate: ex & WS_EX_NOACTIVATE != 0, cloaked: cloak,
        deleted_tab: unsafe { GetPropW(hwnd, wide("ITaskList_Deleted").as_ptr()) } != 0
            || unsafe { GetPropW(hwnd, 0xa91busize as *const u16) } != 0
            || DELETED_TABS.lock().is_ok_and(|tabs| tabs.contains(&hwnd)),
        own_process: process == unsafe { GetCurrentProcessId() },
        empty_frame: class[..count] == frame_class[..frame_class.len() - 1] && unsafe { GetWindow(hwnd, 5) } == 0,
        active_popup, allow_shell_cloak })
}
unsafe extern "system" fn enumerate(hwnd: Hwnd, param: isize) -> Bool {
    let output = &mut *(param as *mut Vec<Hwnd>);
    let root = GetAncestor(hwnd, 3);
    if root != hwnd { return 1; }
    let mut popup = GetLastActivePopup(root);
    for _ in 0..8 {
        if popup == 0 || IsWindowVisible(popup) != 0 { break; }
        let next = GetLastActivePopup(popup);
        if next == popup { break; }
        popup = next;
    }
    let chosen = if popup != 0 && popup != root && candidate(popup, true, false) { popup } else { root };
    if candidate(chosen, chosen != root, false) && !output.contains(&chosen) { output.push(chosen); }
    1
}
fn icon_for(hwnd: Hwnd) -> isize {
    unsafe {
        let small = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        if small != 0 { return small as isize; }
        GetClassLongPtrW(hwnd, GCLP_HICON) as isize
    }
}
fn collect(excluded: &[Hwnd], other_desktops: &[Hwnd]) -> Vec<Card> {
    let mut handles = Vec::new();
    unsafe { EnumWindows(enumerate, (&mut handles as *mut Vec<Hwnd>) as isize); }
    for &hwnd in other_desktops {
        if !handles.contains(&hwnd) && candidate(hwnd, false, true) { handles.push(hwnd); }
    }
    if let Ok(recent) = RECENT.lock() {
        handles.sort_by_key(|hwnd| recent.iter().position(|old| old == hwnd).unwrap_or(usize::MAX));
    }
    handles.into_iter().filter(|hwnd| !excluded.contains(hwnd)).map(|hwnd| {
        let mut title = vec![0u16; 256];
        let count = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) }.max(0) as usize;
        title.truncate(count);
        Card { hwnd, title, icon: icon_for(hwnd), thumbnail: 0 }
    }).collect()
}
fn update_thumbnails(hwnd: Hwnd, state: &mut State) {
    for (index, card) in state.cards.iter_mut().enumerate() {
        if card.thumbnail == 0 {
            unsafe { DwmRegisterThumbnail(hwnd, card.hwnd, &mut card.thumbnail); }
        }
        if card.thumbnail == 0 { continue; }
        let box_rect = card_rect(index, state.width, state.task_view, state.scroll_rows, state.dpi);
        let mut source = Size { width: 0, height: 0 };
        unsafe { DwmQueryThumbnailSourceSize(card.thumbnail, &mut source); }
        let area = Rect { left: box_rect.left + scale(8, state.dpi), top: box_rect.top + scale(34, state.dpi),
            right: box_rect.right - scale(8, state.dpi), bottom: box_rect.bottom - scale(8, state.dpi) };
        let destination = if source.width > 0 && source.height > 0 {
            let aw = area.right - area.left;
            let ah = area.bottom - area.top;
            let (width, height) = if (source.width as i64) * (ah as i64) > (source.height as i64) * (aw as i64) {
                (aw, ((aw as i64 * source.height as i64) / source.width as i64) as i32)
            } else { (((ah as i64 * source.width as i64) / source.height as i64) as i32, ah) };
            let left = area.left + (aw - width) / 2;
            let top = area.top + (ah - height) / 2;
            Rect { left, top, right: left + width, bottom: top + height }
        } else { area };
        let clip_top = scale(if state.task_view { 76 } else { 20 }, state.dpi);
        let top = destination.top.max(clip_top);
        let bottom = destination.bottom.min(state.height);
        let visible = i32::from(top < bottom);
        let mut source_rect = Rect::default();
        let mut shown = destination;
        let mut flags = 1 | 4 | 8;
        if visible != 0 && (top != destination.top || bottom != destination.bottom)
            && source.width > 0 && source.height > 0 && destination.bottom > destination.top {
            let full = (destination.bottom - destination.top) as i64;
            source_rect = Rect { left: 0,
                top: (((top - destination.top) as i64 * source.height as i64) / full) as i32,
                right: source.width,
                bottom: (((bottom - destination.top) as i64 * source.height as i64) / full) as i32 };
            shown.top = top;
            shown.bottom = bottom;
            flags |= 2;
        }
        let properties = ThumbnailProperties {
            flags, destination: shown, source: source_rect, opacity: 255, visible, client_only: 0,
        };
        unsafe { DwmUpdateThumbnailProperties(card.thumbnail, &properties); }
    }
}
unsafe fn paint(hwnd: Hwnd, state: &State) {
    let mut data: Paint = std::mem::zeroed();
    let window_dc = BeginPaint(hwnd, &mut data);
    if window_dc == 0 { return; }
    let memory = CreateCompatibleDC(window_dc);
    let bitmap = if memory != 0 { CreateCompatibleBitmap(window_dc, state.width, state.height) } else { 0 };
    let old = if bitmap != 0 { SelectObject(memory, bitmap) } else { 0 };
    let dc = if old != 0 && old != -1 { memory } else { window_dc };
    let (back_color, normal_color, selected_color, text_color, selected_text) = palette();
    let background = CreateSolidBrush(back_color);
    let normal = CreateSolidBrush(normal_color);
    let selected = CreateSolidBrush(selected_color);
    FillRect(dc, &Rect { left: 0, top: 0, right: state.width, bottom: state.height }, background);
    SetBkMode(dc, 1);
    SetTextColor(dc, text_color);
    let mut font: LogFont = std::mem::zeroed();
    let font_handle = if SystemParametersInfoForDpi(0x1f, std::mem::size_of::<LogFont>() as u32,
        (&mut font as *mut LogFont).cast(), 0, state.dpi) != 0 { CreateFontIndirectW(&font) } else { 0 };
    let old_font = if font_handle != 0 { SelectObject(dc, font_handle) } else { 0 };
    if state.task_view {
        let step = scale(124, state.dpi);
        for index in 0..state.names.len().min(((state.width - scale(24, state.dpi)) / step).max(0) as usize) {
            let left = scale(12, state.dpi) + index as i32 * step;
            let rect = Rect { left, top: scale(12, state.dpi), right: left + scale(116, state.dpi),
                bottom: scale(60, state.dpi) };
            FillRect(dc, &rect, if index == state.active_desktop { selected } else { normal });
            SetTextColor(dc, if index == state.active_desktop { selected_text } else { text_color });
            let displayed = state.edit.as_ref().filter(|(editing, _)| *editing == index)
                .map_or(state.names[index].as_str(), |(_, title)| title.as_str());
            let title = wide(displayed);
            let mut text = Rect { left: rect.left + scale(8, state.dpi), top: rect.top,
                right: rect.right - scale(25, state.dpi), bottom: rect.bottom };
            DrawTextW(dc, title.as_ptr(), (title.len() - 1) as i32, &mut text, DT_SINGLELINE | DT_VCENTER);
            let close = ['×' as u16];
            let mut close_rect = Rect { left: rect.right - scale(22, state.dpi), top: rect.top,
                right: rect.right - scale(4, state.dpi), bottom: rect.bottom };
            DrawTextW(dc, close.as_ptr(), 1, &mut close_rect, DT_SINGLELINE | DT_VCENTER);
        }
        let new_x = scale(12, state.dpi) + state.names.len() as i32 * step;
        if new_x + scale(48, state.dpi) < state.width {
            let add = ['+' as u16];
            let mut rect = Rect { left: new_x, top: scale(12, state.dpi),
                right: new_x + scale(48, state.dpi), bottom: scale(60, state.dpi) };
            FillRect(dc, &rect, normal);
            DrawTextW(dc, add.as_ptr(), 1, &mut rect, DT_SINGLELINE | DT_VCENTER);
        }
    }
    let saved = SaveDC(dc);
    IntersectClipRect(dc, 0, scale(if state.task_view { 76 } else { 20 }, state.dpi), state.width, state.height);
    for (index, card) in state.cards.iter().enumerate() {
        let rect = card_rect(index, state.width, state.task_view, state.scroll_rows, state.dpi);
        if rect.bottom <= 0 || rect.top >= state.height { continue; }
        FillRect(dc, &rect, if index == state.selected { selected } else { normal });
        SetTextColor(dc, if index == state.selected { selected_text } else { text_color });
        if card.icon != 0 { DrawIconEx(dc, rect.left + scale(8, state.dpi), rect.top + scale(8, state.dpi),
            card.icon, scale(20, state.dpi), scale(20, state.dpi), 0, 0, 3); }
        let mut title = Rect { left: rect.left + scale(34, state.dpi), top: rect.top + scale(6, state.dpi),
            right: rect.right - scale(32, state.dpi), bottom: rect.top + scale(30, state.dpi) };
        DrawTextW(dc, card.title.as_ptr(), card.title.len() as i32, &mut title, DT_SINGLELINE | DT_END_ELLIPSIS | DT_VCENTER);
        let close = ['×' as u16];
        let mut close_rect = Rect { left: rect.right - scale(25, state.dpi), top: rect.top + scale(5, state.dpi),
            right: rect.right - scale(5, state.dpi), bottom: rect.top + scale(30, state.dpi) };
        DrawTextW(dc, close.as_ptr(), 1, &mut close_rect, DT_SINGLELINE | DT_VCENTER);
    }
    if saved != 0 { RestoreDC(dc, saved); }
    if old_font != 0 && old_font != -1 { SelectObject(dc, old_font); }
    if font_handle != 0 { DeleteObject(font_handle); }
    DeleteObject(selected);
    DeleteObject(normal);
    DeleteObject(background);
    if dc == memory {
        BitBlt(window_dc, 0, 0, state.width, state.height, dc, 0, 0, 0x00cc0020);
        SelectObject(memory, old);
    }
    if bitmap != 0 { DeleteObject(bitmap); }
    if memory != 0 { DeleteDC(memory); }
    EndPaint(hwnd, &data);
}
unsafe extern "system" fn proc(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> isize {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    if ptr.is_null() { return DefWindowProcW(hwnd, message, wp, lp); }
    let state = &mut *ptr;
    match message {
        WM_PAINT => { paint(hwnd, state); 0 }
        WM_CHAR if state.edit.is_some() => {
            if let Some((_, title)) = state.edit.as_mut() {
                match wp as u32 {
                    8 => { title.pop(); }
                    13 | 27 => {}
                    character if title.chars().count() < 64 => {
                        if let Some(ch) = char::from_u32(character) { if !ch.is_control() { title.push(ch); } }
                    }
                    _ => {}
                }
            }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            0
        }
        WM_TIMER => {
            if std::time::Instant::now() >= state.deadline { state.selected = usize::MAX; state.finished = true; }
            // it never stays behind: Alt was let go where we didn't see it, or another window came to the front
            if !state.sticky && !state.task_view && GetAsyncKeyState(VK_MENU) >= 0 { state.finished = true; }
            let front = GetForegroundWindow();
            if front == hwnd { state.before = hwnd; }
            else if front != 0 && front != state.before && (state.sticky || state.task_view) { state.selected = usize::MAX; state.finished = true; }
            if state.finished { ShowWindow(hwnd, 0); }
            0
        }
        WM_KEYUP | WM_SYSKEYUP if wp == VK_MENU as usize && !state.sticky && !state.task_view => {
            state.finished = true;
            ShowWindow(hwnd, 0);
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some((index, title)) = state.edit.clone() {
                if wp == 13 {
                    if !title.trim().is_empty() {
                        state.choice = Some(DesktopChoice::Rename(index, title));
                        state.selected = usize::MAX;
                        state.finished = true;
                    }
                    state.edit = None;
                } else if wp == VK_ESCAPE { state.edit = None; }
                if state.finished { ShowWindow(hwnd, 0); }
                InvalidateRect(hwnd, std::ptr::null(), 0);
                return 0;
            }
            match wp {
                VK_ESCAPE => { state.selected = usize::MAX; state.finished = true; }
                VK_TAB | VK_RIGHT | VK_DOWN => {
                    if !state.cards.is_empty() {
                        let backwards = wp == VK_TAB && GetAsyncKeyState(VK_SHIFT) < 0;
                        let columns = ((state.width - scale(24, state.dpi)) / scale(224, state.dpi)).max(1) as usize;
                        let step = if backwards { state.cards.len() - 1 } else if wp == VK_DOWN { columns } else { 1 };
                        state.selected = (state.selected + step) % state.cards.len();
                    }
                }
                VK_LEFT | VK_UP => {
                    if !state.cards.is_empty() {
                        let columns = ((state.width - scale(24, state.dpi)) / scale(224, state.dpi)).max(1) as usize;
                        let step = if wp == VK_UP { columns } else { 1 };
                        state.selected = (state.selected + state.cards.len() - step.min(state.cards.len())) % state.cards.len();
                    }
                }
                0x2e => { if let Some(card) = state.cards.get(state.selected) { PostMessageW(card.hwnd, WM_CLOSE, 0, 0); } }
                0x71 if state.task_view => {
                    state.edit = Some((state.active_desktop, state.names.get(state.active_desktop).cloned().unwrap_or_default()));
                }
                13 => state.finished = true,
                _ => {}
            }
            if state.selected < state.cards.len() {
                let columns = ((state.width - scale(24, state.dpi)) / scale(224, state.dpi)).max(1) as usize;
                let selected_row = state.selected / columns;
                let content_height = state.height - scale(if state.task_view { 76 } else { 20 }, state.dpi);
                let visible_rows = (content_height / scale(164, state.dpi)).max(1) as usize;
                if selected_row < state.scroll_rows { state.scroll_rows = selected_row; }
                if selected_row >= state.scroll_rows + visible_rows {
                    state.scroll_rows = selected_row + 1 - visible_rows;
                }
            }
            update_thumbnails(hwnd, state);
            announce_selection(hwnd, state);
            InvalidateRect(hwnd, std::ptr::null(), 0);
            if state.finished { ShowWindow(hwnd, 0); }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = (wp >> 16) as i16;
            let columns = ((state.width - scale(24, state.dpi)) / scale(224, state.dpi)).max(1) as usize;
            let rows = (state.cards.len() + columns - 1) / columns;
            if delta < 0 { state.scroll_rows = state.scroll_rows.saturating_add(1).min(rows.saturating_sub(1)); }
            else { state.scroll_rows = state.scroll_rows.saturating_sub(1); }
            InvalidateRect(hwnd, std::ptr::null(), 0);
            update_thumbnails(hwnd, state);
            0
        }
        WM_MBUTTONUP => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            for (index, card) in state.cards.iter().enumerate() {
                let rect = card_rect(index, state.width, state.task_view, state.scroll_rows, state.dpi);
                if x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom {
                    PostMessageW(card.hwnd, WM_CLOSE, 0, 0);
                    break;
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            state.drag_card = state.cards.iter().enumerate().find_map(|(index, _)| {
                let rect = card_rect(index, state.width, state.task_view, state.scroll_rows, state.dpi);
                (x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom).then_some(index)
            });
            0
        }
        WM_LBUTTONUP => {
            let x = lp as i16 as i32;
            let y = (lp >> 16) as i16 as i32;
            let desktop_left = scale(12, state.dpi);
            let desktop_step = scale(124, state.dpi);
            if state.task_view && (scale(12, state.dpi)..scale(60, state.dpi)).contains(&y)
                && x >= desktop_left {
                let index = ((x - desktop_left) / desktop_step) as usize;
                let item_left = desktop_left + index as i32 * desktop_step;
                if index < state.names.len() && x < item_left + scale(116, state.dpi) {
                    state.choice = if let Some(card) = state.drag_card.and_then(|drag| state.cards.get(drag)) {
                        Some(DesktopChoice::Move(card.hwnd, index))
                    } else if x >= item_left + scale(94, state.dpi) { Some(DesktopChoice::Close(index)) }
                    else { Some(DesktopChoice::Switch(index)) };
                    state.selected = usize::MAX;
                    state.finished = true;
                } else if index == state.names.len() && x < item_left + scale(48, state.dpi) {
                    state.choice = Some(DesktopChoice::New);
                    state.selected = usize::MAX;
                    state.finished = true;
                }
            }
            state.drag_card = None;
            for index in 0..state.cards.len() {
                let rect = card_rect(index, state.width, state.task_view, state.scroll_rows, state.dpi);
                if x >= rect.left && x < rect.right && y >= rect.top && y < rect.bottom {
                    if x >= rect.right - scale(26, state.dpi) && y < rect.top + scale(30, state.dpi) {
                        PostMessageW(state.cards[index].hwnd, WM_CLOSE, 0, 0);
                        return 0;
                    }
                    state.selected = index;
                    state.finished = true;
                    break;
                }
            }
            if state.finished { ShowWindow(hwnd, 0); }
            0
        }
        WM_NCDESTROY => { KillTimer(hwnd, 1); SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); 0 }
        _ => DefWindowProcW(hwnd, message, wp, lp),
    }
}

/// Windows may refuse the front to a program that isn't in it; one that shares the input of the window in front is not refused.
pub fn come_to_front(hwnd: Hwnd) {
    unsafe {
        if SetForegroundWindow(hwnd) != 0 && GetForegroundWindow() == hwnd { return; }
        let front = GetForegroundWindow();
        if front == 0 || IsHungAppWindow(front) != 0 { return; }
        let (own, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(front, std::ptr::null_mut()));
        if other == 0 || other == own || AttachThreadInput(own, other, 1) == 0 { return; }
        SetForegroundWindow(hwnd);
        AttachThreadInput(own, other, 0);
    }
}

/// Brings a minimized window back, also one of a program run as administrator, where `ShowWindow` is refused.
pub fn restore(hwnd: Hwnd) {
    unsafe {
        if IsIconic(hwnd) != 0 && ShowWindowAsync(hwnd, SW_RESTORE) == 0 { SwitchToThisWindow(hwnd, 1); }
    }
}

/// The windows used last, the newest first.
pub fn recent() -> Vec<Hwnd> { RECENT.lock().map(|recent| recent.clone()).unwrap_or_default() }

pub fn show(task_view: bool, sticky: bool, names: Vec<String>, active_desktop: usize,
    deadline: std::time::Instant, excluded: &[Hwnd], other_desktops: &[Hwnd], started: std::time::Instant)
    -> Result<(Option<DesktopChoice>, Option<Hwnd>), String> {
    let mut cards = collect(excluded, other_desktops);
    if cards.is_empty() && !task_view { return Ok((None, None)); }
    let original = unsafe { GetForegroundWindow() };
    let monitor = unsafe { MonitorFromWindow(original, 2) };
    let mut area = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32,
        monitor: Rect::default(), work: Rect::default(), flags: 0 };
    if monitor == 0 || unsafe { GetMonitorInfoW(monitor, &mut area) } == 0 {
        return Err("foreground monitor unavailable".into());
    }
    let screen_width = (area.work.right - area.work.left).max(640);
    let screen_height = (area.work.bottom - area.work.top).max(480);
    let dpi = unsafe { GetDpiForWindow(original) }.max(96);
    let card_width = scale(224, dpi);
    let width = if task_view { screen_width }
        else { (cards.len().min(5) as i32 * card_width + scale(24, dpi)).min(screen_width) };
    let columns = ((width - scale(24, dpi)) / card_width).max(1) as usize;
    let rows = ((cards.len() + columns - 1) / columns) as i32;
    let height = if task_view { screen_height } else { (rows * scale(164, dpi) + scale(28, dpi)).min(screen_height) };
    let class = wide("RustyShellSwitcher");
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    let registered = SWITCHER_CLASS.get_or_init(|| {
        let wc = WndClass { style: 0, proc: Some(proc), extra_class: 0, extra_window: 0, instance,
            icon: 0, cursor: 0, background: 0, menu_name: std::ptr::null(), class_name: class.as_ptr() };
        unsafe { RegisterClassW(&wc) != 0 }
    });
    if !*registered { return Err("switcher class registration failed".into()); }
    let mut hwnd = SWITCHER_WINDOW.load(Ordering::Relaxed);
    if hwnd == 0 || unsafe { IsWindow(hwnd) } == 0 {
        hwnd = unsafe { CreateWindowExW(0x88, class.as_ptr(), std::ptr::null(), 0x8000_0000, // on top, and not on the taskbar
            area.work.left + (screen_width - width) / 2, area.work.top + (screen_height - height) / 2,
            width, height, 0, 0, instance, std::ptr::null()) };
        if hwnd == 0 { return Err("switcher window creation failed".into()); }
        SWITCHER_WINDOW.store(hwnd, Ordering::Relaxed);
        let rounded = 2u32;
        let _ = unsafe { DwmSetWindowAttribute(hwnd, 33, (&rounded as *const u32).cast(), 4) };
    } else {
        unsafe { SetWindowPos(hwnd, 0, area.work.left + (screen_width - width) / 2,
            area.work.top + (screen_height - height) / 2, width, height, 0x0014); }
    }
    let selected = if !excluded.is_empty() { 0 }
        else if cards.len() > 1 && unsafe { GetAsyncKeyState(VK_SHIFT) } < 0 { cards.len() - 1 }
        else if cards.len() > 1 { 1 } else { 0 };
    let mut state = State { cards: std::mem::take(&mut cards), selected, task_view, original, width, height,
        names, active_desktop, choice: None, sticky, deadline, finished: false, before: unsafe { GetForegroundWindow() }, scroll_rows: 0,
        drag_card: None, edit: None, dpi };
    let generation = ICON_GENERATION.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&mut state as *mut State) as isize);
        announce_selection(hwnd, &state);
        ACTIVE.store(hwnd, Ordering::Relaxed);
        if !sticky && !task_view {
            KEY_HOOK.store(SetWindowsHookExW(13, key_hook, instance, 0), Ordering::Relaxed);
        }
        ShowWindow(hwnd, 5);
        SetWindowPos(hwnd, -1, 0, 0, 0, 0, 0x13);
        come_to_front(hwnd);
        SetTimer(hwnd, 1, 250, std::ptr::null());
        InvalidateRect(hwnd, std::ptr::null(), 0);
        UpdateWindow(hwnd);
        println!("switcher first frame: {} ms", started.elapsed().as_millis());
        let icon_targets: Vec<Hwnd> = state.cards.iter().map(|card| card.hwnd).collect();
        for target in icon_targets {
            SendMessageCallbackW(target, WM_GETICON, 2, 0, icon_reply, generation);
        }
        update_thumbnails(hwnd, &mut state);
        if !sticky && !task_view && GetAsyncKeyState(VK_MENU) >= 0 {
            state.finished = true;
            ShowWindow(hwnd, 0);
        }
        while IsWindow(hwnd) != 0 && !state.finished {
            let mut message: Msg = std::mem::zeroed();
            let status = GetMessageW(&mut message, 0, 0, 0);
            if status <= 0 { break; }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        if IsWindow(hwnd) != 0 { ShowWindow(hwnd, 0); SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0); KillTimer(hwnd, 1); }
        ACTIVE.store(0, Ordering::Relaxed);
        let hook = KEY_HOOK.swap(0, Ordering::Relaxed);
        if hook != 0 { UnhookWindowsHookEx(hook); }
        for card in &state.cards { if card.thumbnail != 0 { DwmUnregisterThumbnail(card.thumbnail); } }
        let picked = if state.selected < state.cards.len() && IsWindow(state.cards[state.selected].hwnd) != 0 {
            let target = state.cards[state.selected].hwnd;
            let mut cloak = 0u32;
            let _ = DwmGetWindowAttribute(target, DWMWA_CLOAKED, (&mut cloak as *mut u32).cast(), 4);
            if cloak == 0 {
                restore(target);
                SetForegroundWindow(target);
            }
            note_foreground(target);
            Some(target)
        } else {
            // not when something else came to the front meanwhile (Start): that would close it
            let front = GetForegroundWindow();
            if (front == 0 || front == hwnd || front == state.original) && IsWindow(state.original) != 0 { SetForegroundWindow(state.original); }
            None
        };
        return Ok((state.choice, picked));
    }
}
