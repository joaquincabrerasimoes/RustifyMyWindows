//! A place for live wallpapers (Wallpaper Engine, Lively Wallpaper...): programs that draw the wallpaper themselves,
//! in a window behind the desktop's icons. None of it is documented; it is what these programs do with Explorer:
//!
//! 1. they look for the window "Progman" and send it the message 0x052C;
//! 2. they look for the window with a child "SHELLDLL_DefView" (the icons), and take the next "WorkerW" after it,
//!    which is right behind: theirs becomes a child of that one.
//!
//! Explorer moves "SHELLDLL_DefView" out of "Progman" into a "WorkerW" of its own for this, and Wallpaper Engine looks
//! in no other class. So there are three windows, with nothing between them: ours ("Progman", which draws the icons),
//! the holder of "SHELLDLL_DefView" (without a size), and the one behind.
//!
//! Since Windows 11 24H2 Explorer has it another way (a "WorkerW" inside of "Progman"), which programs recognize by
//! the style WS_EX_NOREDIRECTIONBITMAP of "Progman". Ours doesn't have it, so they go the way above on any Windows.
//!
//! Nothing of this happens until somebody asks. Then the desktop window (desktop.rs) has only the icons, over
//! nothing, and the picture of Windows is drawn by the "WorkerW" here. It stays so until the shell ends, as in
//! Explorer: these programs keep the window and use it again. All of it is on the desktop's thread.
use crate::gfx;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

/// To "Progman": make the window behind the icons.
pub const WM_SPAWN: u32 = 0x052C;
/// To the desktop window: draw the icons again (a window with transparency gets no WM_PAINT to rely on).
pub const WM_REPAINT: u32 = WM_APP + 5;
/// What a program sends to "SHELLDLL_DefView" to show or hide the icons.
const TOGGLE_ICONS: usize = 0x7402;
const GW_HWNDPREV: u32 = 3;
const KEEP: u32 = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;

/// The "WorkerW" (0: nobody asked for it).
static BEHIND: AtomicIsize = AtomicIsize::new(0);
/// The "WorkerW" that has "SHELLDLL_DefView" since then.
static HOLDER: AtomicIsize = AtomicIsize::new(0);
/// The desktop window, and its "SHELLDLL_DefView".
static DESK: AtomicIsize = AtomicIsize::new(0);
static VIEW: AtomicIsize = AtomicIsize::new(0);
static ASKED: AtomicBool = AtomicBool::new(false);
/// A program hid the window of the icons.
static HIDDEN: AtomicBool = AtomicBool::new(false);
thread_local! {
    /// The picture of Windows, composed by the desktop window.
    static WALL: Cell<HDC> = const { Cell::new(0) };
    /// We are putting the windows in order.
    static MOVING: Cell<bool> = const { Cell::new(false) };
}

#[repr(C)]
struct UpdateInfo {
    size: u32,
    screen: HDC,
    pos: *const POINT,
    extent: *const SIZE,
    src: HDC,
    src_pos: *const POINT,
    key: u32,
    blend: *const BLENDFUNCTION,
    flags: u32,
    dirty: *const RECT,
}
#[link(name = "user32")]
extern "system" {
    fn UpdateLayeredWindowIndirect(h: HWND, info: *const UpdateInfo) -> BOOL;
    fn SetParent(child: HWND, parent: HWND) -> HWND;
}

pub fn on() -> bool {
    BEHIND.load(Ordering::SeqCst) != 0
}
pub fn icons_hidden() -> bool {
    HIDDEN.load(Ordering::SeqCst)
}
/// Draw the desktop window again.
pub fn repaint(desk: HWND) {
    if !ASKED.swap(true, Ordering::SeqCst) && unsafe { PostMessageW(desk, WM_REPAINT, 0, 0) } == 0 {
        ASKED.store(false, Ordering::SeqCst);
    }
}
/// WM_REPAINT arrived.
pub fn repainting() {
    ASKED.store(false, Ordering::SeqCst);
}

