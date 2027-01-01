//! The window layer of the small apps (Rusty Calculator, Rusty Camera): hand-declared Win32
//! (raw-dylib, no crates), a window with a GDI back buffer, light/dark theme and fonts.
//! Source included: #[path = "../../../shared/gui.rs"] mod gui;
#![allow(non_snake_case, clippy::upper_case_acronyms, dead_code)]

use std::cell::RefCell;
use std::ffi::c_void;

pub type HWND = isize;
pub type HANDLE = isize;
pub type HDC = isize;
pub type HGDIOBJ = isize;
pub type BOOL = i32;
pub type HRESULT = i32;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type PCWSTR = *const u16;
type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
impl RECT {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }
    pub fn w(&self) -> i32 {
        self.right - self.left
    }
    pub fn h(&self) -> i32 {
        self.bottom - self.top
    }
    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
    pub fn inset(&self, n: i32) -> RECT {
        RECT::new(self.left + n, self.top + n, self.right - n, self.bottom - n)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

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
struct WNDCLASSEXW {
    cbSize: u32,
    style: u32,
    lpfnWndProc: WNDPROC,
    cbClsExtra: i32,
    cbWndExtra: i32,
    hInstance: HANDLE,
    hIcon: HANDLE,
    hCursor: HANDLE,
    hbrBackground: HANDLE,
    lpszMenuName: PCWSTR,
    lpszClassName: PCWSTR,
    hIconSm: HANDLE,
}

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    fErase: BOOL,
    rcPaint: RECT,
    fRestore: BOOL,
    fIncUpdate: BOOL,
    rgbReserved: [u8; 32],
}

#[repr(C)]
struct TRACKMOUSEEVENT {
    cbSize: u32,
    dwFlags: u32,
    hwndTrack: HWND,
    dwHoverTime: u32,
}

#[repr(C)]
struct MINMAXINFO {
    reserved: POINT,
    max_size: POINT,
    max_position: POINT,
    min_track: POINT,
    max_track: POINT,
}

#[repr(C)]
struct BITMAPINFOHEADER {
    biSize: u32,
    biWidth: i32,
    biHeight: i32,
    biPlanes: u16,
    biBitCount: u16,
    biCompression: u32,
    biSizeImage: u32,
    biXPelsPerMeter: i32,
    biYPelsPerMeter: i32,
    biClrUsed: u32,
    biClrImportant: u32,
}

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_DEVICECHANGE: u32 = 0x0219;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_APP: u32 = 0x8000;

pub const DT_LEFT: u32 = 0;
pub const DT_CENTER: u32 = 1;
pub const DT_RIGHT: u32 = 2;
pub const DT_VCENTER: u32 = 4;
pub const DT_WORDBREAK: u32 = 0x10;
pub const DT_SINGLELINE: u32 = 0x20;
const DT_CALCRECT: u32 = 0x400;
const DT_NOPREFIX: u32 = 0x800;
pub const DT_END_ELLIPSIS: u32 = 0x8000;
/// One line, centered both ways.
pub const CENTER: u32 = DT_CENTER | DT_VCENTER | DT_SINGLELINE;

const GWLP_USERDATA: i32 = -21;
const SRCCOPY: u32 = 0x00CC0020;

