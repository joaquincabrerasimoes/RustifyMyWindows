//! The icon in the notification area: the plugin's cloud, gray while nothing is synced, with a dot
//! while it works or when it needs the user. A click opens `panel.rs`, a right click the menu.
//! Both live on one thread, in the copy of the plugin that syncs.
#![allow(non_snake_case)]

use crate::gui::{self, wz, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use crate::{panel, Mood, Shared};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::SeqCst};
use std::sync::Arc;

pub type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: WPARAM,
    lParam: LPARAM,
    time: u32,
    pt: POINT,
    lPrivate: u32,
}
#[repr(C)]
struct WNDCLASSW {
    style: u32,
    lpfnWndProc: WndProc,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HANDLE,
    hIcon: HANDLE,
    hCursor: HANDLE,
    hbrBackground: HANDLE,
    lpszMenuName: *const u16,
    lpszClassName: *const u16,
}
#[repr(C)]
struct NOTIFYICONDATAW {
    cbSize: u32,
    hWnd: HWND,
    uID: u32,
    uFlags: u32,
    uCallbackMessage: u32,
    hIcon: HANDLE,
    szTip: [u16; 128],
    dwState: u32,
    dwStateMask: u32,
    szInfo: [u16; 256],
    uVersion: u32,
    szInfoTitle: [u16; 64],
    dwInfoFlags: u32,
    guidItem: [u32; 4],
    hBalloonIcon: HANDLE,
}
#[repr(C)]
struct ICONINFO {
    fIcon: i32,
    xHotspot: u32,
    yHotspot: u32,
    hbmMask: HANDLE,
    hbmColor: HANDLE,
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterClassW(wc: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(ex: u32, cls: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HANDLE, inst: HANDLE, param: *mut c_void) -> HWND;
    fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn GetMessageW(m: *mut MSG, h: HWND, a: u32, b: u32) -> i32;
    fn TranslateMessage(m: *const MSG) -> i32;
    fn DispatchMessageW(m: *const MSG) -> LRESULT;
    fn LoadCursorW(inst: HANDLE, name: usize) -> HANDLE;
    fn LoadImageW(inst: HANDLE, name: usize, ty: u32, w: i32, h: i32, flags: u32) -> HANDLE;
    fn RegisterWindowMessageW(s: *const u16) -> u32;
    fn GetSystemMetricsForDpi(i: i32, dpi: u32) -> i32;
    fn GetDpiForSystem() -> u32;
    fn SetForegroundWindow(h: HWND) -> i32;
    fn GetCursorPos(p: *mut POINT) -> i32;
    fn GetIconInfo(icon: HANDLE, i: *mut ICONINFO) -> i32;
    fn CreateIconIndirect(i: *const ICONINFO) -> HANDLE;
    fn DestroyIcon(icon: HANDLE) -> i32;
    fn GetDC(h: HWND) -> HANDLE;
    fn ReleaseDC(h: HWND, dc: HANDLE) -> i32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn GetDIBits(dc: HANDLE, bmp: HANDLE, start: u32, lines: u32, bits: *mut c_void, bi: *mut c_void, usage: u32) -> i32;
    fn CreateBitmap(w: i32, h: i32, planes: u32, bpp: u32, bits: *const c_void) -> HANDLE;
    fn DeleteObject(o: HANDLE) -> i32;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn Shell_NotifyIconW(msg: u32, d: *const NOTIFYICONDATAW) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> HANDLE;
}

const WM_TRAY: u32 = gui::WM_APP + 1;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
const NIN_SELECT: u32 = 0x400;
const NIN_KEYSELECT: u32 = 0x401;
const WM_CONTEXTMENU: u32 = 0x7B;

pub fn instance() -> HANDLE {
    unsafe { GetModuleHandleW(std::ptr::null()) }
}
/// The plugin's own icon.
pub fn own_icon(px: i32) -> HANDLE {
    unsafe { LoadImageW(instance(), 1, 1, px, px, 0) }
}
pub fn register(class: &str, style: u32, proc_: WndProc) {
    let name = wz(class);
    let wc = WNDCLASSW {
        style,
        lpfnWndProc: proc_,
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: instance(),
        hIcon: 0,
        hCursor: unsafe { LoadCursorW(0, 32512) },
        hbrBackground: 0,
        lpszMenuName: std::ptr::null(),
        lpszClassName: name.as_ptr(),
    };
    unsafe { RegisterClassW(&wc) };
}
pub fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) };
    p
}

