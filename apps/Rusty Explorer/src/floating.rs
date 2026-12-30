//! What stays on the screen where the user puts it: live notifications (live.rs) and pinned panels
//! (plugpanel.rs). This is the part they share: dragging, sticking to the edges, gliding there, the
//! place that is remembered, and staying out of the way of an app in full screen.
//!
//! The place comes from the pointer at every frame of the screen, not from the mouse messages, and is
//! the sum of where it belongs and of what is left of the way there: so it can start to stick to an
//! edge, or let go of it, at any moment without a jump. With the graphics card on (Control Panel >
//! Rustify My Windows > Graphics) a picture on the card moves (`slide::carry`), else the window itself.
use crate::gfx::{self, sc};
use crate::slide::{self, Carry};
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// To a window that moves: the next frame. Give it to `Float::frame`.
pub const WM_FRAME: u32 = WM_APP + 932;
/// Lift the picture of a window that starts to move, and take it away after it landed. Both make the window
/// paint, so they are done between its messages and not inside of one: `util::tramp` calls `between`.
const WM_LIFT: u32 = WM_APP + 933;
const WM_LANDED: u32 = WM_APP + 934;

/// From the edges of the screen, for what sticks to them.
pub const MARGIN: i32 = 12;
/// This close to an edge it sticks to it.
const REACH: i32 = 32;
/// And this close to where it would be beside another window that stays on the screen, or in line with it.
const REACH_OTHER: i32 = 16;
/// A window that can be made larger is taken by its corners: this much of them.
const CORNER: i32 = 14;
/// Its corner sticks to the lines of the other windows from this close.
const REACH_SIZE: i32 = 8;
/// The hand has to move this far before it is a drag and not a click.
const SLACK: i32 = 5;
const GLIDE_MS: f32 = 190.0;

/// One coordinate: where it belongs, and how far from there it still is.
#[derive(Clone, Copy, Default)]
struct Axis {
    to: f32,
    off: f32,
    since: Option<Instant>,
}
impl Axis {
    fn left(&self) -> f32 {
        let t = self.since.map_or(1.0, |s| (s.elapsed().as_secs_f32() * 1000.0 / GLIDE_MS).min(1.0));
        (1.0 - t).powi(3)
    }
    fn at(&self) -> f32 {
        self.to + self.off * self.left()
    }
    fn rests(&self) -> bool {
        self.off == 0.0 || self.left() == 0.0
    }
    fn stand(&mut self, at: f32) {
        *self = Axis { to: at, off: 0.0, since: None };
    }
    /// From where it is now to another place.
    fn glide(&mut self, to: f32, smooth: bool) {
        let now = self.at();
        *self = Axis { to, off: if smooth { now - to } else { 0.0 }, since: Some(Instant::now()) };
    }
}

/// The thread that says when there is a new frame.
struct Beat {
    stop: AtomicBool,
    /// The window has done the last one.
    done: AtomicBool,
}

/// The mouse button went down: where, and where the window was.
struct Press {
    at: POINT,
    from: POINT,
}

/// The moving part of a window, which hands it its messages.
#[derive(Default)]
pub struct Float {
    hwnd: HWND,
    press: Option<Press>,
    dragging: bool,
    moving: bool,
    x: Axis,
    y: Axis,
    /// Where it sticks now, across and down.
    stuck: (Option<i32>, Option<i32>),
    smooth: bool,
    beat: Option<Arc<Beat>>,
}