#[path = "crash.rs"]
pub mod crash;
#[path = "gpu.rs"]
pub mod gpu;

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    fn CreateWindowExW(ex: u32, cls: PCWSTR, title: PCWSTR, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HANDLE, inst: HANDLE, param: *mut c_void) -> HWND;
    fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn GetMessageW(m: *mut MSG, h: HWND, a: u32, b: u32) -> BOOL;
    fn TranslateMessage(m: *const MSG) -> BOOL;
    fn DispatchMessageW(m: *const MSG) -> LRESULT;
    fn PostQuitMessage(code: i32);
    pub fn PostMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> BOOL;
    fn InvalidateRect(h: HWND, r: *const RECT, erase: BOOL) -> BOOL;
    fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> BOOL;
    fn GetClientRect(h: HWND, r: *mut RECT) -> BOOL;
    fn LoadCursorW(inst: HANDLE, name: usize) -> HANDLE;
    fn LoadImageW(inst: HANDLE, name: usize, kind: u32, w: i32, h: i32, flags: u32) -> HANDLE;
    fn SendMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn RegisterWindowMessageW(s: PCWSTR) -> u32;
    fn GetSystemMetricsForDpi(i: i32, dpi: u32) -> i32;
    fn GetDpiForWindow(h: HWND) -> u32;
    fn GetDpiForSystem() -> u32;
    fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
    fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, cy: i32, flags: u32) -> BOOL;
    fn GetWindowLongPtrW(h: HWND, i: i32) -> isize;
    fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize;
    fn FillRect(dc: HDC, r: *const RECT, br: HGDIOBJ) -> i32;
    fn DrawTextW(dc: HDC, s: PCWSTR, n: i32, r: *mut RECT, fmt: u32) -> i32;
    fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> BOOL;
    pub fn DestroyWindow(h: HWND) -> BOOL;
    fn FindWindowW(cls: PCWSTR, title: PCWSTR) -> HWND;
    fn SetForegroundWindow(h: HWND) -> BOOL;
    fn IsIconic(h: HWND) -> BOOL;
    fn ClientToScreen(h: HWND, p: *mut POINT) -> BOOL;
    fn CreatePopupMenu() -> HANDLE;
    fn AppendMenuW(m: HANDLE, flags: u32, id: usize, s: PCWSTR) -> BOOL;
    fn TrackPopupMenu(m: HANDLE, flags: u32, x: i32, y: i32, r: i32, h: HWND, rc: *const RECT) -> i32;
    fn DestroyMenu(m: HANDLE) -> BOOL;
    pub fn SetTimer(h: HWND, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(h: HWND, id: usize) -> BOOL;
    fn SetCapture(h: HWND) -> HWND;
    fn ReleaseCapture() -> BOOL;
    fn OpenClipboard(h: HWND) -> BOOL;
    fn CloseClipboard() -> BOOL;
    fn EmptyClipboard() -> BOOL;
    fn SetClipboardData(f: u32, h: HANDLE) -> HANDLE;
    fn GetClipboardData(f: u32) -> HANDLE;
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateCompatibleDC(dc: HDC) -> HDC;
    fn CreateCompatibleBitmap(dc: HDC, w: i32, h: i32) -> HGDIOBJ;
    fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    fn BitBlt(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> BOOL;
    fn DeleteObject(o: HGDIOBJ) -> BOOL;
    fn DeleteDC(dc: HDC) -> BOOL;
    fn CreateFontW(h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strike: u32, charset: u32, outp: u32, clip: u32, quality: u32, pitch: u32, face: PCWSTR) -> HGDIOBJ;
    fn SetTextColor(dc: HDC, c: u32) -> u32;
    fn SetBkMode(dc: HDC, m: i32) -> i32;
    fn CreateSolidBrush(c: u32) -> HGDIOBJ;
    fn CreatePen(style: i32, w: i32, c: u32) -> HGDIOBJ;
    fn RoundRect(dc: HDC, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> BOOL;
    fn Ellipse(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> BOOL;
    fn SetStretchBltMode(dc: HDC, m: i32) -> i32;
    fn SetBrushOrgEx(dc: HDC, x: i32, y: i32, old: *mut POINT) -> BOOL;
    fn StretchDIBits(dc: HDC, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32, sw: i32, sh: i32, bits: *const c_void, bi: *const BITMAPINFOHEADER, usage: u32, rop: u32) -> i32;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmSetWindowAttribute(h: HWND, attr: u32, value: *const c_void, size: u32) -> HRESULT;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: PCWSTR) -> HANDLE;
    fn LoadLibraryW(name: PCWSTR) -> HANDLE;
    fn GetProcAddress(m: HANDLE, name: *const u8) -> *const c_void;
    fn GlobalAlloc(flags: u32, n: usize) -> HANDLE;
    fn GlobalLock(h: HANDLE) -> *mut c_void;
    fn GlobalUnlock(h: HANDLE) -> BOOL;
    fn GlobalSize(h: HANDLE) -> usize;
    fn GlobalFree(h: HANDLE) -> HANDLE;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(k: isize, sub: PCWSTR, name: PCWSTR, flags: u32, ty: *mut u32, data: *mut c_void, n: *mut u32) -> u32;
}

/// UTF-16, NUL-terminated.
pub fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

// ---- look: theme, DPI and fonts ----------------------------------------------------------------

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: u32,
    pub card: u32,
    pub hover: u32,
    pub press: u32,
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub on_accent: u32,
}

pub const LIGHT: Theme = Theme {
    bg: rgb(243, 243, 243),
    card: rgb(255, 255, 255),
    hover: rgb(232, 232, 232),
    press: rgb(220, 220, 220),
    text: rgb(26, 26, 26),
    muted: rgb(98, 98, 98),
    accent: rgb(190, 76, 22),
    accent_hover: rgb(168, 64, 16),
    on_accent: rgb(255, 255, 255),
};

pub const DARK: Theme = Theme {
    bg: rgb(32, 32, 32),
    card: rgb(50, 50, 50),
    hover: rgb(62, 62, 62),
    press: rgb(42, 42, 42),
    text: rgb(242, 242, 242),
    muted: rgb(170, 170, 170),
    accent: rgb(234, 112, 52),
    accent_hover: rgb(246, 132, 76),
    on_accent: rgb(20, 20, 20),
};

/// (size, weight, icon font) and the font made for it.
type CachedFont = ((i32, i32, bool), HGDIOBJ);

pub struct Look {
    pub dpi: i32,
    pub t: Theme,
    fonts: RefCell<Vec<CachedFont>>,
}

impl Look {
    pub fn new() -> Look {
        let dpi = unsafe { GetDpiForSystem() }.max(96) as i32;
        Look { dpi, t: system_theme(), fonts: RefCell::new(Vec::new()) }
    }
    /// A length at 96 DPI in this window's pixels.
    pub fn sc(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }
    pub fn font(&self, size: i32, weight: i32) -> HGDIOBJ {
        self.get(size, weight, false)
    }
    /// The Windows icon font.
    pub fn icons(&self, size: i32) -> HGDIOBJ {
        self.get(size, 400, true)
    }
    fn get(&self, size: i32, weight: i32, icon: bool) -> HGDIOBJ {
        let mut fonts = self.fonts.borrow_mut();
        if let Some(f) = fonts.iter().find(|f| f.0 == (size, weight, icon)) {
            return f.1;
        }
        let face = wz(if icon { "Segoe MDL2 Assets" } else { "Segoe UI" });
        let quality = if icon { 4 } else { 5 };
        let f = unsafe { CreateFontW(-self.sc(size), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, quality, 0, face.as_ptr()) };
        fonts.push(((size, weight, icon), f));
        f
    }
    pub fn set_dpi(&mut self, dpi: i32) {
        self.dpi = dpi.max(96);
        for (_, f) in self.fonts.borrow_mut().drain(..) {
            unsafe { DeleteObject(f) };
        }
    }
}

pub fn system_theme() -> Theme {
    let (mut v, mut n) = (1u32, 4u32);
    let key = wz(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let hkcu = 0x80000001u32 as i32 as isize;
    let r = unsafe { RegGetValueW(hkcu, key.as_ptr(), wz("AppsUseLightTheme").as_ptr(), 0x10, std::ptr::null_mut(), &mut v as *mut u32 as *mut c_void, &mut n) };
    if r == 0 && v == 0 {
        DARK
    } else {
        LIGHT
    }
}

// ---- drawing ---------------------------------------------------------------------------------

fn sides(r: &RECT) -> gpu::Rc {
    [r.left, r.top, r.right, r.bottom]
}

pub fn fill(dc: HDC, r: &RECT, c: u32) {
    if gpu::on(dc) && gpu::fill(dc, &sides(r), c, 255) {
        return;
    }
    unsafe {
        let b = CreateSolidBrush(c);
        FillRect(dc, r, b);
        DeleteObject(b);
    }
}

fn shape(dc: HDC, r: &gpu::Rc, fill_c: u32, border: u32, width: i32, draw: impl Fn()) {
    unsafe {
        let b = CreateSolidBrush(fill_c);
        let p = CreatePen(0, width, border);
        let (ob, op) = (SelectObject(dc, b), SelectObject(dc, p));
        if gpu::on(dc) {
            gpu::through(dc, r, &mut || draw());
        } else {
            draw();
        }
        SelectObject(dc, ob);
        SelectObject(dc, op);
        DeleteObject(b);
        DeleteObject(p);
    }
}

pub fn round_rect(dc: HDC, r: &RECT, radius: i32, c: u32) {
    if gpu::on(dc) && gpu::round(dc, &sides(r), radius as f32, 0.0, c) {
        return;
    }
    shape(dc, &sides(r), c, c, 1, || unsafe {
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius * 2, radius * 2);
    });
}

pub fn ellipse(dc: HDC, r: &RECT, fill_c: u32, border: u32, width: i32) {
    if gpu::on(dc) && gpu::ellipse(dc, &sides(r), 0.0, fill_c) && (border == fill_c || gpu::ellipse(dc, &sides(r), width.max(1) as f32, border)) {
        return;
    }
    // (a wide border is half outside)
    let all = [r.left - width, r.top - width, r.right + width, r.bottom + width];
    shape(dc, &all, fill_c, border, width, || unsafe {
        Ellipse(dc, r.left, r.top, r.right, r.bottom);
    });
}

pub fn text(dc: HDC, r: &RECT, s: &str, font: HGDIOBJ, color: u32, flags: u32) {
    let s = crate::i18n::drawn(s);
    // an empty Vec points nowhere, and DrawTextW looks at the text even when its length is 0
    if s.is_empty() {
        return;
    }
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut r = *r;
    unsafe {
        let old = SelectObject(dc, font);
        SetTextColor(dc, color);
        SetBkMode(dc, 1);
        if !gpu::on(dc) {
            DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, flags | DT_NOPREFIX);
        } else if !gpu::text(dc, &w, &sides(&r), flags | DT_NOPREFIX) {
            gpu::through(dc, &sides(&r), &mut || {
                let mut r = r;
                DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, flags | DT_NOPREFIX);
            });
        }
        SelectObject(dc, old);
    }
}

