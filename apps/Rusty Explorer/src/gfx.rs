//! GDI drawing toolkit: theme, fonts, back buffers, primitives and a custom
//! overlay scrollbar. Everything is custom drawn for speed and a consistent look.
use crate::gpu;
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

pub const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
pub fn blend(a: COLORREF, b: COLORREF, t: f32) -> COLORREF {
    let c = |s: u32| -> u32 {
        let x = ((a >> s) & 0xFF) as f32;
        let y = ((b >> s) & 0xFF) as f32;
        ((x * t + y * (1.0 - t)).round() as u32).min(255) << s
    };
    c(0) | c(8) | c(16)
}

static DARK: AtomicBool = AtomicBool::new(true);
static ACCENT: AtomicU32 = AtomicU32::new(rgb(0, 120, 215));

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: COLORREF,
    pub surface: COLORREF,
    pub sidebar: COLORREF,
    pub text: COLORREF,
    pub dim: COLORREF,
    pub hover: COLORREF,
    pub press: COLORREF,
    pub sel: COLORREF,
    pub sel_hover: COLORREF,
    pub border: COLORREF,
    pub input: COLORREF,
    pub accent: COLORREF,
    pub accent_text: COLORREF,
    pub taskbar: COLORREF,
    pub flyout: COLORREF,
    pub danger: COLORREF,
    pub warn: COLORREF,
    pub scroll: COLORREF,
}

pub fn theme() -> Theme {
    let dark = DARK.load(Ordering::Relaxed);
    let accent = ACCENT.load(Ordering::Relaxed);
    if dark {
        let bg = rgb(25, 25, 25);
        Theme {
            dark,
            bg,
            surface: rgb(32, 32, 32),
            sidebar: rgb(28, 28, 28),
            text: rgb(240, 240, 240),
            dim: rgb(160, 160, 160),
            hover: rgb(45, 45, 45),
            press: rgb(55, 55, 55),
            sel: blend(accent, bg, 0.38),
            sel_hover: blend(accent, bg, 0.48),
            border: rgb(52, 52, 52),
            input: rgb(43, 43, 43),
            accent: lighten_for_dark(accent),
            accent_text: rgb(0, 0, 0),
            taskbar: rgb(30, 30, 30),
            flyout: rgb(38, 38, 38),
            danger: rgb(232, 72, 85),
            warn: rgb(252, 185, 0),
            scroll: rgb(130, 130, 130),
        }
    } else {
        let bg = rgb(255, 255, 255);
        Theme {
            dark,
            bg,
            surface: rgb(243, 243, 243),
            sidebar: rgb(249, 249, 249),
            text: rgb(26, 26, 26),
            dim: rgb(96, 96, 96),
            hover: rgb(232, 232, 232),
            press: rgb(220, 220, 220),
            sel: blend(accent, bg, 0.22),
            sel_hover: blend(accent, bg, 0.30),
            border: rgb(222, 222, 222),
            input: rgb(255, 255, 255),
            accent,
            accent_text: rgb(255, 255, 255),
            taskbar: rgb(238, 238, 238),
            flyout: rgb(249, 249, 249),
            danger: rgb(196, 43, 28),
            warn: rgb(157, 93, 0),
            scroll: rgb(140, 140, 140),
        }
    }
}
fn lighten_for_dark(c: COLORREF) -> COLORREF {
    let r = c & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = (c >> 16) & 0xFF;
    let lum = (r * 299 + g * 587 + b * 114) / 1000;
    if lum < 110 {
        blend(c, rgb(255, 255, 255), 0.55)
    } else {
        c
    }
}
pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// Re-read the system theme and accent colour. Returns true if anything changed.
pub fn refresh_theme(force: Option<bool>) -> bool {
    let dark = force.unwrap_or_else(|| {
        reg_get_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "AppsUseLightTheme") == Some(0)
    });
    let mut argb = 0u32;
    let mut opaque = 0;
    // (what the user chose; the window manager may only take it at the next sign-in)
    let chosen = reg_get_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\DWM", "AccentColor");
    let accent = unsafe {
        if let Some(c) = chosen {
            c & 0xFF_FFFF
        } else if DwmGetColorizationColor(&mut argb, &mut opaque) == 0 {
            rgb(((argb >> 16) & 0xFF) as u8, ((argb >> 8) & 0xFF) as u8, (argb & 0xFF) as u8)
        } else {
            rgb(0, 120, 215)
        }
    };
    let changed = DARK.swap(dark, Ordering::Relaxed) != dark || ACCENT.swap(accent, Ordering::Relaxed) != accent;
    enable_dark_menus(dark);
    changed
}