impl Float {
    pub fn bind(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
    }
    /// The button went down on a part that does nothing else. The window captures the mouse.
    pub fn press(&mut self) {
        let r = window_rect(self.hwnd);
        // (one that is on its way is caught where it is)
        let from = if self.moving { POINT { x: self.x.at().round() as i32, y: self.y.at().round() as i32 } } else { POINT { x: r.left, y: r.top } };
        self.press = Some(Press { at: cursor_pos(), from });
    }
    /// WM_MOUSEMOVE. True: it is being dragged. `started` is called when that begins.
    pub fn mouse(&mut self, started: impl FnOnce()) -> bool {
        let Some(p) = &self.press else { return false };
        if !self.dragging {
            let c = cursor_pos();
            let slack = sc(SLACK, dpi_of(self.hwnd));
            if (c.x - p.at.x).abs() < slack && (c.y - p.at.y).abs() < slack {
                return false;
            }
            self.dragging = true;
            self.stuck = (None, None);
            self.smooth = slide::wanted();
            if !self.moving {
                let from = p.from;
                self.x.stand(from.x as f32);
                self.y.stand(from.y as f32);
            }
            self.start();
            started();
        }
        true
    }
    /// The button was let go, or the mouse taken away. True: it was a drag; it ends when `frame` says so.
    pub fn release(&mut self) -> bool {
        self.press = None;
        if !std::mem::take(&mut self.dragging) {
            return false;
        }
        // whole on the screen
        let area = taskbar::usable_area(self.monitor());
        let r = window_rect(self.hwnd);
        let (x, y) = clamp((self.x.to.round() as i32, self.y.to.round() as i32), (gfx::width(&r), gfx::height(&r)), &area);
        for (axis, to) in [(&mut self.x, x), (&mut self.y, y)] {
            if axis.to.round() as i32 != to {
                axis.glide(to as f32, self.smooth);
            }
        }
        true
    }
    pub fn dragging(&self) -> bool {
        self.dragging
    }
    pub fn moving(&self) -> bool {
        self.moving
    }
    /// The place it has or goes to.
    pub fn target(&self) -> POINT {
        if self.moving {
            return POINT { x: self.x.to.round() as i32, y: self.y.to.round() as i32 };
        }
        let r = window_rect(self.hwnd);
        POINT { x: r.left, y: r.top }
    }
    /// Go to a place by itself.
    pub fn glide_to(&mut self, x: i32, y: i32) {
        if self.dragging {
            return;
        }
        if !self.moving {
            let r = window_rect(self.hwnd);
            if r.left == x && r.top == y {
                return;
            }
            self.x.stand(r.left as f32);
            self.y.stand(r.top as f32);
        }
        self.smooth = slide::wanted() && unsafe { IsWindowVisible(self.hwnd) } != 0;
        self.x.glide(x as f32, self.smooth);
        self.y.glide(y as f32, self.smooth);
        if self.smooth {
            self.start();
        } else {
            self.land();
        }
    }
    /// WM_FRAME. True: it has arrived.
    pub fn frame(&mut self) -> bool {
        if !self.moving {
            return false;
        }
        if self.dragging {
            self.follow();
        }
        let done = !self.dragging && self.x.rests() && self.y.rests();
        if done {
            self.land();
        } else {
            self.put();
        }
        if let Some(b) = &self.beat {
            b.done.store(true, Ordering::Release);
        }
        done
    }
    /// End the way at once: the window is where it was going.
    pub fn finish(&mut self) {
        self.press = None;
        self.dragging = false;
        if self.moving {
            self.land();
        }
    }