pub fn text_width(dc: HDC, s: &str, font: HGDIOBJ) -> i32 {
    let s = crate::i18n::drawn(s);
    if s.is_empty() {
        return 0;
    }
    let w: Vec<u16> = s.encode_utf16().collect();
    let mut r = RECT::default();
    unsafe {
        let old = SelectObject(dc, font);
        DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r, DT_SINGLELINE | DT_NOPREFIX | DT_CALCRECT);
        SelectObject(dc, old);
    }
    r.w()
}

/// Draw top-down 32-bit BGRX pixels stretched into a rectangle.
pub fn picture(dc: HDC, r: &RECT, w: i32, h: i32, px: &[u8]) {
    if w <= 0 || h <= 0 || px.len() < w as usize * h as usize * 4 {
        return;
    }
    let bi = BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: 0, biSizeImage: 0, biXPelsPerMeter: 0, biYPelsPerMeter: 0, biClrUsed: 0, biClrImportant: 0 };
    unsafe {
        SetStretchBltMode(dc, 4); // HALFTONE
        if gpu::on(dc) && gpu::picture_bytes(dc, &sides(r), w, h, px, true) {
            return;
        }
        SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
        let draw = || _ = StretchDIBits(dc, r.left, r.top, r.w(), r.h(), 0, 0, w, h, px.as_ptr() as *const c_void, &bi, 0, SRCCOPY);
        if gpu::on(dc) {
            gpu::through(dc, &sides(r), &mut || draw());
        } else {
            draw();
        }
    }
}

