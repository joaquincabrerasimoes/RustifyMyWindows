//! The taskbar's panels (network, volume, quick settings, battery, notification
//! center, hidden icons) slide out from under the taskbar, whatever edge it is
//! on, and back under it when they close.
//!
//! What moves is a picture of the panel, in a window and a thread of its own, so
//! the slide stays smooth while the panel loads what it shows. The real panel is
//! in its place from the start, with the keyboard focus but clipped away, and
//! shows itself when the picture arrives. Closing is only the picture: the panel
//! is gone at once. The GPU moves the picture (`gpu.rs`); without one, the processor does.
mod gpu;
pub use gpu::{warm, Carry};

use crate::sys::*;
use crate::util::*;
use crate::{config, gfx, taskbar};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// To the panel: draw yourself on the DC in wparam.
pub const WM_PICTURE: u32 = WM_APP + 930;
/// To the panel: the picture is in place, call `arrived`.
pub const WM_ARRIVED: u32 = WM_APP + 931;

const OPEN_MS: f32 = 220.0;
const CLOSE_MS: f32 = 150.0;

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmFlush() -> HRESULT;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetWindowRgn(h: HWND, rgn: HRGN) -> i32;
    fn UpdateLayeredWindow(h: HWND, screen: HDC, pos: *const POINT, size: *const SIZE, src: HDC, src_pos: *const POINT, key: u32, blend: *const BLENDFUNCTION, flags: u32) -> BOOL;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn FillRgn(dc: HDC, rgn: HRGN, br: HBRUSH) -> BOOL;
}

/// A picture of a panel, its corners transparent.
pub struct Pic {
    bmp: HBITMAP,
    bits: *mut u32,
    w: i32,
    h: i32,
}
unsafe impl Send for Pic {}
unsafe impl Sync for Pic {}
impl Pic {
    /// A bitmap can be in one DC at a time: a picture that turns back needs its own.
    fn copy(&self) -> Option<Pic> {
        unsafe {
            let dc = CreateCompatibleDC(0);
            let made = dib(dc, self.w, self.h);
            DeleteDC(dc);
            let (bmp, px) = made?;
            px.copy_from_slice(std::slice::from_raw_parts(self.bits, px.len()));
            Some(Pic { bmp, bits: px.as_mut_ptr(), w: self.w, h: self.h })
        }
    }
}
impl Drop for Pic {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.bmp) };
    }
}

/// A panel on its way in.
struct Coming {
    panel: HWND,
    pic: Arc<Pic>,
    /// The panel's shape, given back to it on arrival.
    rgn: HRGN,
    /// How far from its place the picture is.
    off: Arc<AtomicI32>,
    stop: Arc<AtomicBool>,
}

static COMING: Mutex<Vec<Coming>> = Mutex::new(Vec::new());
struct Leaving {
    panel: HWND,
    off: Arc<AtomicI32>,
    stop: Arc<AtomicBool>,
}
static LEAVING: Mutex<Vec<Leaving>> = Mutex::new(Vec::new());

/// Settings > Accessibility > Visual effects > Animation effects. Read from the user's
/// settings, because a remote session reports it off whatever the user chose.
pub fn wanted() -> bool {
    animations()
}

/// Where the slide starts: the side of the taskbar that faces the desktop.
fn bar_line(edge: u8, usable: &RECT) -> i32 {
    match edge {
        config::EDGE_TOP => usable.top,
        config::EDGE_LEFT => usable.left,
        config::EDGE_RIGHT => usable.right,
        _ => usable.bottom,
    }
}

/// How far a panel at `r` moves to be hidden behind `line`.
fn travel(edge: u8, line: i32, r: &RECT) -> i32 {
    match edge {
        config::EDGE_TOP => r.bottom - line,
        config::EDGE_LEFT => r.right - line,
        config::EDGE_RIGHT => line - r.left,
        _ => line - r.top,
    }
    .max(0)
}

/// The part of the panel that shows when it is `off` pixels from its place `r`:
/// its position on the screen, and where that part starts in the picture.
fn visible(edge: u8, line: i32, r: &RECT, off: i32) -> (RECT, POINT) {
    let mut v = *r;
    let mut src = POINT { x: 0, y: 0 };
    match edge {
        config::EDGE_TOP => {
            src.y = (line - (r.top - off)).max(0);
            v.top = r.top - off + src.y;
            v.bottom = r.bottom - off;
        }
        config::EDGE_LEFT => {
            src.x = (line - (r.left - off)).max(0);
            v.left = r.left - off + src.x;
            v.right = r.right - off;
        }
        config::EDGE_RIGHT => {
            v.left = r.left + off;
            v.right = (r.right + off).min(line);
        }
        _ => {
            v.top = r.top + off;
            v.bottom = (r.bottom + off).min(line);
        }
    }
    (v, src)
}