pub fn sc(v: i32, dpi: u32) -> i32 {
    (v as i64 * dpi as i64 / 96) as i32
}

// ------------------------------------------------------------------ fonts
pub struct Fonts {
    pub dpi: u32,
    pub ui: HFONT,
    pub bold: HFONT,
    pub small: HFONT,
    pub title: HFONT,
    pub big: HFONT,
    pub icon: HFONT,
    pub icon_sm: HFONT,
    pub icon_lg: HFONT,
    pub icon_xl: HFONT,
    /// The number and the sign on a taskbar button.
    pub badge: HFONT,
    pub badge_icon: HFONT,
}
pub fn icon_face() -> &'static str {
    static FACE: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    FACE.get_or_init(|| {
        if path_exists(&expand_env("%WINDIR%\\Fonts\\SegoeIcons.ttf")) {
            "Segoe Fluent Icons"
        } else {
            "Segoe MDL2 Assets"
        }
    })
}
pub fn mkfont(px: i32, weight: i32, face: &str) -> HFONT {
    unsafe { CreateFontW(-px, 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wz(face).as_ptr()) }
}
impl Fonts {
    pub fn new(dpi: u32) -> Fonts {
        Fonts {
            dpi,
            ui: mkfont(sc(12, dpi), 400, "Segoe UI"),
            bold: mkfont(sc(12, dpi), 600, "Segoe UI"),
            small: mkfont(sc(11, dpi), 400, "Segoe UI"),
            title: mkfont(sc(14, dpi), 600, "Segoe UI"),
            big: mkfont(sc(20, dpi), 600, "Segoe UI"),
            icon: mkfont(sc(16, dpi), 400, icon_face()),
            icon_sm: mkfont(sc(12, dpi), 400, icon_face()),
            icon_lg: mkfont(sc(20, dpi), 400, icon_face()),
            icon_xl: mkfont(sc(36, dpi), 400, icon_face()),
            badge: mkfont(sc(10, dpi), 600, "Segoe UI"),
            badge_icon: mkfont(sc(9, dpi), 400, icon_face()),
        }
    }
}
impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            for f in [self.ui, self.bold, self.small, self.title, self.big, self.icon, self.icon_sm, self.icon_lg, self.icon_xl, self.badge, self.badge_icon] {
                DeleteObject(f);
            }
        }
    }
}