// ---- window ------------------------------------------------------------------------------------

pub trait App {
    fn look(&mut self) -> &mut Look;
    /// The smallest window, at 96 DPI.
    fn min_size(&self) -> (i32, i32);
    fn created(&mut self, hwnd: HWND);
    fn paint(&mut self, dc: HDC, w: i32, h: i32);
    /// None = the default handling.
    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT>;
}

pub fn title_theme(hwnd: HWND, t: &Theme) {
    let dark: BOOL = (t.bg == DARK.bg) as BOOL;
    unsafe {
        DwmSetWindowAttribute(hwnd, 20, &dark as *const BOOL as *const c_void, 4);
        // caption in the window's color (Windows 11; ignored on 10)
        DwmSetWindowAttribute(hwnd, 35, &t.bg as *const u32 as *const c_void, 4);
    }
    dark_menus(dark != 0);
}

/// Menus in the colors of the window (uxtheme.dll, by number: 135 SetPreferredAppMode, 136 FlushMenuThemes, on
/// Windows 10 1903 and later). Without them they stay light.
fn dark_menus(dark: bool) {
    unsafe {
        let m = LoadLibraryW(wz("uxtheme.dll").as_ptr());
        let (mode, flush) = (GetProcAddress(m, 135 as *const u8), GetProcAddress(m, 136 as *const u8));
        if !mode.is_null() && !flush.is_null() {
            let mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            // ForceDark, ForceLight
            mode(if dark { 2 } else { 3 });
            flush();
        }
    }
}