/// The path of a panel: the taskbar's edge, its line, and the panel's place.
#[derive(Clone, Copy)]
struct Path {
    edge: u8,
    line: i32,
    place: RECT,
}
fn path(panel: HWND) -> Path {
    let place = window_rect(panel);
    let edge = taskbar::edge();
    let usable = taskbar::usable_area(unsafe { MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST) });
    Path { edge, line: bar_line(edge, &usable), place }
}

unsafe fn dib(dc: HDC, w: i32, h: i32) -> Option<(HBITMAP, &'static mut [u32])> {
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    let mut bits: *mut c_void = std::ptr::null_mut();
    let bmp = CreateDIBSection(dc, &bi, 0, &mut bits, 0, 0);
    if bmp == 0 || bits.is_null() {
        return None;
    }
    Some((bmp, std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize)))
}

/// Draw a picture of `w` x `h` whose only opaque part is `rgn` (0 = all of it).
fn picture(w: i32, h: i32, rgn: HRGN, draw: impl FnOnce(HDC)) -> Option<Pic> {
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let dc = CreateCompatibleDC(0);
        let mask_dc = CreateCompatibleDC(0);
        let made = (|| {
            let (bmp, px) = dib(dc, w, h)?;
            let pic = Pic { bmp, bits: px.as_mut_ptr(), w, h };
            let old = SelectObject(dc, bmp);
            draw(dc);
            SelectObject(dc, old);
            let (mask, mpx) = dib(mask_dc, w, h)?;
            let old = SelectObject(mask_dc, mask);
            if rgn == 0 {
                mpx.fill(0xFF);
            } else {
                FillRgn(mask_dc, rgn, GetStockObject(0 /*WHITE_BRUSH*/));
            }
            GdiFlush();
            for (p, m) in px.iter_mut().zip(mpx.iter()) {
                *p = if m & 0xFF != 0 { *p | 0xFF00_0000 } else { 0 };
            }
            SelectObject(mask_dc, old);
            DeleteObject(mask);
            Some(pic)
        })();
        DeleteDC(dc);
        DeleteDC(mask_dc);
        made
    }
}

/// A copy of the window's shape, 0 when it has none.
fn shape(h: HWND) -> HRGN {
    unsafe {
        let r = CreateRectRgn(0, 0, 0, 0);
        if GetWindowRgn(h, r) == 0 {
            DeleteObject(r);
            return 0;
        }
        r
    }
}

/// Give the window its shape (it takes over the region). While its picture is
/// still on the way, the window keeps hidden and gets it on arrival.
pub fn set_shape(h: HWND, rgn: HRGN) {
    if let Some(c) = COMING.lock().unwrap().iter_mut().find(|c| c.panel == h) {
        unsafe { DeleteObject(std::mem::replace(&mut c.rgn, rgn)) };
        return;
    }
    unsafe { SetWindowRgn(h, rgn, 1) };
}

/// Hide a window without hiding it: it can still have the focus.
pub fn clip_away(h: HWND) {
    unsafe { SetWindowRgn(h, CreateRectRgn(0, 0, 0, 0), 0) };
}

/// A picture of the window in its place, for the graphics card to move: the window itself is clipped
/// away and keeps the mouse. Also gives its shape, to give back. None: move the window.
/// It sends the window a message: not from inside of its handler (`floating::between`).
pub fn carry(win: HWND) -> Option<(Carry, HRGN)> {
    if !crate::gpu::enabled() {
        return None;
    }
    let r = window_rect(win);
    let rgn = shape(win);
    let pic = picture(gfx::width(&r), gfx::height(&r), rgn, |dc| {
        unsafe { SendMessageW(win, WM_PICTURE, dc as WPARAM, 0) };
    });
    let Some(c) = pic.and_then(|p| Carry::new(&p, r.left, r.top)) else {
        unsafe { DeleteObject(rgn) };
        return None;
    };
    clip_away(win);
    Some((c, rgn))
}
/// The window paints itself, and it is on the screen when this returns.
pub fn repaint(win: HWND) {
    unsafe {
        InvalidateRect(win, std::ptr::null(), 0);
        UpdateWindow(win);
    }
    wait_frame();
}