/// The child programs look for. It has no size: the desktop window draws the icons and takes the mouse.
struct View;
impl Wnd for View {
    fn handle(&mut self, _hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_COMMAND if loword(wp) as usize == TOGGLE_ICONS => {
                crate::config::update(|c| c.desktop_icons = !c.desktop_icons);
                Some(0)
            }
            // (with another lp it is the parent that is shown or hidden)
            // (SetParent hides it for a moment)
            WM_SHOWWINDOW if lp == 0 && !MOVING.with(|m| m.get()) => {
                HIDDEN.store(wp == 0, Ordering::SeqCst);
                let desk = DESK.load(Ordering::SeqCst);
                if on() {
                    repaint(desk);
                } else {
                    invalidate(desk);
                }
                None
            }
            _ => None,
        }
    }
}
pub fn make_view(desk: HWND) {
    register_class::<View>("SHELLDLL_DefView", 0, IDC_ARROW);
    DESK.store(desk, Ordering::SeqCst);
    VIEW.store(create_window(View, "SHELLDLL_DefView", "", WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, 0, desk), Ordering::SeqCst);
    HIDDEN.store(false, Ordering::SeqCst);
}

/// The two of class "WorkerW" (a class has one type of state): the window behind the icons, with Windows' picture and
/// over it whatever a program puts in, and the one "SHELLDLL_DefView" is in, which has no size.
struct Worker;
impl Wnd for Worker {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let (r, wall) = (ps.rcPaint, WALL.with(|w| w.get()));
                    if wall != 0 {
                        BitBlt(dc, r.left, r.top, gfx::width(&r), gfx::height(&r), wall, r.left, r.top, SRCCOPY);
                    } else {
                        gfx::fill(dc, &r, 0);
                    }
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_WINDOWPOSCHANGING => {
                keep_order(lp);
                Some(0)
            }
            WM_MOUSEACTIVATE => Some(3 /*MA_NOACTIVATE*/),
            // only the desktop window closes it
            WM_CLOSE => Some(0),
            WM_DESTROY => {
                for w in [&HOLDER, &BEHIND] {
                    let _ = w.compare_exchange(hwnd, 0, Ordering::SeqCst, Ordering::SeqCst);
                }
                None
            }
            _ => None,
        }
    }
}

/// WM_WINDOWPOSCHANGING of any of them: only we change their order.
pub fn keep_order(lp: LPARAM) {
    if !MOVING.with(|m| m.get()) {
        unsafe { (*(lp as *mut WINDOWPOS)).flags |= SWP_NOZORDER };
    }
}
/// All at the bottom: the icons, the holder, and the one behind. The one with the picture goes first, so the icons are
/// never behind it.
pub fn settle(desk: HWND) {
    let behind = BEHIND.load(Ordering::SeqCst);
    if behind == 0 {
        return;
    }
    MOVING.with(|m| m.set(true));
    unsafe {
        SetWindowPos(behind, HWND_BOTTOM, 0, 0, 0, 0, KEEP);
        let mut under = behind;
        for h in [HOLDER.load(Ordering::SeqCst), desk] {
            if h == 0 {
                continue;
            }
            let before = GetWindow(under, GW_HWNDPREV);
            if before != h {
                SetWindowPos(h, before, 0, 0, 0, 0, KEEP);
            }
            under = h;
        }
    }
    MOVING.with(|m| m.set(false));
}