/// The app's icon: its own, or the one of the Windows app, chosen in Rusty Explorer (Control Panel > Rustify
/// My Windows > App icons), which leaves it in a file with the name of our exe (its src/appicons.rs).
unsafe fn icon(px: i32) -> HANDLE {
    let exe = std::env::current_exe().ok();
    let name = exe.as_ref().and_then(|e| e.file_stem()).unwrap_or_default().to_string_lossy();
    let file = data_dir("RustyExplorer").join("app-icons").join(format!("{name}.ico"));
    if file.is_file() {
        // IMAGE_ICON, LR_LOADFROMFILE
        let h = LoadImageW(0, wz(&file.to_string_lossy()).as_ptr() as usize, 1, px, px, 0x10);
        if h != 0 {
            return h;
        }
    }
    LoadImageW(GetModuleHandleW(std::ptr::null()), 1, 1, px, px, 0)
}
pub fn set_icons(hwnd: HWND) {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        // WM_SETICON: ICON_SMALL with SM_CXSMICON, ICON_BIG with SM_CXICON
        for (kind, metric) in [(0, 49), (1, 11)] {
            let h = icon(GetSystemMetricsForDpi(metric, dpi));
            if h != 0 {
                SendMessageW(hwnd, 0x0080, kind, h);
            }
        }
    }
}
/// Rusty Explorer sends it to every window when the icon of an app was changed.
pub fn icons_message() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(wz("RustifyMyWindows.AppIcons").as_ptr()) })
}

thread_local! {
    /// The window's, for `gpu`. Never dropped: the thread ends with the process.
    static SURFACE: std::mem::ManuallyDrop<RefCell<gpu::Surface>> = std::mem::ManuallyDrop::new(RefCell::new(gpu::Surface::default()));
}