/// Slide the panel out. Call it when the panel has its place and shape, before showing it.
pub fn open(panel: HWND) {
    let t0 = Instant::now();
    let p = path(panel);
    let far = travel(p.edge, p.line, &p.place);
    let leaving = {
        let mut g = LEAVING.lock().unwrap();
        g.iter().position(|c| c.panel == panel).map(|i| g.remove(i))
    };
    if !wanted() {
        if let Some(old) = leaving { old.stop.store(true, Ordering::SeqCst); }
        return;
    }
    let from = leaving.as_ref().map_or(far, |c| c.off.load(Ordering::SeqCst));
    let rgn = shape(panel);
    let pic = picture(gfx::width(&p.place), gfx::height(&p.place), rgn, |dc| {
        unsafe { SendMessageW(panel, WM_PICTURE, dc as WPARAM, 0) };
    });
    let Some(pic) = pic.filter(|_| far > 0) else {
        unsafe { DeleteObject(rgn) };
        return;
    };
    debug!("slide: the picture of {} took {:?}", class_name(panel), t0.elapsed());
    let pic = Arc::new(pic);
    let off = Arc::new(AtomicI32::new(from));
    let stop = Arc::new(AtomicBool::new(false));
    COMING.lock().unwrap().push(Coming { panel, pic: pic.clone(), rgn, off: off.clone(), stop: stop.clone() });
    clip_away(panel);
    let leaving_stop = leaving.as_ref().map(|c| c.stop.clone());
    let started = std::thread::Builder::new().name("slide-open".into()).spawn(move || {
        if stop.load(Ordering::SeqCst) { return; }
        let ghost = Ghost::new(pic, &p);
        if stop.load(Ordering::SeqCst) { return; }
        ghost.show(&p, from);
        if let Some(old) = leaving { old.stop.store(true, Ordering::SeqCst); }
        ghost.run(&p, from, 0, OPEN_MS * from as f32 / far as f32, &off, &stop);
        if !stop.load(Ordering::SeqCst) {
            // the panel paints itself under the picture, which then goes
            let mut res = 0usize;
            unsafe { SendMessageTimeoutW(panel, WM_ARRIVED, 0, 0, 0, 2000, &mut res) };
            // (a panel that ended without `close` leaves its entry)
            let gone = unsafe { IsWindow(panel) } == 0;
            COMING.lock().unwrap().retain(|c| !(gone && c.panel == panel));
            wait_frame();
        }
    });
    if started.is_err() {
        if let Some(old) = leaving_stop { old.store(true, Ordering::SeqCst); }
        arrived(panel);
    }
}

/// `WM_ARRIVED`: the panel shows itself where its picture is.
pub fn arrived(panel: HWND) {
    let c = {
        let mut g = COMING.lock().unwrap();
        g.iter().position(|c| c.panel == panel).map(|i| g.remove(i))
    };
    if let Some(c) = c {
        unsafe {
            SetWindowRgn(panel, c.rgn, 1);
            InvalidateRect(panel, std::ptr::null(), 0);
            UpdateWindow(panel);
        }
    }
}