/// Somebody asked for the window behind the icons. True: it was made now, so the desktop window has to draw itself.
pub fn spawn(desk: HWND, wall: HDC) -> bool {
    if on() {
        return false;
    }
    WALL.with(|w| w.set(wall));
    register_class::<Worker>("WorkerW", 0, IDC_ARROW);
    let r = window_rect(desk);
    // (made hidden: a new window is in front of all others)
    let h = create_window(Worker, "WorkerW", "", WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, r.left, r.top, gfx::width(&r), gfx::height(&r), 0);
    if h == 0 {
        warn!("the window for live wallpapers couldn't be made");
        return false;
    }
    BEHIND.store(h, Ordering::SeqCst);
    let holder = create_window(Worker, "WorkerW", "", WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, 0, 0, 0, 0, 0);
    if holder != 0 {
        HOLDER.store(holder, Ordering::SeqCst);
        MOVING.with(|m| m.set(true));
        if unsafe { SetParent(VIEW.load(Ordering::SeqCst), holder) } == 0 {
            warn!("the window of the icons couldn't be moved for live wallpapers: {}", error_text(unsafe { GetLastError() }));
        }
        MOVING.with(|m| m.set(false));
    }
    settle(desk);
    unsafe {
        MOVING.with(|m| m.set(true));
        for w in [h, holder].into_iter().filter(|w| *w != 0) {
            SetWindowPos(w, 0, 0, 0, 0, 0, KEEP | SWP_NOZORDER | SWP_SHOWWINDOW);
        }
        MOVING.with(|m| m.set(false));
        UpdateWindow(h);
        SetWindowLongPtrW(desk, GWL_EXSTYLE, GetWindowLongPtrW(desk, GWL_EXSTYLE) | WS_EX_LAYERED as isize);
    }
    info!("a program asked for the window of live wallpapers: made");
    true
}
/// A program started before our desktop finds the hidden "Progman" of the app host (apphost.rs), and puts its
/// wallpaper there, where nobody sees it. True: there is one.
pub fn lost_in_host() -> bool {
    let Some(host) = crate::apphost::pid() else { return false };
    let ours = unsafe { GetCurrentProcessId() };
    let null = std::ptr::null();
    ["Progman", "WorkerW"].iter().any(|class| {
        let (class, mut top) = (wz(class), 0);
        // (bounded: the order of the windows can change meanwhile)
        for _ in 0..500 {
            top = unsafe { FindWindowExW(0, top, class.as_ptr(), null) };
            if top == 0 {
                break;
            }
            if window_pid(top) != host {
                continue;
            }
            let mut child = 0;
            for _ in 0..100 {
                child = unsafe { FindWindowExW(top, child, null, null) };
                if child == 0 {
                    break;
                }
                let pid = window_pid(child);
                if pid != 0 && pid != host && pid != ours {
                    return true;
                }
            }
        }
        false
    })
}
/// Windows' picture was composed again (0: it is about to go).
pub fn set_wall(wall: HDC) {
    WALL.with(|w| w.set(wall));
    let h = BEHIND.load(Ordering::SeqCst);
    if h != 0 && wall != 0 {
        invalidate(h);
    }
}
/// The displays changed.
pub fn resize(r: &RECT) {
    let h = BEHIND.load(Ordering::SeqCst);
    if h != 0 {
        unsafe { SetWindowPos(h, 0, r.left, r.top, gfx::width(r), gfx::height(r), SWP_NOZORDER | SWP_NOACTIVATE) };
    }
}
/// The desktop window goes: the programs' windows go with this one, as when Explorer ends.
pub fn end() {
    for w in [&HOLDER, &BEHIND] {
        let h = w.load(Ordering::SeqCst);
        if h != 0 {
            unsafe { DestroyWindow(h) };
        }
    }
}

fn union(a: Option<RECT>, b: Option<RECT>) -> Option<RECT> {
    match (a, b) {
        (Some(a), Some(b)) => Some(gfx::rc(a.left.min(b.left), a.top.min(b.top), a.right.max(b.right), a.bottom.max(b.bottom))),
        (a, b) => a.or(b),
    }
}
/// The rectangle around all of them.
pub fn around(v: impl Iterator<Item = RECT>) -> Option<RECT> {
    v.fold(None, |a, r| union(a, Some(r)))
}

/// Nothing to see, but not nothing: where a window has no color at all, a click goes to what is behind it.
const CLEAR: u32 = 0x0100_0000;
/// How much of a pixel is ours: what was drawn over black and over white differs by what shows through.
fn pixel(black: u32, white: u32) -> u32 {
    let ch = |c: u32, n: u32| c >> n & 0xFF;
    let through = [0, 8, 16].iter().map(|&n| ch(white, n).saturating_sub(ch(black, n))).min().unwrap_or(0);
    let a = (255 - through).max(1);
    a << 24 | [0, 8, 16].iter().fold(0, |p, &n| p | ch(black, n).min(a) << n)
}