unsafe extern "system" fn wndproc<T: App>(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        // CREATESTRUCTW starts with lpCreateParams
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, *(lp as *const isize));
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut T;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    // registered messages start at 0xC000
    if msg >= 0xC000 && msg == icons_message() {
        if wp == 0 {
            set_icons(hwnd);
        }
        return 0;
    }
    let app = &mut *p;
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (rc.right.max(1), rc.bottom.max(1));
            // with the graphics card, when the user chose it for this app
            if let Some(mem) = SURFACE.with(|s| s.try_borrow_mut().ok()?.begin(dc, w, h)) {
                app.paint(mem, w, h);
                SURFACE.with(|s| s.borrow().end(&[0, 0, w, h]));
                EndPaint(hwnd, &ps);
                return 0;
            }
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, w, h);
            let old = SelectObject(mem, bmp);
            app.paint(mem, w, h);
            BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hwnd, &ps);
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_GETMINMAXINFO => {
            let (w, h) = app.min_size();
            let l = app.look();
            (*(lp as *mut MINMAXINFO)).min_track = POINT { x: l.sc(w), y: l.sc(h) };
            return 0;
        }
        WM_SETTINGCHANGE => {
            let l = app.look();
            l.t = system_theme();
            title_theme(hwnd, &l.t);
            redraw(hwnd);
        }
        WM_DPICHANGED => {
            app.look().set_dpi((wp & 0xFFFF) as i32);
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, 0, r.left, r.top, r.w(), r.h(), 0x14);
            redraw(hwnd);
            return 0;
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        WM_SIZE => redraw(hwnd),
        _ => {}
    }
    match app.message(hwnd, msg, wp, lp) {
        Some(r) => r,
        None => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Create the window (size at 96 DPI) and run its message loop until it closes.
pub fn run<T: App>(class: &str, title: &str, w: i32, h: i32, app: T) {
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wz(class);
        // SM_CXICON, SM_CXSMICON
        let dpi = GetDpiForSystem();
        let (icon, small) = (icon(GetSystemMetricsForDpi(11, dpi)), icon(GetSystemMetricsForDpi(49, dpi)));
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 3,
            lpfnWndProc: wndproc::<T>,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: icon,
            hCursor: LoadCursorW(0, 32512),
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: cls.as_ptr(),
            hIconSm: small,
        };
        RegisterClassExW(&wc);
        // lives as long as the process
        let app = Box::into_raw(Box::new(app));
        let dpi = (*app).look().dpi;
        let default = 0x80000000u32 as i32;
        let hwnd = CreateWindowExW(0, cls.as_ptr(), wz(title).as_ptr(), 0x00CF0000, default, default, w * dpi / 96, h * dpi / 96, 0, 0, inst, app as *mut c_void);
        if hwnd == 0 {
            return;
        }
        // the window may have opened on a monitor with another DPI than the system's
        let real = GetDpiForWindow(hwnd) as i32;
        if real != 0 && real != dpi {
            (*app).look().set_dpi(real);
            SetWindowPos(hwnd, 0, 0, 0, w * real / 96, h * real / 96, 0x16);
        }
        title_theme(hwnd, &(*app).look().t);
        set_icons(hwnd);
        (*app).created(hwnd);
        ShowWindow(hwnd, 5);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn redraw(hwnd: HWND) {
    unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
}

/// Bring this app's running window to the front, if there is one.
pub fn activate_running(class: &str) -> bool {
    unsafe {
        let h = FindWindowW(wz(class).as_ptr(), std::ptr::null());
        if h != 0 {
            if IsIconic(h) != 0 {
                ShowWindow(h, 9);
            }
            SetForegroundWindow(h);
        }
        h != 0
    }
}

/// Mouse position from a mouse message.
pub fn mouse(lp: LPARAM) -> (i32, i32) {
    ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32)
}

/// Ask for WM_MOUSELEAVE.
pub fn track_leave(hwnd: HWND) {
    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: 2, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe { TrackMouseEvent(&mut t) };
}

pub fn capture_mouse(hwnd: HWND, on: bool) {
    unsafe {
        if on {
            SetCapture(hwnd);
        } else {
            ReleaseCapture();
        }
    }
}