/// Segoe MDL2 / Fluent icon code points.
#[allow(dead_code)]
pub mod g {
    pub const BACK: char = '\u{E72B}';
    pub const FORWARD: char = '\u{E72A}';
    pub const UP: char = '\u{E74A}';
    pub const REFRESH: char = '\u{E72C}';
    pub const SEARCH: char = '\u{E721}';
    pub const ADD: char = '\u{E710}';
    pub const CLOSE: char = '\u{E711}';
    pub const CHEVRON_DOWN: char = '\u{E70D}';
    pub const CHEVRON_LEFT: char = '\u{E76B}';
    pub const CHEVRON_RIGHT: char = '\u{E76C}';
    pub const CHEVRON_UP: char = '\u{E70E}';
    pub const MORE: char = '\u{E712}';
    pub const MENU: char = '\u{E700}';
    pub const HOME: char = '\u{E80F}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const DRIVE: char = '\u{EDA2}';
    pub const MAP_DRIVE: char = '\u{E8CE}';
    pub const NETWORK: char = '\u{E968}';
    pub const GLOBE: char = '\u{E774}';
    pub const PIN: char = '\u{E718}';
    pub const UNPIN: char = '\u{E77A}';
    pub const DELETE: char = '\u{E74D}';
    pub const RENAME: char = '\u{E8AC}';
    pub const COPY: char = '\u{E8C8}';
    pub const CUT: char = '\u{E8C6}';
    pub const PASTE: char = '\u{E77F}';
    pub const NEW_FOLDER: char = '\u{E8F4}';
    pub const LIST: char = '\u{E8FD}';
    pub const GRID: char = '\u{F0E2}';
    pub const TILES: char = '\u{ECA5}';
    pub const VOLUME0: char = '\u{E992}';
    pub const VOLUME1: char = '\u{E993}';
    pub const VOLUME2: char = '\u{E994}';
    pub const VOLUME3: char = '\u{E995}';
    pub const MUTE: char = '\u{E74F}';
    pub const WIFI: char = '\u{E701}';
    pub const ETHERNET: char = '\u{E839}';
    pub const NO_NET: char = '\u{F384}';
    pub const BELL_OFF: char = '\u{E7ED}';
    pub const BELL: char = '\u{EA8F}';
    pub const CALENDAR: char = '\u{E787}';
    pub const POWER: char = '\u{E7E8}';
    pub const SETTINGS: char = '\u{E713}';
    pub const LOCK: char = '\u{E72E}';
    pub const SIGNOUT: char = '\u{F3B1}';
    pub const SLEEP: char = '\u{E708}';
    pub const RESTART: char = '\u{E777}';
    /// A disk: what is open is saved there.
    pub const HIBERNATE: char = '\u{EDA2}';
    pub const PC: char = '\u{E977}';
    pub const RECYCLE: char = '\u{E74D}';
    pub const PICTURES: char = '\u{EB9F}';
    pub const MUSIC: char = '\u{EC4F}';
    pub const VIDEO: char = '\u{E714}';
    pub const DOWNLOAD: char = '\u{E896}';
    pub const DOCUMENT: char = '\u{E8A5}';
    pub const DESKTOP: char = '\u{E7F4}';
    pub const STAR: char = '\u{E734}';
    pub const CLOUD: char = '\u{E753}';
    pub const SERVER: char = '\u{E839}';
    pub const INFO: char = '\u{E946}';
    pub const WARNING: char = '\u{E7BA}';
    pub const ERROR: char = '\u{E783}';
    pub const PAUSE: char = '\u{E769}';
    pub const PLAY: char = '\u{E768}';
    pub const STOP: char = '\u{E71A}';
    pub const CHECK: char = '\u{E73E}';
    pub const SORT: char = '\u{E8CB}';
    pub const FILTER: char = '\u{E71C}';
    pub const APPS: char = '\u{E71D}';
    pub const TERMINAL: char = '\u{E756}';
    pub const USER: char = '\u{E77B}';
    pub const RUN: char = '\u{E7C4}';
    pub const EXPLORER: char = '\u{EC50}';
    pub const TASKMGR: char = '\u{E9D9}';
    pub const EDIT: char = '\u{E70F}';
    pub const SECTION: char = '\u{E8A4}';
    pub const EYE: char = '\u{E7B3}';
    pub const TAB: char = '\u{E8A0}';
    // file manager views and panes
    pub const VIEW_XL: char = '\u{E8B9}';
    pub const VIEW_LARGE: char = '\u{E8A9}';
    pub const VIEW_MEDIUM: char = '\u{F0E2}';
    pub const VIEW_SMALL: char = '\u{E179}';
    pub const VIEW_DETAILS: char = '\u{E80A}';
    pub const VIEW_CONTENT: char = '\u{E8B8}';
    pub const VIEW: char = '\u{E890}';
    pub const PANE_RIGHT: char = '\u{E90D}';
    pub const PANE_LEFT: char = '\u{E90C}';
    pub const PREVIEW: char = '\u{E8A1}';
    pub const CHECKBOX: char = '\u{E739}';
    pub const COMPACT: char = '\u{E8B2}';
    pub const RADIO_DOT: char = '\u{ECCC}';
    pub const BATTERY: [char; 11] = [
        '\u{EBA0}', '\u{EBA1}', '\u{EBA2}', '\u{EBA3}', '\u{EBA4}', '\u{EBA5}', '\u{EBA6}', '\u{EBA7}', '\u{EBA8}', '\u{EBA9}', '\u{EBAA}',
    ];
    pub const BATTERY_CHARGING: [char; 11] = [
        '\u{EBAB}', '\u{EBAC}', '\u{EBAD}', '\u{EBAE}', '\u{EBAF}', '\u{EBB0}', '\u{EBB1}', '\u{EBB2}', '\u{EBB3}', '\u{EBB4}', '\u{EBB5}',
    ];
}