/// Slide the panel back under the taskbar. Call it right before destroying the panel.
pub fn close(panel: HWND) {
    let coming = {
        let mut g = COMING.lock().unwrap();
        g.iter().position(|c| c.panel == panel).map(|i| g.remove(i))
    };
    let p = path(panel);
    let far = travel(p.edge, p.line, &p.place);
    let (pic, from, before) = match coming {
        // it hadn't arrived: back from where it is
        Some(c) => {
            // (the panel stays clipped away, or it would be seen whole until it goes; Start gets its shape again when it opens)
            unsafe { DeleteObject(c.rgn) };
            let Some(pic) = c.pic.copy() else {
                c.stop.store(true, Ordering::SeqCst);
                return;
            };
            (Arc::new(pic), c.off.load(Ordering::SeqCst), Some(c.stop))
        }
        None => {
            if !wanted() || unsafe { IsWindowVisible(panel) } == 0 {
                return;
            }
            let rgn = shape(panel);
            let (w, h) = (gfx::width(&p.place), gfx::height(&p.place));
            // Copy the parent and print child controls while its handler may be closing it.
            let pic = picture(w, h, rgn, |dc| unsafe {
                if !crate::gpu::copy_window(panel, dc) {
                    let wdc = GetDC(panel);
                    BitBlt(dc, 0, 0, w, h, wdc, 0, 0, SRCCOPY);
                    ReleaseDC(panel, wdc);
                }
                let parent = window_rect(panel);
                let mut child = GetWindow(panel, 5 /*GW_CHILD*/);
                while child != 0 {
                    if IsWindowVisible(child) != 0 {
                        let r = window_rect(child);
                        let cdc = GetDC(child);
                        BitBlt(dc, r.left - parent.left, r.top - parent.top, r.right - r.left, r.bottom - r.top, cdc, 0, 0, SRCCOPY);
                        ReleaseDC(child, cdc);
                    }
                    child = GetWindow(child, GW_HWNDNEXT);
                }
            });
            unsafe { DeleteObject(rgn) };
            let Some(pic) = pic else { return };
            (Arc::new(pic), 0, None)
        }
    };
    if !wanted() { if let Some(s) = before { s.store(true, Ordering::SeqCst); } return; }
    let off = Arc::new(AtomicI32::new(from));
    let stop = Arc::new(AtomicBool::new(false));
    LEAVING.lock().unwrap().push(Leaving { panel, off: off.clone(), stop: stop.clone() });
    // the first frame is up before the panel goes, or it would blink
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let stop_before = before.clone();
    let stop_failed = stop.clone();
    let started = std::thread::Builder::new().name("slide-close".into()).spawn(move || {
        let ghost = Ghost::new(pic, &p);
        ghost.show(&p, from);
        if let Some(s) = before {
            s.store(true, Ordering::SeqCst);
        }
        let _ = tx.send(());
        ghost.run(&p, from, far, CLOSE_MS * (far - from) as f32 / far as f32, &off, &stop);
        let mut g = LEAVING.lock().unwrap();
        if let Some(i) = g.iter().position(|c| c.panel == panel && Arc::ptr_eq(&c.stop, &stop)) { g.remove(i); }
    });
    match started {
        Ok(_) => _ = rx.recv_timeout(Duration::from_millis(100)),
        Err(_) => {
            stop_failed.store(true, Ordering::SeqCst);
            LEAVING.lock().unwrap().retain(|c| !(c.panel == panel && Arc::ptr_eq(&c.stop, &stop_failed)));
            if let Some(s) = stop_before {
                s.store(true, Ordering::SeqCst);
            }
        }
    }
}

/// Wait for the screen's next frame.
pub fn wait_frame() {
    if unsafe { DwmFlush() } != 0 {
        std::thread::sleep(Duration::from_millis(8));
    }
}

/// How far from its place the picture is at `t` (0 to 1) of its way from `from` to `to`.
/// In: fast, then settling; out: gathering speed.
fn ease(from: i32, to: i32, t: f32) -> f32 {
    from as f32 + (to - from) as f32 * if to < from { 1.0 - (1.0 - t).powi(3) } else { t * t }
}