/// A popup menu at a client point: (label, checked) items, "" is a separator. The chosen index.
pub fn menu(hwnd: HWND, x: i32, y: i32, items: &[(String, bool)]) -> Option<usize> {
    unsafe {
        let m = CreatePopupMenu();
        for (i, (s, checked)) in items.iter().enumerate() {
            if s.is_empty() {
                AppendMenuW(m, 0x800, 0, std::ptr::null());
            } else {
                AppendMenuW(m, if *checked { 8 } else { 0 }, i + 1, wz(&s.replace('&', "&&")).as_ptr());
            }
        }
        let mut p = POINT { x, y };
        ClientToScreen(hwnd, &mut p);
        let r = TrackPopupMenu(m, 0x100, p.x, p.y, 0, hwnd, std::ptr::null());
        DestroyMenu(m);
        (r > 0).then(|| r as usize - 1)
    }
}

pub fn copy_text(hwnd: HWND, s: &str) {
    let w = wz(s);
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        EmptyClipboard();
        let h = GlobalAlloc(2, w.len() * 2);
        let p = if h != 0 { GlobalLock(h) } else { std::ptr::null_mut() };
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(w.as_ptr(), p as *mut u16, w.len());
            GlobalUnlock(h);
            if SetClipboardData(13, h) == 0 {
                GlobalFree(h);
            }
        }
        CloseClipboard();
    }
}

pub fn paste_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return None;
        }
        let h = GetClipboardData(13);
        let p = if h != 0 { GlobalLock(h) as *const u16 } else { std::ptr::null() };
        let mut out = None;
        if !p.is_null() {
            let s = std::slice::from_raw_parts(p, GlobalSize(h) / 2);
            let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
            out = Some(String::from_utf16_lossy(&s[..end]));
            GlobalUnlock(h);
        }
        CloseClipboard();
        out
    }
}

// ---- settings and crash log --------------------------------------------------------------------

/// %APPDATA%\<app>
fn data_dir(app: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(app)
}

pub fn load_settings(app: &str) -> Vec<(String, String)> {
    let s = std::fs::read_to_string(data_dir(app).join("settings.ini")).unwrap_or_default();
    s.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

pub fn save_settings(app: &str, values: &[(&str, String)]) {
    let dir = data_dir(app);
    let _ = std::fs::create_dir_all(&dir);
    let mut s: String = values.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    // set by Rusty Explorer; no app knows about it
    if !values.iter().any(|v| v.0 == "gpu") {
        if let Some((k, v)) = load_settings(app).into_iter().find(|v| v.0 == "gpu") {
            s += &format!("{k}={v}\n");
        }
    }
    let _ = std::fs::write(dir.join("settings.ini"), s);
}

/// Draw the window with the graphics card if the user chose it for this app (Control Panel > Rustify My Windows >
/// Graphics). Call it once, before `run`. What happens is written to %APPDATA%\<app>\gpu.log.
pub fn use_gpu(app: &'static str) {
    static LOG: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    if !load_settings(app).iter().any(|(k, v)| k == "gpu" && (v == "1" || v == "true")) {
        return;
    }
    let file = LOG.get_or_init(|| data_dir(app).join("gpu.log"));
    let _ = std::fs::remove_file(file);
    gpu::enable(true, |s| {
        use std::io::Write;
        let Some(f) = LOG.get() else { return };
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(f, "{s}");
        }
    });
}

/// The app's settings.ini was changed by Rusty Explorer (Control Panel > Rustify My Windows): sent to every window,
/// so that an open one reads it again instead of writing the old values when it closes.
pub fn is_settings_message(msg: u32, app: &str) -> bool {
    use std::sync::OnceLock;
    static M: OnceLock<u32> = OnceLock::new();
    // registered messages start at 0xC000
    let mine = msg >= 0xC000 && msg == *M.get_or_init(|| unsafe { RegisterWindowMessageW(wz(&format!("RustifyMyWindows.{}", app.trim_start_matches("Rusty"))).as_ptr()) });
    if mine {
        // the language may be what changed
        crate::i18n::reload();
    }
    mine
}

/// Write panics and native crashes to %APPDATA%\<app>\crash.log (the apps have no console).
pub fn log_panics(app: &'static str) {
    crash::install(data_dir(app), app, env!("CARGO_PKG_VERSION"));
}