// ------------------------------------------------------------------ back buffer
pub struct BackBuf {
    /// Instead of the rest, when the window is drawn with the graphics card.
    gpu: gpu::Surface,
    /// Never with the graphics card.
    plain: bool,
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}
impl Default for BackBuf {
    fn default() -> Self {
        BackBuf { gpu: gpu::Surface::default(), plain: false, dc: 0, bmp: 0, old: 0, w: 0, h: 0 }
    }
}
impl BackBuf {
    /// For a window that is better drawn without the graphics card.
    pub fn plain() -> BackBuf {
        let mut b = BackBuf::default();
        b.plain = true;
        b
    }
    /// The DC to draw a window of this size on; then call `present`.
    pub fn prepare(&mut self, wdc: HDC, w: i32, h: i32) -> HDC {
        if !self.plain {
            if let Some(dc) = self.gpu.begin(wdc, w, h) {
                return dc;
            }
        }
        unsafe {
            if self.dc == 0 {
                self.dc = CreateCompatibleDC(wdc);
            }
            if self.bmp == 0 || w > self.w || h > self.h {
                if self.bmp != 0 {
                    SelectObject(self.dc, self.old);
                    DeleteObject(self.bmp);
                }
                self.w = w.max(self.w).max(1);
                self.h = h.max(self.h).max(1);
                self.bmp = CreateCompatibleBitmap(wdc, self.w, self.h);
                self.old = SelectObject(self.dc, self.bmp);
            }
        }
        self.dc
    }
    pub fn present(&self, wdc: HDC, r: &RECT) {
        if self.gpu.drawing() {
            return self.gpu.end(&[r.left, r.top, r.right, r.bottom]);
        }
        unsafe { BitBlt(wdc, r.left, r.top, r.right - r.left, r.bottom - r.top, self.dc, r.left, r.top, SRCCOPY) };
    }
    pub fn release(&mut self) {
        self.gpu = gpu::Surface::default();
        unsafe {
            if self.bmp != 0 {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                self.bmp = 0;
            }
            self.w = 0;
            self.h = 0;
        }
    }
}
impl Drop for BackBuf {
    fn drop(&mut self) {
        self.release();
        if self.dc != 0 {
            unsafe { DeleteDC(self.dc) };
        }
    }
}

/// Run `draw` against a back buffer and present it inside WM_PAINT.
pub fn paint(hwnd: HWND, bb: &mut BackBuf, draw: impl FnOnce(HDC, RECT)) {
    unsafe {
        let mut ps: PAINTSTRUCT = zeroed();
        let wdc = BeginPaint(hwnd, &mut ps);
        let rc = client_rect(hwnd);
        let dc = bb.prepare(wdc, rc.right.max(1), rc.bottom.max(1));
        let saved = SaveDC(dc);
        IntersectClipRect(dc, ps.rcPaint.left, ps.rcPaint.top, ps.rcPaint.right, ps.rcPaint.bottom);
        draw(dc, rc);
        RestoreDC(dc, saved);
        bb.present(wdc, &ps.rcPaint);
        EndPaint(hwnd, &ps);
    }
}

/// Draw into a bitmap and save it (the development screenshots).
pub fn draw_to_png(path: &str, w: i32, h: i32, draw: impl FnOnce(HDC, RECT)) {
    unsafe {
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let dc = CreateCompatibleDC(0);
        let bmp = CreateDIBSection(dc, &bi, 0, &mut bits, 0, 0);
        if bmp == 0 || bits.is_null() {
            return;
        }
        let old = SelectObject(dc, bmp);
        draw(dc, rc(0, 0, w, h));
        GdiFlush();
        let mut px = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
        px.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        if let Err(e) = crate::capture::save_png(path, w as u32, h as u32, &px) {
            error!("{path}: {e}");
        }
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
    }
}