/// The moving picture: a window that belongs to the thread that makes it.
enum Ghost {
    Gpu(gpu::Slide),
    /// Without a graphics device: the picture is copied to its window for every frame.
    Cpu { hwnd: HWND, dc: HDC, old: HGDIOBJ, pic: Arc<Pic> },
}
impl Ghost {
    fn new(pic: Arc<Pic>, p: &Path) -> Ghost {
        #[cfg(test)]
        let elsewhere = tests::on_test_desktop();
        #[cfg(not(test))]
        let elsewhere = false;
        if let Some(s) = (!elsewhere).then(|| gpu::Slide::new(&pic, p)).flatten() {
            return Ghost::Gpu(s);
        }
        unsafe {
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let hwnd = CreateWindowExW(ex, wz("Static").as_ptr(), wz("").as_ptr(), WS_POPUP, 0, 0, 1, 1, 0, 0, hinst(), std::ptr::null_mut());
            let dc = CreateCompatibleDC(0);
            let old = SelectObject(dc, pic.bmp);
            Ghost::Cpu { hwnd, dc, old, pic }
        }
    }
    fn show(&self, p: &Path, off: i32) {
        let (hwnd, dc, pic) = match self {
            Ghost::Gpu(s) => return s.show(off),
            Ghost::Cpu { hwnd, dc, pic, .. } => (*hwnd, *dc, pic),
        };
        let (v, src) = visible(p.edge, p.line, &p.place, off);
        let size = SIZE { cx: gfx::width(&v).min(pic.w - src.x), cy: gfx::height(&v).min(pic.h - src.y) };
        unsafe {
            if size.cx <= 0 || size.cy <= 0 {
                ShowWindow(hwnd, SW_HIDE);
                return;
            }
            let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
            UpdateLayeredWindow(hwnd, 0, &POINT { x: v.left, y: v.top }, &size, dc, &src, 0, &blend, 2 /*ULW_ALPHA*/);
            ShowWindow(hwnd, SW_SHOWNA);
        }
    }
    fn run(&self, p: &Path, from: i32, to: i32, ms: f32, off: &AtomicI32, stop: &AtomicBool) {
        // the compositor moves it by itself; if it can't, every frame is ours
        let alone = matches!(self, Ghost::Gpu(s) if s.go(from, to, ms));
        let t0 = Instant::now();
        while !stop.load(Ordering::SeqCst) {
            if !wanted() {
                self.show(p, to);
                off.store(to, Ordering::SeqCst);
                return;
            }
            let t = (t0.elapsed().as_secs_f32() * 1000.0 / ms).min(1.0);
            let at = ease(from, to, t).round() as i32;
            off.store(at, Ordering::SeqCst);
            if !alone {
                self.show(p, at);
            }
            unsafe {
                let mut m: MSG = zeroed();
                while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                    DispatchMessageW(&m);
                }
            }
            if alone || t < 1.0 {
                wait_frame();
            }
            if t >= 1.0 {
                return;
            }
        }
    }
}
impl Drop for Ghost {
    fn drop(&mut self) {
        if let Ghost::Cpu { hwnd, dc, old, .. } = self {
            unsafe {
                DestroyWindow(*hwnd);
                SelectObject(*dc, *old);
                DeleteDC(*dc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[link(name = "user32", kind = "raw-dylib")]
    extern "system" {
        fn SetThreadDesktop(d: isize) -> BOOL;
    }
    /// The desktop `opens_and_closes` runs on (a new thread starts on the visible one).
    static TEST_DESKTOP: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    pub fn on_test_desktop() -> bool {
        let d = TEST_DESKTOP.load(Ordering::SeqCst);
        d != 0 && unsafe { SetThreadDesktop(d) } != 0
    }

    #[test]
    fn slides_from_every_edge() {
        let usable = gfx::rc(60, 50, 1000, 800);
        let r = gfx::rc(400, 300, 700, 600);
        for edge in [config::EDGE_BOTTOM, config::EDGE_TOP, config::EDGE_LEFT, config::EDGE_RIGHT] {
            let line = bar_line(edge, &usable);
            let far = travel(edge, line, &r);
            // in place: all of it
            let (v, src) = visible(edge, line, &r, 0);
            assert_eq!((v.left, v.top, v.right, v.bottom, src.x, src.y), (400, 300, 700, 600, 0, 0));
            // at the start: nothing
            let (v, _) = visible(edge, line, &r, far);
            assert!(gfx::width(&v) <= 0 || gfx::height(&v) <= 0, "edge {edge}");
            // on the way: never over the taskbar, and inside the picture
            for off in 1..far {
                let (v, src) = visible(edge, line, &r, off);
                assert!(v.left >= if edge == config::EDGE_LEFT { 60 } else { 0 });
                assert!(v.top >= if edge == config::EDGE_TOP { 50 } else { 0 });
                assert!(edge != config::EDGE_RIGHT || v.right <= 1000);
                assert!(edge != config::EDGE_BOTTOM || v.bottom <= 800);
                assert!(gfx::width(&v) > 0 && gfx::height(&v) > 0);
                assert!(src.x + gfx::width(&v) <= 300 && src.y + gfx::height(&v) <= 300);
            }
        }
    }

    #[test]
    fn picture_has_clear_corners() {
        unsafe {
            let rgn = CreateRoundRectRgn(0, 0, 41, 31, 16, 16);
            let pic = picture(40, 30, rgn, |dc| gfx::fill(dc, &gfx::rc(0, 0, 40, 30), gfx::rgb(10, 20, 30))).unwrap();
            DeleteObject(rgn);
            let dc = CreateCompatibleDC(0);
            let (copy, px) = dib(dc, 40, 30).unwrap();
            let src = CreateCompatibleDC(0);
            let (a, b) = (SelectObject(dc, copy), SelectObject(src, pic.bmp));
            BitBlt(dc, 0, 0, 40, 30, src, 0, 0, SRCCOPY);
            GdiFlush();
            assert_eq!(px[0], 0);
            assert_eq!(px[15 * 40 + 20], 0xFF0A_141E);
            SelectObject(dc, a);
            SelectObject(src, b);
            DeleteObject(copy);
            DeleteDC(dc);
            DeleteDC(src);
        }
    }

    /// The whole way of a panel, on a desktop of its own that nobody sees.
    #[test]
    fn opens_and_closes() {
        #[link(name = "user32", kind = "raw-dylib")]
        extern "system" {
            fn CreateDesktopW(name: *const u16, dev: *const u16, mode: *const c_void, flags: u32, access: u32, sa: *const c_void) -> isize;
            fn CloseDesktop(d: isize) -> BOOL;
            fn FindWindowExW(parent: HWND, after: HWND, class: *const u16, name: *const u16) -> HWND;
        }
        struct Panel;
        impl Wnd for Panel {
            fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _: LPARAM) -> Option<LRESULT> {
                match msg {
                    WM_PICTURE => gfx::fill(wp as HDC, &client_rect(hwnd), gfx::rgb(200, 100, 50)),
                    WM_ARRIVED => arrived(hwnd),
                    _ => return None,
                }
                Some(0)
            }
        }
        fn watch(ms: u64) -> Vec<RECT> {
            let mut seen: Vec<RECT> = vec![];
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_millis(ms) {
                unsafe {
                    let mut m: MSG = zeroed();
                    while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                        DispatchMessageW(&m);
                    }
                    let g = FindWindowExW(0, 0, wz("Static").as_ptr(), std::ptr::null());
                    if g != 0 && IsWindowVisible(g) != 0 {
                        let r = window_rect(g);
                        if gfx::height(&r) > 1 && seen.last().map_or(true, |l| l.top != r.top) {
                            seen.push(r);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(3));
            }
            seen
        }
        if !wanted() {
            return;
        }
        std::thread::spawn(|| unsafe {
            let d = CreateDesktopW(wz("RustySlideTest").as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null());
            assert!(d != 0 && SetThreadDesktop(d) != 0);
            TEST_DESKTOP.store(d, Ordering::SeqCst);
            register_class::<Panel>("BS_SlideTest", 0, IDC_ARROW);
            let wa = monitor_info_at(POINT { x: 0, y: 0 }).rcWork;
            let r = gfx::rcw(wa.left + 100, wa.bottom - 412, 300, 400);
            let h = create_window(Panel, "BS_SlideTest", "", WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, r.left, r.top, 300, 400, 0);
            SetWindowRgn(h, CreateRoundRectRgn(0, 0, 301, 401, 16, 16), 0);
            let bounds = || {
                let g = CreateRectRgn(0, 0, 0, 0);
                let kind = GetWindowRgn(h, g);
                DeleteObject(g);
                kind // 1 = empty, 3 = a shape
            };
            open(h);
            ShowWindow(h, SW_SHOWNA);
            assert_eq!(bounds(), 1);
            let up = watch(450);
            println!("up: {:?}", up.iter().map(|r| r.top).collect::<Vec<_>>());
            assert!(up.len() >= 5 && up.windows(2).all(|w| w[1].top < w[0].top));
            assert_eq!(up.last().unwrap().top, r.top);
            assert!(up.iter().all(|r| r.bottom <= wa.bottom));
            assert_eq!(bounds(), 3);
            close(h);
            let down = watch(300);
            println!("down: {:?}", down.iter().map(|r| r.top).collect::<Vec<_>>());
            assert!(down.len() >= 3 && down.windows(2).all(|w| w[1].top > w[0].top));
            assert_eq!(FindWindowExW(0, 0, wz("Static").as_ptr(), std::ptr::null()), 0);
            // closed half way in: turns back from where it was
            open(h);
            // (once it is on its way: the first frame can take a while)
            let t0 = Instant::now();
            while watch(15).is_empty() && t0.elapsed().as_secs() < 2 {}
            watch(30);
            close(h);
            let back = watch(300);
            println!("turned back: {:?}", back.iter().map(|r| r.top).collect::<Vec<_>>());
            assert!(back.first().is_some_and(|f| f.top > r.top));
            assert!(COMING.lock().unwrap().is_empty());
            DestroyWindow(h);
            CloseDesktop(d);
        })
        .join()
        .unwrap();
    }
}