/// The picture of the desktop window while its background is transparent. The icons are drawn by the same GDI calls
/// as always, which know nothing of transparency: once over black and once over white (`pixel`).
#[derive(Default)]
pub struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: usize,
    w: i32,
    h: i32,
    /// Where something was drawn last time.
    last: Option<RECT>,
}
impl Surface {
    fn release(&mut self) {
        if self.dc != 0 {
            unsafe {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
                DeleteDC(self.dc);
            }
        }
        // (not a new value: the old one would be dropped, which comes here)
        (self.dc, self.bmp, self.old, self.bits, self.last) = (0, 0, 0, 0, None);
    }
    fn prepare(&mut self, w: i32, h: i32) -> bool {
        self.release();
        unsafe {
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            (bi.bmiHeader.biWidth, bi.bmiHeader.biHeight) = (w, -h);
            (bi.bmiHeader.biPlanes, bi.bmiHeader.biBitCount) = (1, 32);
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(0, &bi, DIB_RGB_COLORS, &mut bits, 0, 0);
            if bmp == 0 || bits.is_null() {
                return false;
            }
            let dc = CreateCompatibleDC(0);
            *self = Surface { dc, bmp, old: SelectObject(dc, bmp), bits: bits as usize, w, h, last: None };
            std::slice::from_raw_parts_mut(bits as *mut u32, w as usize * h as usize).fill(CLEAR);
        }
        true
    }
    /// Draw what is in `now` (None: nothing), clear what was there before, and show it.
    pub fn show(&mut self, desk: HWND, w: i32, h: i32, now: Option<RECT>, mut draw: impl FnMut(HDC, &RECT)) {
        let (w, h) = (w.max(1), h.max(1));
        let fresh = self.dc == 0 || (w, h) != (self.w, self.h);
        if fresh && !self.prepare(w, h) {
            return;
        }
        let area = union(self.last, now).map(|r| gfx::rc(r.left.max(0), r.top.max(0), r.right.min(w), r.bottom.min(h))).filter(|r| r.left < r.right && r.top < r.bottom);
        self.last = now;
        if let Some(r) = &area {
            let n = (r.right - r.left) as usize;
            // SAFETY: the bitmap has w * h pixels and lives as long as `self`; `r` was cut to it, and GDI is done (GdiFlush)
            let row = |y: i32| unsafe { std::slice::from_raw_parts_mut((self.bits as *mut u32).add(y as usize * w as usize + r.left as usize), n) };
            let mut pass = |back: u32| {
                gfx::fill(self.dc, r, back);
                draw(self.dc, r);
                unsafe { GdiFlush() };
            };
            pass(0);
            let mut black = Vec::with_capacity(n * (r.bottom - r.top) as usize);
            (r.top..r.bottom).for_each(|y| black.extend_from_slice(row(y)));
            pass(0xFF_FFFF);
            for (y, b) in (r.top..r.bottom).zip(black.chunks_exact(n)) {
                row(y).iter_mut().zip(b).for_each(|(p, b)| *p = pixel(*b, *p));
            }
        }
        let dirty = if fresh { gfx::rc(0, 0, w, h) } else { area.unwrap_or_default() };
        if dirty.left >= dirty.right {
            return;
        }
        let (extent, from) = (SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA };
        let info = UpdateInfo { size: std::mem::size_of::<UpdateInfo>() as u32, screen: 0, pos: std::ptr::null(), extent: &extent, src: self.dc, src_pos: &from, key: 0, blend: &blend, flags: 2 /*ULW_ALPHA*/, dirty: &dirty };
        if unsafe { UpdateLayeredWindowIndirect(desk, &info) } == 0 {
            warn!("the icons over a live wallpaper couldn't be drawn: {}", error_text(unsafe { GetLastError() }));
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparency_from_two_drawings() {
        // nothing drawn, a solid color, and half of a white
        assert_eq!(pixel(0x000000, 0xFFFFFF), CLEAR);
        assert_eq!(pixel(0x336699, 0x336699), 0xFF33_6699);
        assert_eq!(pixel(0x808080, 0xFFFFFF), 0x8080_8080);
    }
}