struct Tray {
    sh: Arc<Shared>,
    hwnd: HWND,
    /// "TaskbarCreated": the taskbar started again and forgot the icon.
    again: u32,
    added: bool,
    /// What it shows: the drawing and the text.
    shown: Option<(Look, String)>,
    icon: HANDLE,
}
#[derive(Clone, Copy, PartialEq)]
struct Look {
    gray: bool,
    /// A dot of this color (0xRRGGBB).
    dot: Option<u32>,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}
/// For `remove`, which runs on the main thread.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

pub fn run(sh: Arc<Shared>) {
    crate::disk::com_init();
    register("RustyOneDriveSyncTray", 0, proc_);
    ICON.store(sh.slot().trim_start_matches('~').parse().unwrap_or(1), SeqCst);
    unsafe {
        // a top-level window (never shown): others don't get TaskbarCreated
        let hwnd = CreateWindowExW(0x80, wz("RustyOneDriveSyncTray").as_ptr(), wz(tr!("OneDrive Sync")).as_ptr(), 0x8000_0000, 0, 0, 0, 0, 0, 0, instance(), std::ptr::null_mut());
        if hwnd == 0 {
            sh.host.log("error", "the tray icon has no window");
            return;
        }
        WINDOW.store(hwnd, SeqCst);
        panel::init(&sh);
        let mut t = Tray { sh, hwnd, again: RegisterWindowMessageW(wz("TaskbarCreated").as_ptr()), added: false, shown: None, icon: 0 };
        t.update();
        TRAY.with(|c| *c.borrow_mut() = Some(t));
        gui::SetTimer(hwnd, 1, 1000, std::ptr::null());
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, 0, 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

/// The plugin ends: without this the icon stays until the mouse passes over it.
pub fn remove() {
    let hwnd = WINDOW.swap(0, SeqCst);
    if hwnd != 0 {
        let mut d = data(hwnd);
        d.uFlags = 0;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &d) };
    }
}

/// The number of the icon: one for each account, as the taskbar remembers which ones are hidden by the
/// program and this number.
static ICON: AtomicU32 = AtomicU32::new(1);

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = ICON.load(SeqCst);
    d.uCallbackMessage = WM_TRAY;
    d
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let r = std::panic::catch_unwind(|| {
        if msg == WM_TRAY {
            match lp as u32 & 0xFFFF {
                NIN_SELECT | NIN_KEYSELECT => panel::toggle(cursor()),
                WM_CONTEXTMENU => {
                    // or the menu wouldn't close with a click elsewhere
                    SetForegroundWindow(hwnd);
                    let p = cursor();
                    panel::main_menu(hwnd, p.x, p.y);
                }
                _ => {}
            }
            return true;
        }
        TRAY.with(|c| {
            // (busy: a message that came in while the icon is being changed)
            let Ok(mut t) = c.try_borrow_mut() else { return false };
            let Some(t) = t.as_mut() else { return false };
            if msg == t.again && msg != 0 {
                t.added = false;
                t.update();
                return true;
            }
            if msg == gui::WM_TIMER {
                t.update();
                return true;
            }
            false
        })
    });
    if r.unwrap_or(false) { 0 } else { DefWindowProcW(hwnd, msg, wp, lp) }
}