    fn monitor(&self) -> HMONITOR {
        unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTONEAREST) }
    }
    /// Where the hand and the edges want it now.
    fn follow(&mut self) {
        let Some(p) = &self.press else { return };
        let c = cursor_pos();
        let (x, y) = (p.from.x + c.x - p.at.x, p.from.y + c.y - p.at.y);
        let stuck = if key_down(VK_CONTROL as i32) {
            (None, None)
        } else {
            let m = self.monitor();
            let r = window_rect(self.hwnd);
            stick((x, y), (gfx::width(&r), gfx::height(&r)), &taskbar::usable_area(m), &others(self.hwnd), taskbar::monitor_dpi(m))
        };
        for (axis, free, now, was) in [(&mut self.x, x, stuck.0, self.stuck.0), (&mut self.y, y, stuck.1, self.stuck.1)] {
            let to = now.unwrap_or(free) as f32;
            if now != was {
                axis.glide(to, self.smooth);
            } else {
                axis.to = to;
            }
        }
        self.stuck = stuck;
    }
    fn put(&self) {
        let (x, y) = (self.x.at().round() as i32, self.y.at().round() as i32);
        let carried = HELD.with(|h| h.borrow().iter().find(|x| x.hwnd == self.hwnd).and_then(|x| x.carry.as_ref()).map(|c| c.at(x, y))).is_some();
        if !carried {
            unsafe { SetWindowPos(self.hwnd, 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }
    }
    fn start(&mut self) {
        if self.moving {
            return;
        }
        self.moving = true;
        if crate::gpu::enabled() {
            // (the picture of the way before may still be there)
            let old = take_held(self.hwnd);
            HELD.with(|h| h.borrow_mut().push(Held { hwnd: self.hwnd, carry: None, rgn: 0, landed: false }));
            drop(old);
            unsafe { PostMessageW(self.hwnd, WM_LIFT, 0, 0) };
        }
        let beat = Arc::new(Beat { stop: AtomicBool::new(false), done: AtomicBool::new(true) });
        self.beat = Some(beat.clone());
        let hwnd = self.hwnd;
        let started = std::thread::Builder::new().name("floating".into()).spawn(move || {
            while !beat.stop.load(Ordering::Acquire) {
                slide::wait_frame();
                if beat.done.swap(false, Ordering::AcqRel) && unsafe { PostMessageW(hwnd, WM_FRAME, 0, 0) } == 0 {
                    return;
                }
            }
        });
        if started.is_err() {
            // without frames it couldn't end
            self.finish();
        }
    }
    fn land(&mut self) {
        self.moving = false;
        if let Some(b) = self.beat.take() {
            b.stop.store(true, Ordering::Release);
        }
        let (x, y) = (self.x.to.round() as i32, self.y.to.round() as i32);
        unsafe { SetWindowPos(self.hwnd, 0, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        uncover(self.hwnd);
    }
}
impl Drop for Float {
    fn drop(&mut self) {
        if let Some(b) = &self.beat {
            b.stop.store(true, Ordering::Release);
        }
        if let Some(x) = take_held(self.hwnd).filter(|x| !x.landed) {
            unsafe { DeleteObject(x.rgn) };
        }
    }
}

/// A window whose picture moves in its place, the window being clipped away.
struct Held {
    hwnd: HWND,
    /// None: not lifted yet.
    carry: Option<Carry>,
    /// The shape of the window, to give back.
    rgn: HRGN,
    /// The window shows itself again and the picture is about to go.
    landed: bool,
}
thread_local! {
    static HELD: RefCell<Vec<Held>> = const { RefCell::new(vec![]) };
}
fn take_held(h: HWND) -> Option<Held> {
    HELD.with(|l| {
        let mut l = l.borrow_mut();
        l.iter().position(|x| x.hwnd == h).map(|i| l.remove(i))
    })
}
/// The window has its shape again; its picture stays until the window has painted itself.
fn uncover(h: HWND) {
    let Some(x) = take_held(h) else { return };
    if x.carry.is_none() || x.landed {
        return;
    }
    let rgn = x.rgn;
    HELD.with(|l| l.borrow_mut().push(Held { landed: true, rgn: 0, ..x }));
    unsafe {
        SetWindowRgn(h, rgn, 1);
        PostMessageW(h, WM_LANDED, 0, 0);
    }
}
/// The messages of a window that are done outside of its handler. True: it was one of them.
pub fn between(h: HWND, msg: u32) -> bool {
    match msg {
        WM_LIFT => {
            let waits = || HELD.with(|l| l.borrow().iter().any(|x| x.hwnd == h && x.carry.is_none()));
            // (it may have arrived already, or be hidden under an app in full screen)
            if waits() {
                if let Some((c, rgn)) = slide::carry(h) {
                    HELD.with(|l| {
                        if let Some(x) = l.borrow_mut().iter_mut().find(|x| x.hwnd == h) {
                            (x.carry, x.rgn) = (Some(c), rgn);
                        }
                    });
                }
            }
            true
        }
        WM_LANDED => {
            let landed = HELD.with(|l| l.borrow().iter().any(|x| x.hwnd == h && x.landed));
            if landed {
                slide::repaint(h);
                drop(take_held(h));
            }
            true
        }
        _ => false,
    }
}

/// Where the other windows that stay on the screen are.
fn others(h: HWND) -> Vec<RECT> {
    ALL.with(|a| a.borrow().iter().filter(|x| x.0 != h && unsafe { IsWindowVisible(x.0) } != 0).map(|x| window_rect(x.0)).collect())
}
/// Where a window of this size at `at` sticks to: the edges of `area`, or beside one of `others` with the same
/// gap and in line with it. Its new place across and down.
fn stick(at: (i32, i32), size: (i32, i32), area: &RECT, others: &[RECT], dpi: u32) -> (Option<i32>, Option<i32>) {
    let (m, reach, close) = (sc(MARGIN, dpi), sc(REACH, dpi), sc(REACH_OTHER, dpi));
    // `cross`: the same of the other direction. The others: from, to, and from and to across.
    let one = |v: i32, len: i32, (from, to): (i32, i32), (cross, cross_len): (i32, i32), others: &mut dyn Iterator<Item = (i32, i32, i32, i32)>| {
        let (a, b) = (from + m, to - m - len);
        // (past the edge too: it stays whole on this screen)
        let edge = if v <= a + reach && (v - a).abs() <= (v - b).abs() {
            Some(((v - a).max(0), a))
        } else if v >= b - reach {
            Some(((b - v).max(0), b))
        } else {
            None
        };
        let near = others.flat_map(|(o_from, o_to, c_from, c_to)| {
            let apart = (cross - c_to).max(c_from - cross - cross_len);
            // beside it, or over or under it with their sides in line
            let beside = [o_from - m - len, o_to + m].into_iter().filter(move |_| apart < 0);
            beside.chain([o_from, o_to - len].into_iter().filter(move |_| apart <= m + close))
        });
        let near = near.filter(|p| (v - p).abs() <= close && (from..=to - len).contains(p)).map(|p| ((v - p).abs(), p));
        edge.into_iter().chain(near).min_by_key(|p| p.0).map(|p| p.1)
    };
    (
        one(at.0, size.0, (area.left, area.right), (at.1, size.1), &mut others.iter().map(|r| (r.left, r.right, r.top, r.bottom))),
        one(at.1, size.1, (area.top, area.bottom), (at.0, size.0), &mut others.iter().map(|r| (r.top, r.bottom, r.left, r.right))),
    )
}
/// The closest place where all of it is inside of `area`.
fn clamp(at: (i32, i32), size: (i32, i32), area: &RECT) -> (i32, i32) {
    (at.0.min(area.right - size.0).max(area.left), at.1.min(area.bottom - size.1).max(area.top))
}

// ------------------------------------------------------------------ larger and smaller

/// A corner of a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    right: bool,
    bottom: bool,
}
impl Corner {
    /// The one at `x`, `y` in a window of this size.
    pub fn at(size: (i32, i32), x: i32, y: i32, dpi: u32) -> Option<Corner> {
        let c = sc(CORNER, dpi);
        let side = |v: i32, len: i32| {
            if v < 0 || v >= len {
                None
            } else if v < c {
                Some(false)
            } else {
                (v >= len - c).then_some(true)
            }
        };
        Some(Corner { right: side(x, size.0)?, bottom: side(y, size.1)? })
    }
    /// The arrows that say so.
    pub fn show_cursor(self) {
        const NWSE: usize = 32642;
        const NESW: usize = 32643;
        unsafe { SetCursor(LoadCursorW(0, if self.right == self.bottom { NWSE } else { NESW })) };
    }
}
/// A corner of a window is being dragged; the one across from it stays.
pub struct Sizing {
    hwnd: HWND,
    corner: Corner,
    from: RECT,
    hand: POINT,
}
impl Sizing {
    /// The button went down on that corner. The window captures the mouse.
    pub fn new(hwnd: HWND, corner: Corner) -> Sizing {
        Sizing { hwnd, corner, from: window_rect(hwnd), hand: cursor_pos() }
    }
    /// The size it had.
    pub fn was(&self) -> (i32, i32) {
        (gfx::width(&self.from), gfx::height(&self.from))
    }
    /// The size the hand wants. `whole`: it keeps its shape.
    pub fn size(&self, whole: bool) -> (f32, f32) {
        let (c, was) = (cursor_pos(), self.was());
        let toward = |on: bool, v: i32| if on { v } else { -v } as f32;
        let (w0, h0) = (was.0.max(1) as f32, was.1.max(1) as f32);
        let (mut w, mut h) = (w0 + toward(self.corner.right, c.x - self.hand.x), h0 + toward(self.corner.bottom, c.y - self.hand.y));
        if whole {
            let k = (w * w0 + h * h0) / (w0 * w0 + h0 * h0);
            (w, h) = (w0 * k, h0 * k);
        }
        if key_down(VK_CONTROL as i32) {
            return (w, h);
        }
        let m = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        let (a, dpi, others) = (taskbar::usable_area(m), taskbar::monitor_dpi(m), others(self.hwnd));
        let (gap, reach, r) = (sc(MARGIN, dpi), sc(REACH_SIZE, dpi) as f32, &self.from);
        // how much larger it would be with that side on the closest line
        let one = |len: f32, far: bool, (from, to): (i32, i32), (a, b): (i32, i32), lines: Vec<(i32, i32)>| {
            let edge = [if far { b - gap } else { a + gap }];
            let sides = lines.into_iter().flat_map(|(p, q)| if far { [q, p - gap] } else { [p, q + gap] });
            let lens = edge.into_iter().chain(sides).map(|line| if far { line - from } else { to - line } as f32 - len);
            lens.filter(|d| d.abs() <= reach).min_by(|x, y| x.abs().total_cmp(&y.abs()))
        };
        let dx = one(w, self.corner.right, (r.left, r.right), (a.left, a.right), others.iter().map(|o| (o.left, o.right)).collect());
        let dy = one(h, self.corner.bottom, (r.top, r.bottom), (a.top, a.bottom), others.iter().map(|o| (o.top, o.bottom)).collect());
        if whole {
            // (one of them is enough: the other side follows)
            let k = match (dx, dy) {
                (Some(x), Some(y)) if y.abs() < x.abs() => (h + y) / h0,
                (Some(x), _) => (w + x) / w0,
                (None, Some(y)) => (h + y) / h0,
                (None, None) => return (w, h),
            };
            return (w0 * k, h0 * k);
        }
        (w + dx.unwrap_or(0.0), h + dy.unwrap_or(0.0))
    }
    /// Give the window a size, with round corners.
    pub fn put(&self, w: i32, h: i32, round: i32) {
        let r = &self.from;
        let (x, y) = (if self.corner.right { r.left } else { r.right - w }, if self.corner.bottom { r.top } else { r.bottom - h });
        unsafe {
            slide::set_shape(self.hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, round, round));
            SetWindowPos(self.hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        invalidate(self.hwnd);
    }
}

// ------------------------------------------------------------------ the place that is remembered

/// A place on a screen, from its closest edges: what is at an edge stays there when its size, the
/// taskbar or the resolution change. In 96 DPI pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot {
    monitor: String,
    right: bool,
    x: i32,
    bottom: bool,
    y: i32,
}

#[repr(C)]
struct MonitorInfoEx {
    info: MONITORINFO,
    name: [u16; 32],
}
/// "\\.\DISPLAY1"
pub fn monitor_name(m: HMONITOR) -> String {
    unsafe {
        let mut i: MonitorInfoEx = zeroed();
        i.info.cbSize = std::mem::size_of::<MonitorInfoEx>() as u32;
        GetMonitorInfoW(m, &mut i as *mut _ as *mut MONITORINFO);
        from_wz(&i.name)
    }
}

impl Spot {
    /// Where the window at `r` is.
    pub fn of(r: &RECT) -> Spot {
        let m = unsafe { MonitorFromPoint(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }, MONITOR_DEFAULTTONEAREST) };
        let (a, dpi) = (taskbar::usable_area(m), taskbar::monitor_dpi(m) as i32);
        let dip = |v: i32| (v * 96 + dpi / 2) / dpi;
        let side = |from: i32, to: i32| if to < from { (true, dip(to)) } else { (false, dip(from)) };
        let ((right, x), (bottom, y)) = (side(r.left - a.left, a.right - r.right), side(r.top - a.top, a.bottom - r.bottom));
        Spot { monitor: monitor_name(m), right, x, bottom, y }
    }
    pub fn text(&self) -> String {
        format!("{} {}{} {}{}", self.monitor, if self.right { 'r' } else { 'l' }, self.x, if self.bottom { 'b' } else { 't' }, self.y)
    }
    pub fn parse(s: &str) -> Option<Spot> {
        let mut p = s.split_whitespace();
        let monitor = p.next()?.to_string();
        let mut side = |far: &str, near: &str| {
            let t = p.next()?;
            let (is_far, n) = match t.strip_prefix(far) {
                Some(n) => (true, n),
                None => (false, t.strip_prefix(near)?),
            };
            Some((is_far, n.parse::<i32>().ok()?.clamp(-20_000, 20_000)))
        };
        let ((right, x), (bottom, y)) = (side("r", "l")?, side("b", "t")?);
        Some(Spot { monitor, right, x, bottom, y })
    }
    /// The screen it is on; the main one while that one isn't there.
    pub fn monitor(&self) -> HMONITOR {
        taskbar::monitors().into_iter().find(|m| monitor_name(*m) == self.monitor).unwrap_or_else(taskbar::primary_monitor)
    }
    /// The place for a window of this size.
    pub fn rect(&self, w: i32, h: i32) -> RECT {
        let m = self.monitor();
        let (a, dpi) = (taskbar::usable_area(m), taskbar::monitor_dpi(m));
        let x = if self.right { a.right - w - sc(self.x, dpi) } else { a.left + sc(self.x, dpi) };
        let y = if self.bottom { a.bottom - h - sc(self.y, dpi) } else { a.top + sc(self.y, dpi) };
        let (x, y) = clamp((x, y), (w, h), &a);
        gfx::rcw(x, y, w, h)
    }
}

// ------------------------------------------------------------------ full screen

thread_local! {
    /// The windows that stay on the screen, and whether each would show itself.
    static ALL: RefCell<Vec<(HWND, bool)>> = const { RefCell::new(vec![]) };
    /// The screens with an app in full screen.
    static FULL: RefCell<Vec<HMONITOR>> = const { RefCell::new(vec![]) };
}

fn covered(h: HWND) -> bool {
    let m = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    FULL.with(|f| f.borrow().contains(&m))
}
/// Show or hide a window that stays on the screen; under an app in full screen it waits.
pub fn show(h: HWND, on: bool) {
    ALL.with(|a| {
        let mut a = a.borrow_mut();
        match a.iter_mut().find(|x| x.0 == h) {
            Some(x) => x.1 = on,
            None => a.push((h, on)),
        }
    });
    let on = on && !covered(h);
    if !on {
        // its picture too, if it is being moved
        uncover(h);
        drop(take_held(h));
    }
    unsafe { ShowWindow(h, if on { SW_SHOWNA } else { SW_HIDE }) };
}
/// It is closing.
pub fn forget(h: HWND) {
    ALL.with(|a| a.borrow_mut().retain(|x| x.0 != h));
}
/// From the taskbar of a screen: is there an app in full screen?
pub fn fullscreen(m: HMONITOR, on: bool) {
    let changed = FULL.with(|f| {
        let mut f = f.borrow_mut();
        let was = f.contains(&m);
        if on && !was {
            f.push(m);
        } else if !on && was {
            f.retain(|x| *x != m);
        }
        was != on
    });
    if changed {
        let list = ALL.with(|a| a.borrow().clone());
        for (h, on) in list {
            show(h, on);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges() {
        let a = gfx::rc(0, 0, 1000, 800);
        // near the right edge, free down
        assert_eq!(stick((700, 300), (270, 100), &a, &[], 96), (Some(718), None));
        // past the corner
        assert_eq!(stick((-50, 900), (270, 100), &a, &[], 96), (Some(12), Some(688)));
        assert_eq!(stick((300, 300), (270, 100), &a, &[], 96), (None, None));
        assert_eq!(clamp((-50, 900), (270, 100), &a), (0, 700));
        // beside another one, and in line with its top
        let other = [gfx::rc(600, 200, 800, 400)];
        assert_eq!(stick((325, 195), (270, 100), &a, &other, 96), (Some(318), Some(200)));
        // far from it only the edges count
        assert_eq!(stick((325, 600), (270, 100), &a, &other, 96), (None, None));
    }
    #[test]
    fn corners() {
        assert_eq!(Corner::at((100, 80), 95, 75, 96), Some(Corner { right: true, bottom: true }));
        assert_eq!(Corner::at((100, 80), 95, 40, 96), None);
    }
    #[test]
    fn spots() {
        let s = Spot { monitor: r"\\.\DISPLAY1".into(), right: true, x: 12, bottom: false, y: 200 };
        assert_eq!(Spot::parse(&s.text()), Some(s));
        assert_eq!(Spot::parse("x"), None);
    }
}