// ------------------------------------------------------------------ primitives
pub fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT { left: l, top: t, right: r, bottom: b }
}
pub fn rcw(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}
pub fn hit(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
pub fn inflate(r: &RECT, dx: i32, dy: i32) -> RECT {
    RECT { left: r.left - dx, top: r.top - dy, right: r.right + dx, bottom: r.bottom + dy }
}
pub fn width(r: &RECT) -> i32 {
    r.right - r.left
}
pub fn height(r: &RECT) -> i32 {
    r.bottom - r.top
}
pub fn intersects(a: &RECT, b: &RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

pub fn fill(dc: HDC, r: &RECT, c: COLORREF) {
    unsafe {
        SetDCBrushColor(dc, c);
        FillRect(dc, r, GetStockObject(DC_BRUSH));
    }
}
/// A filled rectangle with round, smooth corners.
pub fn round_fill(dc: HDC, r: &RECT, radius: i32, c: COLORREF) {
    let d = (radius * 2).min(width(r)).min(height(r));
    if d < 2 {
        return fill(dc, r, c);
    }
    if gpu::on(dc) && gpu::round(dc, &[r.left, r.top, r.right, r.bottom], d as f32 / 2.0, 0.0, c) {
        return;
    }
    let (a, b) = (d / 2, d - d / 2);
    fill(dc, &rc(r.left + a, r.top, r.right - b, r.bottom), c);
    fill(dc, &rc(r.left, r.top + a, r.left + a, r.bottom - b), c);
    fill(dc, &rc(r.right - b, r.top + a, r.right, r.bottom - b), c);
    corners(dc, r, d, 0.0, c);
}
/// The one pixel outline of a rectangle with round, smooth corners.
pub fn round_frame(dc: HDC, r: &RECT, radius: i32, c: COLORREF) {
    let d = (radius * 2).min(width(r)).min(height(r));
    if d < 2 {
        return frame(dc, r, c);
    }
    if gpu::on(dc) && gpu::round(dc, &[r.left, r.top, r.right, r.bottom], d as f32 / 2.0, 1.0, c) {
        return;
    }
    let (a, b) = (d / 2, d - d / 2);
    fill(dc, &rc(r.left + a, r.top, r.right - b, r.top + 1), c);
    fill(dc, &rc(r.left + a, r.bottom - 1, r.right - b, r.bottom), c);
    fill(dc, &rc(r.left, r.top + a, r.left + 1, r.bottom - b), c);
    fill(dc, &rc(r.right - 1, r.top + a, r.right, r.bottom - b), c);
    corners(dc, r, d, 1.0, c);
}
/// The four quarters of a circle `d` wide, in the corners of `r`.
fn corners(dc: HDC, r: &RECT, d: i32, line: f32, c: COLORREF) {
    let px = pill_pixels(d, d, line, c);
    let (a, b) = (d / 2, d - d / 2);
    with_pixels(dc, d, d, &px, |mdc| {
        for (x, y, sx, sy, w, h) in [(r.left, r.top, 0, 0, a, a), (r.right - b, r.top, a, 0, b, a), (r.left, r.bottom - b, 0, a, a, b), (r.right - b, r.bottom - b, a, a, b, b)] {
            unsafe { AlphaBlend(dc, x, y, w, h, mdc, sx, sy, w, h, PIXEL_ALPHA) };
        }
    });
}
const PIXEL_ALPHA: BLENDFUNCTION = BLENDFUNCTION { BlendOp: AC_SRC_OVER, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 /*AC_SRC_ALPHA*/ };
/// Run `f` with a DC that holds these premultiplied pixels.
fn with_pixels(dc: HDC, w: i32, h: i32, px: &[u32], f: impl FnOnce(HDC)) {
    if w <= 0 || h <= 0 || px.len() < (w * h) as usize {
        return;
    }
    unsafe {
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = -h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let mdc = CreateCompatibleDC(dc);
        let bmp = CreateDIBSection(mdc, &bi, 0, &mut bits, 0, 0);
        if bmp != 0 && !bits.is_null() {
            std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u32, (w * h) as usize);
            let old = SelectObject(mdc, bmp);
            f(mdc);
            SelectObject(mdc, old);
        }
        if bmp != 0 {
            DeleteObject(bmp);
        }
        DeleteDC(mdc);
    }
}
/// Draw premultiplied pixels over what is there.
pub fn blend_pixels(dc: HDC, x: i32, y: i32, w: i32, h: i32, px: &[u32]) {
    if gpu::on(dc) && gpu::picture(dc, &[x, y, x + w, y + h], w, h, px, false) {
        return;
    }
    with_pixels(dc, w, h, px, |mdc| unsafe {
        AlphaBlend(dc, x, y, w, h, mdc, 0, 0, w, h, PIXEL_ALPHA);
    });
}
/// The premultiplied pixels of a shape with round ends, `line` > 0 for an outline.
fn pill_pixels(w: i32, h: i32, line: f32, c: COLORREF) -> Vec<u32> {
    let rad = w.min(h) as f32 / 2.0;
    let mut px = vec![0u32; (w * h) as usize];
    for (i, p) in px.iter_mut().enumerate() {
        let (x, y) = ((i as i32 % w) as f32 + 0.5, (i as i32 / w) as f32 + 0.5);
        // distance to the segment or point in the middle
        let dx = x - x.clamp(rad, w as f32 - rad);
        let dy = y - y.clamp(rad, h as f32 - rad);
        let d = (dx * dx + dy * dy).sqrt();
        let mut a = (rad - d + 0.5).clamp(0.0, 1.0);
        if line > 0.0 {
            a = a.min((d - (rad - line) + 0.5).clamp(0.0, 1.0));
        }
        let ch = |v: u32| (v as f32 * a + 0.5) as u32;
        *p = ch(255) << 24 | ch(c as u32 & 0xff) << 16 | ch(c as u32 >> 8 & 0xff) << 8 | ch(c as u32 >> 16 & 0xff);
    }
    px
}
/// A small shape with round ends and smooth edges (switches, knobs); `line` > 0 draws only
/// an outline that thick.
pub fn pill(dc: HDC, r: &RECT, line: f32, c: COLORREF) {
    let (w, h) = (width(r), height(r));
    if w <= 0 || h <= 0 || w > 4096 || h > 512 {
        return;
    }
    if gpu::on(dc) && gpu::round(dc, &[r.left, r.top, r.right, r.bottom], w.min(h) as f32 / 2.0, line, c) {
        return;
    }
    blend_pixels(dc, r.left, r.top, w, h, &pill_pixels(w, h, line, c));
}
pub fn frame(dc: HDC, r: &RECT, c: COLORREF) {
    fill(dc, &rc(r.left, r.top, r.right, r.top + 1), c);
    fill(dc, &rc(r.left, r.bottom - 1, r.right, r.bottom), c);
    fill(dc, &rc(r.left, r.top, r.left + 1, r.bottom), c);
    fill(dc, &rc(r.right - 1, r.top, r.right, r.bottom), c);
}
pub fn hline(dc: HDC, x1: i32, x2: i32, y: i32, c: COLORREF) {
    fill(dc, &rc(x1, y, x2, y + 1), c);
}
pub fn vline(dc: HDC, x: i32, y1: i32, y2: i32, c: COLORREF) {
    fill(dc, &rc(x, y1, x + 1, y2), c);
}

pub fn text_w(dc: HDC, s: &[u16], r: &RECT, c: COLORREF, font: HFONT, flags: u32) {
    if s.is_empty() {
        return;
    }
    unsafe {
        SelectObject(dc, font);
        SetTextColor(dc, c);
        SetBkMode(dc, TRANSPARENT);
        let mut rr = *r;
        DrawTextW(dc, s.as_ptr(), s.len() as i32, &mut rr, flags | DT_NOPREFIX);
    }
}
pub fn text(dc: HDC, s: &str, r: &RECT, c: COLORREF, font: HFONT, flags: u32) {
    text_w(dc, &w(crate::i18n::drawn(s)), r, c, font, flags);
}
/// Single line, vertically centred, ellipsised.
pub fn label(dc: HDC, s: &str, r: &RECT, c: COLORREF, font: HFONT) {
    text(dc, s, r, c, font, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
}
pub fn label_w(dc: HDC, s: &[u16], r: &RECT, c: COLORREF, font: HFONT) {
    text_w(dc, s, r, c, font, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
}
pub fn measure(dc: HDC, font: HFONT, s: &str) -> i32 {
    let ws = w(crate::i18n::drawn(s));
    measure_w(dc, font, &ws)
}
pub fn measure_w(dc: HDC, font: HFONT, s: &[u16]) -> i32 {
    unsafe {
        SelectObject(dc, font);
        let mut sz = SIZE::default();
        GetTextExtentPoint32W(dc, s.as_ptr(), s.len() as i32, &mut sz);
        sz.cx
    }
}
/// Text in the middle of a one-line EDIT control, whatever its height: Windows draws it at the
/// top. The control's client area becomes one line high; the rest keeps its background. A
/// WS_BORDER is drawn here, because the control would draw it around the line only.
pub fn center_edit(h: HWND) {
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE);
        let border = style as u32 & WS_BORDER != 0;
        if border {
            SetWindowLongPtrW(h, GWL_STYLE, style & !(WS_BORDER as isize));
        }
        SetWindowSubclass(h, centered_edit, 0x7E, border as usize);
        crate::coloremoji::edit(h);
        SetWindowPos(h, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}
unsafe extern "system" fn centered_edit(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, border: usize) -> LRESULT {
    const WM_GETFONT: u32 = 0x31;
    const WM_NCCALCSIZE: u32 = 0x83;
    const WM_NCPAINT: u32 = 0x85;
    #[link(name = "user32")]
    extern "system" {
        fn GetWindowDC(h: HWND) -> HDC;
    }
    let r = DefSubclassProc(h, msg, wp, lp);
    match msg {
        WM_NCCALCSIZE if lp != 0 => {
            // both forms of the message start with the rectangle
            let rc = &mut *(lp as *mut RECT);
            let dc = GetDC(h);
            let old = SelectObject(dc, SendMessageW(h, WM_GETFONT, 0, 0));
            let mut sz = SIZE::default();
            GetTextExtentPoint32W(dc, wz("Ag").as_ptr(), 2, &mut sz);
            SelectObject(dc, old);
            ReleaseDC(h, dc);
            let spare = height(rc) - sz.cy;
            if spare > 0 {
                rc.top += spare / 2;
                rc.bottom = rc.top + sz.cy;
            }
            if border != 0 {
                rc.left += 4;
                rc.right -= 4;
            }
        }
        WM_SETFONT => {
            SetWindowPos(h, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        // above and below the line
        WM_NCPAINT | WM_PAINT => {
            let (w, mut c) = (window_rect(h), client_rect(h));
            MapWindowPoints(h, 0, &mut c as *mut RECT as *mut POINT, 2);
            let edge = if GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_CLIENTEDGE != 0 {
                GetSystemMetrics(46 /*SM_CYEDGE*/)
            } else {
                0
            };
            let dc = GetWindowDC(h);
            let brush = SendMessageW(GetParent(h), if IsWindowEnabled(h) != 0 { WM_CTLCOLOREDIT } else { WM_CTLCOLORSTATIC }, dc as usize, h);
            if brush != 0 {
                let (l, r) = if border != 0 { (0, width(&w)) } else { (c.left - w.left, c.right - w.left) };
                if border != 0 {
                    FillRect(dc, &rc(0, 0, c.left - w.left, height(&w)), brush);
                    FillRect(dc, &rc(c.right - w.left, 0, r, height(&w)), brush);
                }
                FillRect(dc, &rc(l, edge, r, c.top - w.top), brush);
                FillRect(dc, &rc(l, c.bottom - w.top, r, height(&w) - edge), brush);
            }
            if border != 0 {
                frame(dc, &rc(0, 0, width(&w), height(&w)), theme().accent);
            }
            ReleaseDC(h, dc);
        }
        // a click there is a click on the text
        WM_NCHITTEST => return 1, // HTCLIENT
        _ => {}
    }
    r
}
pub fn glyph(dc: HDC, font: HFONT, ch: char, r: &RECT, c: COLORREF) {
    let mut buf = [0u16; 2];
    let s = ch.encode_utf16(&mut buf);
    text_w(dc, s, r, c, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOCLIP);
}
/// Our own start "logo": a 2x2 grid of rounded tiles.
pub fn draw_logo(dc: HDC, r: &RECT, c: COLORREF, dpi: u32) {
    let s = sc(8, dpi);
    let gap = sc(2, dpi).max(1);
    let cx = (r.left + r.right) / 2;
    let cy = (r.top + r.bottom) / 2;
    let x0 = cx - s - gap / 2;
    let y0 = cy - s - gap / 2;
    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        let x = x0 + dx * (s + gap);
        let y = y0 + dy * (s + gap);
        round_fill(dc, &rcw(x, y, s, s), sc(2, dpi), c);
    }
}
/// A progress bar with rounded ends.
pub fn progress_bar(dc: HDC, r: &RECT, frac: f64, t: &Theme, color: COLORREF) {
    let h = height(r);
    round_fill(dc, r, h / 2, t.border);
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        let w = ((width(r) as f64) * f).round() as i32;
        round_fill(dc, &rc(r.left, r.top, r.left + w.max(h), r.bottom), h / 2, color);
    }
}

/// Translucent fill (used for rubber band selection).
pub fn alpha_fill(dc: HDC, r: &RECT, c: COLORREF, alpha: u8) {
    if width(r) <= 0 || height(r) <= 0 || gpu::on(dc) && gpu::fill(dc, &[r.left, r.top, r.right, r.bottom], c, alpha) {
        return;
    }
    unsafe {
        let mdc = CreateCompatibleDC(dc);
        let bmp = CreateCompatibleBitmap(dc, 1, 1);
        let old = SelectObject(mdc, bmp);
        fill(mdc, &rc(0, 0, 1, 1), c);
        AlphaBlend(dc, r.left, r.top, width(r), height(r), mdc, 0, 0, 1, 1, BLENDFUNCTION { BlendOp: AC_SRC_OVER, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: 0 });
        SelectObject(mdc, old);
        DeleteObject(bmp);
        DeleteDC(mdc);
    }
}

// ------------------------------------------------------------------ scrollbar
#[derive(Default)]
pub struct VScroll {
    pub pos: i32,
    pub content: i32,
    pub view: i32,
    drag: Option<(i32, i32)>,
    pub hot: bool,
}
impl VScroll {
    pub fn max(&self) -> i32 {
        (self.content - self.view).max(0)
    }
    pub fn set(&mut self, content: i32, view: i32) {
        self.content = content;
        self.view = view;
        self.clamp();
    }
    pub fn clamp(&mut self) {
        self.pos = self.pos.clamp(0, self.max());
    }
    pub fn by(&mut self, d: i32) -> bool {
        let old = self.pos;
        self.pos += d;
        self.clamp();
        old != self.pos
    }
    pub fn ensure_visible(&mut self, top: i32, bottom: i32) -> bool {
        let old = self.pos;
        if top < self.pos {
            self.pos = top;
        } else if bottom > self.pos + self.view {
            self.pos = bottom - self.view;
        }
        self.clamp();
        old != self.pos
    }
    /// Thumb extent (start, end) along a track starting at `start` of length `len`.
    fn span(&self, start: i32, len: i32) -> Option<(i32, i32)> {
        if self.content <= self.view || self.view <= 0 {
            return None;
        }
        let tl = (len as i64 * self.view as i64 / self.content as i64).max(24.min(len as i64)) as i32;
        let a = start + ((len - tl) as i64 * self.pos as i64 / self.max().max(1) as i64) as i32;
        Some((a, a + tl))
    }
    fn thumb(&self, track: &RECT) -> Option<RECT> {
        let (a, b) = self.span(track.top, height(track))?;
        Some(rc(track.left, a, track.right, b))
    }
    // ---- the same scrollbar laid out horizontally (List view)
    pub fn draw_h(&self, dc: HDC, track: &RECT, t: &Theme, dpi: u32) {
        if let Some((a, b)) = self.span(track.left, width(track)) {
            let wide = self.hot || self.drag.is_some();
            let h = if wide { sc(6, dpi) } else { sc(3, dpi) };
            let r = rc(a + sc(2, dpi), track.bottom - h - sc(2, dpi), b - sc(2, dpi), track.bottom - sc(2, dpi));
            if wide {
                fill(dc, track, blend(t.bg, t.surface, 0.5));
            }
            round_fill(dc, &r, h / 2, t.scroll);
        }
    }
    pub fn press_h(&mut self, x: i32, y: i32, track: &RECT) -> bool {
        if !hit(track, x, y) || !self.visible() {
            return false;
        }
        if let Some((a, b)) = self.span(track.left, width(track)) {
            if x >= a && x < b {
                self.drag = Some((x, self.pos));
            } else if x < a {
                self.by(-self.view);
            } else {
                self.by(self.view);
            }
        }
        true
    }
    pub fn drag_to_h(&mut self, x: i32, track: &RECT) -> bool {
        if let (Some((x0, p0)), Some((a, b))) = (self.drag, self.span(track.left, width(track))) {
            let free = (width(track) - (b - a)).max(1);
            self.pos = p0 + ((x - x0) as i64 * self.max() as i64 / free as i64) as i32;
            self.clamp();
            return true;
        }
        false
    }
    pub fn visible(&self) -> bool {
        self.content > self.view
    }
    pub fn draw(&self, dc: HDC, track: &RECT, t: &Theme, dpi: u32) {
        if let Some(th) = self.thumb(track) {
            let wide = self.hot || self.drag.is_some();
            let w = if wide { sc(6, dpi) } else { sc(3, dpi) };
            let r = rc(track.right - w - sc(2, dpi), th.top + sc(2, dpi), track.right - sc(2, dpi), th.bottom - sc(2, dpi));
            if wide {
                fill(dc, track, blend(t.bg, t.surface, 0.5));
            }
            round_fill(dc, &r, w / 2, t.scroll);
        }
    }
    /// Mouse down in the track. Returns true if handled.
    pub fn press(&mut self, x: i32, y: i32, track: &RECT) -> bool {
        if !hit(track, x, y) || !self.visible() {
            return false;
        }
        if let Some(th) = self.thumb(track) {
            if y >= th.top && y < th.bottom {
                self.drag = Some((y, self.pos));
            } else if y < th.top {
                self.by(-self.view);
            } else {
                self.by(self.view);
            }
        }
        true
    }
    pub fn drag_to(&mut self, y: i32, track: &RECT) -> bool {
        if let (Some((y0, p0)), Some(th)) = (self.drag, self.thumb(track)) {
            let free = (height(track) - height(&th)).max(1);
            self.pos = p0 + ((y - y0) as i64 * self.max() as i64 / free as i64) as i32;
            self.clamp();
            return true;
        }
        false
    }
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
    pub fn release(&mut self) -> bool {
        self.drag.take().is_some()
    }
}