impl Tray {
    fn update(&mut self) {
        if WINDOW.load(SeqCst) == 0 {
            return; // removed for good
        }
        let now = self.sh.now();
        let look = match now.mood {
            Mood::Synced => Look { gray: false, dot: None },
            Mood::Busy => Look { gray: false, dot: Some(0x4cc2ff) },
            Mood::Paused | Mood::SignedOut => Look { gray: true, dot: None },
            Mood::Asking => Look { gray: false, dot: Some(0xffb900) },
            Mood::Trouble => Look { gray: true, dot: Some(0xffb900) },
        };
        let who = self.sh.settings().account;
        let tip = if who.is_empty() { format!("{}\n{}", now.name, now.text) } else { format!("{} ({who})\n{}", now.name, now.text) };
        if self.added && self.shown.as_ref().is_some_and(|s| s.0 == look && s.1 == tip) {
            return;
        }
        if self.icon == 0 || self.shown.as_ref().map(|s| s.0) != Some(look) {
            let new = draw(look);
            if new != 0 {
                if self.icon != 0 {
                    unsafe { DestroyIcon(self.icon) };
                }
                self.icon = new;
            }
        }
        let mut d = data(self.hwnd);
        d.uFlags = 1 | 2 | 4 | 0x80; // message, icon, tip, shown by the taskbar
        d.hIcon = self.icon;
        for (to, c) in d.szTip[..127].iter_mut().zip(tip.encode_utf16()) {
            *to = c;
        }
        unsafe {
            if self.added && Shell_NotifyIconW(NIM_MODIFY, &d) == 0 {
                self.added = false;
            }
            // there may be no taskbar yet: tried again every second
            if !self.added && Shell_NotifyIconW(NIM_ADD, &d) != 0 {
                self.added = true;
                d.uVersion = 4;
                Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
        }
        self.shown = Some((look, tip));
    }
}

/// The plugin's icon at the size of the tray, changed for the state.
fn draw(look: Look) -> HANDLE {
    unsafe {
        let px = GetSystemMetricsForDpi(49, GetDpiForSystem()).max(16); // SM_CXSMICON
        let icon = own_icon(px);
        if icon == 0 || (!look.gray && look.dot.is_none()) {
            return icon;
        }
        let mut i: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut i) == 0 {
            return icon;
        }
        // BITMAPINFOHEADER: size, width, height (top-down), planes | bits, no compression
        let mut bi = [0u32; 16];
        bi[..4].copy_from_slice(&[40, px as u32, -px as u32, 1 | 32 << 16]);
        let mut bits = vec![0u32; (px * px) as usize];
        let dc = GetDC(0);
        let read = i.hbmColor != 0 && GetDIBits(dc, i.hbmColor, 0, px as u32, bits.as_mut_ptr() as *mut c_void, bi.as_mut_ptr() as *mut c_void, 0) != 0;
        ReleaseDC(0, dc);
        let mut out = 0;
        if read {
            paint(&mut bits, px, look);
            let color = CreateBitmap(px, px, 1, 32, bits.as_ptr() as *const c_void);
            let none = vec![0u8; (px * px) as usize]; // more than a mask needs
            let mask = CreateBitmap(px, px, 1, 1, none.as_ptr() as *const c_void);
            out = CreateIconIndirect(&ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color });
            DeleteObject(color);
            DeleteObject(mask);
        }
        DeleteObject(i.hbmColor);
        DeleteObject(i.hbmMask);
        if out == 0 {
            return icon;
        }
        DestroyIcon(icon);
        out
    }
}

/// `bits`: 0xAARRGGBB, not premultiplied.
fn paint(bits: &mut [u32], px: i32, look: Look) {
    let r = px as f32 * 0.24;
    let c = px as f32 - r;
    for (i, p) in bits.iter_mut().enumerate() {
        let [mut b, mut g, mut red, mut a] = p.to_le_bytes();
        if look.gray {
            let l = (red as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8;
            // light enough for a dark taskbar, dark enough for a light one
            let l = (l / 2 + 80).min(255) as u8;
            (red, g, b) = (l, l, l);
        }
        if let Some(dot) = look.dot {
            let (x, y) = ((i as i32 % px) as f32 + 0.5, (i as i32 / px) as f32 + 0.5);
            let d = ((x - c).powi(2) + (y - c).powi(2)).sqrt();
            // a gap around the dot, then the dot
            let gap = (r + px as f32 * 0.07 - d + 0.5).clamp(0.0, 1.0);
            a = (a as f32 * (1.0 - gap)) as u8;
            let on = (r - d + 0.5).clamp(0.0, 1.0);
            if on > 0.0 {
                a = a.max((on * 255.0) as u8);
                (red, g, b) = ((dot >> 16) as u8, (dot >> 8) as u8, dot as u8);
            }
        }
        *p = u32::from_le_bytes([b, g, red, a]);
    }
}
