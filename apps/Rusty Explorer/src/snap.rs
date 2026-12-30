//! Window snapping for when Rusty Explorer is the shell. Without explorer.exe,
//! Windows keeps only the plain "drag to the top maximizes" behaviour of
//! win32k: the half / quarter snaps, vertical maximize, the Snap Layouts bar
//! and Snap Assist all live in explorer's window arrangement code. This module
//! replaces them:
//!  - drag a window to a monitor edge / corner / the top for halves, quarters
//!    or maximize (with a frosted preview), also at edges shared with another
//!    monitor (the cursor may cross them: the snap is "held" for a few pixels);
//!  - a handle at the top centre while dragging; reaching it slides the Snap
//!    Layouts bar down: recent snap groups first, then the layouts. Over the
//!    bar the dragged window becomes a small thumbnail at the cursor;
//!  - Win+Z shows the layouts as a picker for the foreground window;
//!  - Snap Assist offers the other open windows for the zones still empty;
//!  - double-clicking the top or bottom resize border stretches a window to
//!    the full height of the work area (again to restore);
//!  - dragging away a window this module snapped gives it its old size back.
//!
//! Drags are detected with a WinEvent hook (EVENT_SYSTEM_MOVESIZESTART/END) on
//! the shell thread and the cursor is polled with a timer while one lasts.
//! Double-clicks are observed with a low-level mouse hook (nothing is ever
//! injected or swallowed). The geometry (layouts, edges, shared-edge holding,
//! bar layout, invisible border compensation, tile grid) is in pure functions
//! at the top of the file and unit tested.
use crate::config;
use crate::gfx::{self, sc, Fonts};
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use core::ffi::c_void;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

// ------------------------------------------------------------------ FFI (not in sys.rs)

type WinEventProc = unsafe extern "system" fn(hook: HANDLE, event: u32, hwnd: HWND, id_object: i32, id_child: i32, thread: u32, time: u32);

#[repr(C)]
struct AccentPolicy {
    state: i32,
    flags: i32,
    color: u32,
    anim: i32,
}
#[repr(C)]
struct WinCompAttrData {
    attr: u32,
    data: *mut c_void,
    size: usize,
}
#[repr(C)]
struct MSLLHOOKSTRUCT {
    pt: POINT,
    mouse_data: u32,
    flags: u32,
    time: u32,
    extra: usize,
}

#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(min: u32, max: u32, module: HINSTANCE, f: WinEventProc, pid: u32, tid: u32, flags: u32) -> HANDLE;
    fn GetWindowRgn(h: HWND, rgn: HRGN) -> i32;
    fn RemovePropW(h: HWND, name: *const u16) -> HANDLE;
    fn PrintWindow(h: HWND, dc: HDC, flags: u32) -> BOOL;
}
const PW_RENDERFULLCONTENT: u32 = 2;
/// user32!SetWindowCompositionAttribute is not in the import library.
type SetWcaFn = unsafe extern "system" fn(h: HWND, data: *mut WinCompAttrData) -> BOOL;
#[link(name = "gdi32")]
extern "system" {
    fn CreateRectRgn(l: i32, t: i32, r: i32, b: i32) -> HRGN;
}

// DWM thumbnails: the (packed) declarations live in preview.rs.
use crate::preview::{
    DwmQueryThumbnailSourceSize, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};

const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const OBJID_WINDOW: i32 = 0;
const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const HTTRANSPARENT: LRESULT = -1;
const HTCAPTION: usize = 2;
const HTLEFT: usize = 10;
const HTTOP: usize = 12;
const HTBOTTOM: usize = 15;
const HTBOTTOMRIGHT: usize = 17;
const WH_MOUSE_LL: i32 = 14;
const SM_CXDOUBLECLK: i32 = 36;
const SM_CYDOUBLECLK: i32 = 37;
const VK_LBUTTON: i32 = 1;
const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: i32 = 4;
const TOKEN_ELEVATION: u32 = 20;
/// Window property set on a window while it is hidden for the drag thumbnail,
/// so a restarted Rusty Explorer can give it back if we died in the middle.
const PROP_HIDDEN: &str = "BS_SnapHidden";

/// Messages understood by the controller window ("BS_SnapCtl", message-only).
/// Besides internal use they let tests drive the snapping code paths without
/// a real mouse drag or click (no input is injected).
pub const WM_SNAP_SIM_START: u32 = WM_APP + 10; // lp = window being "dragged"
pub const WM_SNAP_SIM_MOVE: u32 = WM_APP + 11; // wp = makelong(x, y) screen cursor; returns the target code
pub const WM_SNAP_SIM_END: u32 = WM_APP + 12; // release
pub const WM_SNAP_ZONE: u32 = WM_APP + 13; // wp = layout * 16 + zone, lp = window
pub const WM_SNAP_PICKER: u32 = WM_APP + 14; // lp = window (Win+Z picker for it)
const WM_ASSIST_PICK: u32 = WM_APP + 15; // lp = Box<AssistPick>
const WM_BAR_HOT: u32 = WM_APP + 16; // to the bar: wp = encoded hot zone
pub const WM_SNAP_SIM_DBL: u32 = WM_APP + 17; // wp = makelong(x, y): double-click there; returns 1 if it acted
pub const WM_SNAP_SIM_STATE: u32 = WM_APP + 18; // returns the overlay state flags (see `state_flags`)
const WM_SNAP_DBL: u32 = WM_APP + 19; // from the mouse hook: lp = makelong(x, y)
const WM_SNAP_EV_START: u32 = WM_APP + 20; // from the WinEvent hook: lp = window
const WM_SNAP_EV_END: u32 = WM_APP + 21;
const WM_SNAP_PRESS: u32 = WM_APP + 23; // from the mouse hook: lp = makelong(x, y)
const WM_FOLLOW_SRC: u32 = WM_APP + 22; // to the follower: lp = source window

const T_POLL: usize = 1;
const T_DBL: usize = 2;
const T_VERIFY: usize = 3;
const T_PRESS: usize = 4;
const T_ANIM: usize = 1;
/// Cursor polling period while a window is dragged.
const POLL_MS: u32 = 15;
/// Duration of the bar's slide-down.
const SLIDE_MS: u64 = 170;
/// Snap Assist is not offered with fewer candidate windows than this.
const MIN_ASSIST_CANDIDATES: usize = 2;

// ------------------------------------------------------------------ geometry (pure)

/// A zone as a fraction of the work area, in twelfths: (left, top, right, bottom).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frac(pub i32, pub i32, pub i32, pub i32);

/// The Snap Layouts, in the order Windows 11 shows them in the bar.
pub const LAYOUTS: [&[Frac]; 6] = [
    // 50 / 50
    &[Frac(0, 0, 6, 12), Frac(6, 0, 12, 12)],
    // 2/3 + 1/3
    &[Frac(0, 0, 8, 12), Frac(8, 0, 12, 12)],
    // main + two stacked
    &[Frac(0, 0, 6, 12), Frac(6, 0, 12, 6), Frac(6, 6, 12, 12)],
    // quarters
    &[Frac(0, 0, 6, 6), Frac(6, 0, 12, 6), Frac(0, 6, 6, 12), Frac(6, 6, 12, 12)],
    // thirds
    &[Frac(0, 0, 4, 12), Frac(4, 0, 8, 12), Frac(8, 0, 12, 12)],
    // 1/4 + 1/2 + 1/4
    &[Frac(0, 0, 3, 12), Frac(3, 0, 9, 12), Frac(9, 0, 12, 12)],
];
const L_HALVES: usize = 0;
const L_QUARTERS: usize = 3;

/// Rectangle of a zone inside `area`. Neighbouring zones share their edges exactly.
pub fn zone_rect(area: &RECT, f: Frac) -> RECT {
    let w = area.right - area.left;
    let h = area.bottom - area.top;
    RECT { left: area.left + w * f.0 / 12, top: area.top + h * f.1 / 12, right: area.left + w * f.2 / 12, bottom: area.top + h * f.3 / 12 }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    Left,
    Right,
    Top,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Which snap edge the cursor touches on a monitor. `edge` is how close counts
/// as touching, `corner` how far from a corner along the other axis still
/// means the corner (quarter) rather than the edge.
pub fn edge_at(p: POINT, mon: &RECT, edge: i32, corner: i32) -> Option<Edge> {
    if !gfx::hit(mon, p.x, p.y) {
        return None;
    }
    let (l, r) = (p.x < mon.left + edge, p.x >= mon.right - edge);
    let (t, b) = (p.y < mon.top + edge, p.y >= mon.bottom - edge);
    let (nl, nr) = (p.x < mon.left + corner, p.x >= mon.right - corner);
    let (nt, nb) = (p.y < mon.top + corner, p.y >= mon.bottom - corner);
    if l {
        Some(if nt {
            Edge::TopLeft
        } else if nb {
            Edge::BottomLeft
        } else {
            Edge::Left
        })
    } else if r {
        Some(if nt {
            Edge::TopRight
        } else if nb {
            Edge::BottomRight
        } else {
            Edge::Right
        })
    } else if t {
        Some(if nl {
            Edge::TopLeft
        } else if nr {
            Edge::TopRight
        } else {
            Edge::Top
        })
    } else if b && nl {
        Some(Edge::BottomLeft)
    } else if b && nr {
        Some(Edge::BottomRight)
    } else {
        None
    }
}

/// What an edge snaps to: (zone of the work area, (layout, zone) for Snap Assist).
/// The top edge maximizes (whole work area, no layout).
pub fn edge_zone(e: Edge) -> (Frac, Option<(usize, usize)>) {
    match e {
        Edge::Left => (LAYOUTS[L_HALVES][0], Some((L_HALVES, 0))),
        Edge::Right => (LAYOUTS[L_HALVES][1], Some((L_HALVES, 1))),
        Edge::Top => (Frac(0, 0, 12, 12), None),
        Edge::TopLeft => (LAYOUTS[L_QUARTERS][0], Some((L_QUARTERS, 0))),
        Edge::TopRight => (LAYOUTS[L_QUARTERS][1], Some((L_QUARTERS, 1))),
        Edge::BottomLeft => (LAYOUTS[L_QUARTERS][2], Some((L_QUARTERS, 2))),
        Edge::BottomRight => (LAYOUTS[L_QUARTERS][3], Some((L_QUARTERS, 3))),
    }
}

/// A monitor side the cursor can leave through into a neighbouring monitor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Top,
    Left,
    Right,
}

/// The cursor crossed a shared edge of `mon` through `side` and is still close
/// to it: snapping keeps behaving as if the cursor were on that edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hold {
    pub mon: RECT,
    pub side: Side,
    /// When the edge was crossed (ms).
    pub since: u64,
}

/// A shared side edge only holds after the cursor stayed near it this long
/// (crossing to the next monitor sideways is normal); the top edge holds at once.
pub const SIDE_DWELL_MS: u64 = 250;

fn inside(r: &RECT, p: POINT) -> bool {
    gfx::hit(r, p.x, p.y)
}

/// How far `p` is beyond `side` of `r` (> 0 outside) and whether it is within
/// the span of that side.
fn beyond(r: &RECT, side: Side, p: POINT) -> (i32, bool) {
    match side {
        Side::Top => (r.top - p.y, p.x >= r.left && p.x < r.right),
        Side::Left => (r.left - p.x, p.y >= r.top && p.y < r.bottom),
        Side::Right => (p.x - (r.right - 1), p.y >= r.top && p.y < r.bottom),
    }
}

/// `p` moved inside `r`.
pub fn clamp_into(r: &RECT, p: POINT) -> POINT {
    POINT { x: p.x.clamp(r.left, r.right - 1), y: p.y.clamp(r.top, r.bottom - 1) }
}

/// Resolve the cursor `p` against the monitors for snapping. At an edge shared
/// with another monitor the cursor does not stop, and with a timer polling it
/// usually jumps over a thin edge band between two samples. So when it leaves a
/// monitor through its top (or, after a short dwell, a side) into another
/// monitor and stays within `overshoot` pixels of that edge, the edge is held:
/// the returned effective point is clamped onto the edge of the monitor it
/// left. Returns (new hold, effective point, monitor to snap on if known).
pub fn track_point(mons: &[RECT], prev: Option<POINT>, p: POINT, hold: Option<Hold>, overshoot: i32, now: u64) -> (Option<Hold>, POINT, Option<RECT>) {
    let on = mons.iter().find(|m| inside(m, p)).copied();
    let held = |h: Hold| -> (Option<Hold>, POINT, Option<RECT>) {
        let active = h.side == Side::Top || now.saturating_sub(h.since) >= SIDE_DWELL_MS;
        if active {
            (Some(h), clamp_into(&h.mon, p), Some(h.mon))
        } else {
            (Some(h), p, on)
        }
    };
    if let Some(h) = hold {
        if !inside(&h.mon, p) {
            let (d, span) = beyond(&h.mon, h.side, p);
            if d > 0 && d <= overshoot && span {
                return held(h);
            }
        }
        // Back inside the monitor or too far away: released.
    } else if let (Some(q), Some(_)) = (prev, on) {
        if let Some(a) = mons.iter().find(|m| inside(m, q)) {
            if !inside(a, p) {
                for side in [Side::Top, Side::Left, Side::Right] {
                    let (d, span) = beyond(a, side, p);
                    if d > 0 && d <= overshoot && span {
                        return held(Hold { mon: *a, side, since: now });
                    }
                }
            }
        }
    }
    (None, p, on)
}

/// Invisible resize border of a window: DWM extended frame bounds minus the
/// window rect, as (left, top, right, bottom) thicknesses.
pub fn invisible_border(wr: &RECT, frame: &RECT) -> (i32, i32, i32, i32) {
    let c = |v: i32| v.clamp(0, 64);
    (c(frame.left - wr.left), c(frame.top - wr.top), c(wr.right - frame.right), c(wr.bottom - frame.bottom))
}

/// Window rect to set so that the visible frame covers `target` exactly.
pub fn compensate(target: &RECT, b: (i32, i32, i32, i32)) -> RECT {
    RECT { left: target.left - b.0, top: target.top - b.1, right: target.right + b.2, bottom: target.bottom + b.3 }
}

/// Snap Layouts bar metrics at a DPI: (thumb width, thumb height, gap, padding).
fn bar_metrics(dpi: u32) -> (i32, i32, i32, i32) {
    (sc(72, dpi), sc(48, dpi), sc(10, dpi), sc(12, dpi))
}
/// Extra space between the snap groups and the layouts.
fn group_sep(dpi: u32) -> i32 {
    sc(14, dpi)
}

/// Size of the Snap Layouts bar with `ng` snap groups before the layouts.
pub fn bar_size(dpi: u32, ng: usize) -> (i32, i32) {
    let (tw, th, gap, pad) = bar_metrics(dpi);
    let n = (ng + LAYOUTS.len()) as i32;
    let sep = if ng > 0 { group_sep(dpi) } else { 0 };
    (2 * pad + n * tw + (n - 1) * gap + sep, 2 * pad + th)
}

/// The slots of a bar placed at `bar`: `ng` snap groups, then the layouts.
pub fn bar_slots(bar: &RECT, dpi: u32, ng: usize) -> Vec<RECT> {
    let (tw, th, gap, pad) = bar_metrics(dpi);
    (0..ng + LAYOUTS.len())
        .map(|i| {
            let extra = if ng > 0 && i >= ng { group_sep(dpi) } else { 0 };
            gfx::rcw(bar.left + pad + i as i32 * (tw + gap) + extra, bar.top + pad, tw, th)
        })
        .collect()
}

/// Layout index of every slot: the groups' layouts, then every layout.
pub fn slot_layouts(group_layouts: &[usize]) -> Vec<usize> {
    group_layouts.iter().copied().chain(0..LAYOUTS.len()).collect()
}

/// Which (slot, zone) of the bar is under `p` (same coordinate space as `bar`).
/// `slots` comes from `slot_layouts`.
pub fn bar_hit(bar: &RECT, dpi: u32, slots: &[usize], p: POINT) -> Option<(usize, usize)> {
    let ng = slots.len().saturating_sub(LAYOUTS.len());
    for (i, t) in bar_slots(bar, dpi, ng).iter().enumerate() {
        if inside(t, p) {
            let l = *slots.get(i)?;
            return LAYOUTS.get(l)?.iter().position(|&f| inside(&zone_rect(t, f), p)).map(|z| (i, z));
        }
    }
    None
}

/// Where the drag-time bar goes: top centre of the monitor.
pub fn drag_bar_rect(mon: &RECT, dpi: u32, ng: usize) -> RECT {
    let (w, h) = bar_size(dpi, ng);
    gfx::rcw((mon.left + mon.right) / 2 - w / 2, mon.top + sc(8, dpi), w, h)
}

/// The handle shown at the top centre of the monitor while a window is dragged.
pub fn handle_rect(mon: &RECT, dpi: u32) -> RECT {
    let (w, h) = (sc(44, dpi), sc(6, dpi));
    gfx::rcw((mon.left + mon.right) / 2 - w / 2, mon.top, w, h)
}

/// Where the Win+Z picker goes: under the maximize button of the window frame,
/// kept inside the work area.
pub fn picker_rect(frame: &RECT, wa: &RECT, dpi: u32) -> RECT {
    let (w, h) = bar_size(dpi, 0);
    let cx = frame.right - sc(69, dpi);
    let x = (cx - w / 2).clamp(wa.left + sc(4, dpi), (wa.right - w - sc(4, dpi)).max(wa.left));
    let y = (frame.top + sc(36, dpi)).clamp(wa.top + sc(4, dpi), (wa.bottom - h - sc(4, dpi)).max(wa.top));
    gfx::rcw(x, y, w, h)
}

/// Vertical offset of the sliding bar `elapsed` ms into a `dur` ms slide over
/// `dist` pixels: -dist at the start, 0 at the end (ease-out cubic).
pub fn slide_offset(elapsed: u64, dur: u64, dist: i32) -> i32 {
    if elapsed >= dur || dur == 0 {
        return 0;
    }
    let t = elapsed as f32 / dur as f32;
    let e = 1.0 - (1.0 - t).powi(3);
    -(((1.0 - e) * dist as f32).round() as i32)
}

/// The small thumbnail that follows the cursor over the bar: the source aspect
/// ratio fitted in a `max` x `max` box, centred horizontally on the cursor
/// with the cursor `grab_y` pixels below its top (as if holding its title bar).
pub fn follower_rect(p: POINT, sw: i32, sh: i32, max: i32, grab_y: i32) -> RECT {
    let (sw, sh) = (sw.max(1) as i64, sh.max(1) as i64);
    let (w, h) = if sw >= sh { (max, (max as i64 * sh / sw) as i32) } else { ((max as i64 * sw / sh) as i32, max) };
    let (w, h) = (w.max(8), h.max(8));
    gfx::rcw(p.x - w / 2, p.y - grab_y.min(h / 2), w, h)
}

/// Vertical maximize: full height of the work area, same horizontal extent.
pub fn vmax_rect(frame: &RECT, wa: &RECT) -> RECT {
    RECT { left: frame.left, top: wa.top, right: frame.right, bottom: wa.bottom }
}

/// Is the frame vertically maximized in `wa` (within `tol` pixels)?
pub fn is_vmaxed(frame: &RECT, wa: &RECT, tol: i32) -> bool {
    (frame.top - wa.top).abs() <= tol && (frame.bottom - wa.bottom).abs() <= tol
}

/// Two button presses (time ms, point) form a double-click (same rules as
/// user32: within the double-click time and the SM_CXDOUBLECLK x SM_CYDOUBLECLK
/// rectangle centred on the first press).
pub fn is_double_click(prev: (u32, POINT), now: (u32, POINT), max_ms: u32, cx: i32, cy: i32) -> bool {
    now.0.wrapping_sub(prev.0) <= max_ms && (now.1.x - prev.1.x).abs() <= cx / 2 && (now.1.y - prev.1.y).abs() <= cy / 2
}

/// Rect for a snapped window dragged away and dropped with its frame at
/// `frame`: its size before snapping, keeping the cursor at the same relative
/// horizontal position and the top where it was, inside the work area.
pub fn unsnap_rect(frame: &RECT, cursor: POINT, orig: (i32, i32), wa: &RECT) -> RECT {
    let fw = gfx::width(frame).max(1) as i64;
    let rel = ((cursor.x - frame.left).clamp(0, fw as i32) as i64 * orig.0 as i64 / fw) as i32;
    let left = (cursor.x - rel).clamp(wa.left, (wa.right - orig.0).max(wa.left));
    let top = frame.top.clamp(wa.top, (wa.bottom - orig.1).max(wa.top));
    gfx::rcw(left, top, orig.0, orig.1)
}

/// Windows snapped together into one layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub layout: usize,
    /// (zone, window)
    pub wins: Vec<(usize, HWND)>,
}
/// How many snap groups are remembered (and shown in the bar).
pub const MAX_GROUPS: usize = 3;

/// Remember a snap group: the newest goes first, older groups sharing a window
/// with it are dropped.
pub fn record_group(groups: &mut Vec<Group>, g: Group) {
    if g.wins.len() < 2 || g.layout >= LAYOUTS.len() {
        return;
    }
    groups.retain(|o| !o.wins.iter().any(|(_, h)| g.wins.iter().any(|(_, x)| x == h)));
    groups.insert(0, g);
    groups.truncate(MAX_GROUPS);
}

/// Grid for `n` Snap Assist tiles in a `w` x `h` area: (columns, tile width,
/// tile height). Tiles are 4:3 thumbnails plus a `title_h` caption, at most
/// `max_w` wide; the column count giving the biggest tiles that fit wins.
pub fn assist_grid(n: usize, w: i32, h: i32, gap: i32, max_w: i32, title_h: i32) -> (usize, i32, i32) {
    let n = n.max(1);
    let mut best = (1, 1, 1);
    for cols in 1..=n {
        let rows = n.div_ceil(cols) as i32;
        let c = cols as i32;
        let mut tw = ((w - (c - 1) * gap) / c).min(max_w);
        // Shrink until the rows fit vertically too.
        let fit_h = (h - (rows - 1) * gap) / rows;
        let th_for = |tw: i32| tw * 3 / 4 + title_h;
        if th_for(tw) > fit_h {
            tw = ((fit_h - title_h) * 4 / 3).min(tw);
        }
        if tw > best.1 {
            best = (cols, tw, th_for(tw));
        }
    }
    best
}

/// Largest rect with the aspect ratio `sw`:`sh` centred in `area`.
pub fn fit_aspect(area: &RECT, sw: i32, sh: i32) -> RECT {
    let (aw, ah) = (gfx::width(area), gfx::height(area));
    if sw <= 0 || sh <= 0 || aw <= 0 || ah <= 0 {
        return *area;
    }
    let (w, h) = if aw as i64 * sh as i64 > ah as i64 * sw as i64 { ((ah as i64 * sw as i64 / sh as i64) as i32, ah) } else { (aw, (aw as i64 * sh as i64 / sw as i64) as i32) };
    gfx::rcw(area.left + (aw - w) / 2, area.top + (ah - h) / 2, w, h)
}

/// True when two rects are the same within `tol` pixels on every side.
pub fn near(a: &RECT, b: &RECT, tol: i32) -> bool {
    (a.left - b.left).abs() <= tol && (a.top - b.top).abs() <= tol && (a.right - b.right).abs() <= tol && (a.bottom - b.bottom).abs() <= tol
}

fn encode(z: Option<(usize, usize)>) -> usize {
    z.map_or(0, |(l, z)| l * 16 + z + 1)
}
fn decode(v: usize) -> Option<(usize, usize)> {
    if v == 0 {
        None
    } else {
        Some(((v - 1) / 16, (v - 1) % 16)).filter(|&(_, z)| z < 4)
    }
}

// ------------------------------------------------------------------ window helpers

/// Visible frame of a window (DWM extended frame bounds, else the window rect).
pub fn frame_rect(h: HWND) -> RECT {
    let mut fr = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut fr as *mut RECT as *mut c_void, 16) == 0 && fr.right > fr.left {
            return fr;
        }
    }
    window_rect(h)
}

fn border_of(h: HWND) -> (i32, i32, i32, i32) {
    invisible_border(&window_rect(h), &frame_rect(h))
}

/// Move/size a window so its visible frame covers `target` (restoring it first).
pub fn place(h: HWND, target: &RECT) -> bool {
    unsafe {
        if IsZoomed(h) != 0 || IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        for _ in 0..2 {
            let b = border_of(h);
            let r = compensate(target, b);
            if SetWindowPos(h, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) == 0 {
                warn!("snap: SetWindowPos on {:#x} ({}) failed: {}", h, class_name(h), last_error());
                return false;
            }
            // Moving to a monitor with another DPI can change the border: settle once more.
            if border_of(h) == b {
                break;
            }
        }
    }
    true
}

/// Can this window be snapped (a visible, resizable top level window that isn't ours)?
fn snappable(h: HWND) -> bool {
    unsafe {
        if h == 0 || IsWindow(h) == 0 || IsWindowVisible(h) == 0 || GetAncestor(h, GA_ROOT) != h {
            return false;
        }
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        if style & WS_THICKFRAME == 0 || style & WS_CHILD != 0 {
            return false;
        }
        let only = only_pid();
        if only != 0 && window_pid(h) != only {
            return false;
        }
        if window_pid(h) == GetCurrentProcessId() {
            // Our own file manager / transfer windows only.
            return taskbar::is_task_window(h);
        }
        true
    }
}

/// Snappable and movable by us: User Interface Privilege Isolation stops a
/// non-elevated process from moving windows of elevated ones (SetWindowPos
/// fails with ERROR_ACCESS_DENIED), so those are left alone (no preview that
/// would lie).
fn movable(h: HWND) -> bool {
    snappable(h) && !blocked_by_uipi(h)
}

fn process_elevated(pid: u32) -> bool {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p == 0 {
            return false;
        }
        let mut t: HANDLE = 0;
        let mut v = 0u32;
        let mut n = 0u32;
        let ok = OpenProcessToken(p, TOKEN_QUERY, &mut t) != 0 && GetTokenInformation(t, TOKEN_ELEVATION, &mut v as *mut u32 as *mut c_void, 4, &mut n) != 0;
        if t != 0 {
            CloseHandle(t);
        }
        CloseHandle(p);
        ok && v != 0
    }
}

fn blocked_by_uipi(h: HWND) -> bool {
    static SELF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let me = *SELF.get_or_init(|| process_elevated(unsafe { GetCurrentProcessId() }));
    !me && process_elevated(window_pid(h))
}

/// Testing aid: `BS_SNAP_PID=<pid>` limits snapping (hook, picker, assist
/// candidates, double-clicks) to the windows of one process, so tests never
/// touch other windows.
fn only_pid() -> u32 {
    static PID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *PID.get_or_init(|| std::env::var("BS_SNAP_PID").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// `BS_SNAP_LOG=1` logs every drag in detail.
fn verbose() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var_os("BS_SNAP_LOG").is_some())
}

/// Area windows snap into on a monitor: the work area minus Rusty Explorer's taskbars.
fn snap_area(m: HMONITOR) -> RECT {
    taskbar::usable_area(m)
}

fn monitor_at_rect(r: &RECT) -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }, MONITOR_DEFAULTTONEAREST) }
}

fn monitor_rects() -> Vec<RECT> {
    taskbar::monitors()
        .into_iter()
        .map(|m| unsafe {
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(m, &mut mi);
            mi.rcMonitor
        })
        .collect()
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn ctl() -> HWND {
    CTL.with(|c| c.get())
}

fn icon_of(h: HWND) -> HICON {
    let icon = taskbar::with(|s| s.tasks.iter().find(|t| t.hwnd == h).map_or(0, |t| t.icon)).unwrap_or(0);
    if icon != 0 {
        icon
    } else {
        taskbar::exe_icon(&process_path(window_pid(h)).unwrap_or_default())
    }
}

/// Whether Windows really blurs behind acrylic windows. Without a graphics card (virtual
/// machines), over remote desktop, in energy saver or with transparency effects off it paints
/// a solid color instead, without telling.
fn blur_works() -> bool {
    std::env::var_os("BS_NO_ACRYLIC").is_none()
        && reg_get_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "EnableTransparency") != Some(0)
        && unsafe { GetSystemMetrics(0x1000 /*SM_REMOTESESSION*/) } == 0
        && !energy_saver()
        && has_gpu()
}
fn energy_saver() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.SystemStatusFlag == 1 }
}
/// The first graphics adapter is a real one, not Microsoft's software renderer.
fn has_gpu() -> bool {
    static GPU: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *GPU.get_or_init(|| unsafe {
        let lib = LoadLibraryW(wz("dxgi.dll").as_ptr());
        let f = if lib == 0 { std::ptr::null() } else { GetProcAddress(lib, c"CreateDXGIFactory1".as_ptr() as *const u8) as *const c_void };
        if f.is_null() {
            return false;
        }
        const IID_IDXGIFACTORY1: GUID = guid(0x770AAE78, 0xF26F, 0x4DBA, [0xA8, 0x29, 0x25, 0x3C, 0x83, 0xD1, 0xB3, 0x87]);
        let create: unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(f);
        let mut p: *mut c_void = std::ptr::null_mut();
        if create(&IID_IDXGIFACTORY1, &mut p) < 0 || p.is_null() {
            return false;
        }
        let factory = Com(p);
        let mut a: *mut c_void = std::ptr::null_mut();
        // IDXGIFactory1::EnumAdapters1, IDXGIAdapter1::GetDesc1
        if factory.f::<unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT>(12)(factory.0, 0, &mut a) < 0 || a.is_null() {
            return false;
        }
        let adapter = Com(a);
        // DXGI_ADAPTER_DESC1: VendorId at byte 256, Flags at 304
        let mut desc = [0u64; 39];
        if adapter.f::<unsafe extern "system" fn(*mut c_void, *mut u64) -> HRESULT>(10)(adapter.0, desc.as_mut_ptr()) < 0 {
            return false;
        }
        let (vendor, flags) = (desc[32] as u32, desc[38] as u32);
        vendor != 0x1414 && flags & 2 /*DXGI_ADAPTER_FLAG_SOFTWARE*/ == 0
    })
}

/// Turn on the acrylic blur behind a popup (tint `rgb` at `alpha`). Pixels
/// painted pure black then show the blur (see `paint_keyed`).
fn set_acrylic(h: HWND, rgb: COLORREF, alpha: u8) -> bool {
    if !blur_works() {
        return false;
    }
    let mut pol = AccentPolicy { state: ACCENT_ENABLE_ACRYLICBLURBEHIND, flags: 0, color: ((alpha as u32) << 24) | (rgb & 0xFF_FFFF), anim: 0 };
    let mut d = WinCompAttrData { attr: WCA_ACCENT_POLICY, data: &mut pol as *mut AccentPolicy as *mut c_void, size: std::mem::size_of::<AccentPolicy>() };
    static F: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let f = *F.get_or_init(|| unsafe { GetProcAddress(GetModuleHandleW(wz("user32.dll").as_ptr()), c"SetWindowCompositionAttribute".as_ptr() as *const u8) as usize });
    if f == 0 {
        return false;
    }
    unsafe {
        let f: SetWcaFn = std::mem::transmute::<usize, SetWcaFn>(f);
        f(h, &mut d) != 0
    }
}

/// 32-bit back buffer whose alpha channel is set after drawing.
struct ABuf {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}
impl Default for ABuf {
    fn default() -> Self {
        ABuf { dc: 0, bmp: 0, old: 0, bits: std::ptr::null_mut(), w: 0, h: 0 }
    }
}
impl ABuf {
    fn prepare(&mut self, w: i32, h: i32) -> HDC {
        unsafe {
            if self.dc == 0 {
                self.dc = CreateCompatibleDC(0);
            }
            if self.bmp == 0 || self.w != w || self.h != h {
                if self.bmp != 0 {
                    SelectObject(self.dc, self.old);
                    DeleteObject(self.bmp);
                    self.bmp = 0;
                }
                let mut bi: BITMAPINFO = std::mem::zeroed();
                bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bi.bmiHeader.biWidth = w;
                bi.bmiHeader.biHeight = -h;
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                let mut bits: *mut c_void = std::ptr::null_mut();
                self.bmp = CreateDIBSection(self.dc, &bi, DIB_RGB_COLORS, &mut bits, 0, 0);
                if self.bmp == 0 {
                    return 0;
                }
                self.bits = bits as *mut u32;
                self.old = SelectObject(self.dc, self.bmp);
                self.w = w;
                self.h = h;
            }
        }
        self.dc
    }
}
impl Drop for ABuf {
    fn drop(&mut self) {
        unsafe {
            if self.bmp != 0 {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
            }
            if self.dc != 0 {
                DeleteDC(self.dc);
            }
        }
    }
}

/// WM_PAINT for an acrylic window: `draw` paints on black; with `keyed`, black
/// pixels become fully transparent (showing the blur) and everything else
/// opaque.
fn paint_keyed(hwnd: HWND, buf: &mut ABuf, keyed: bool, draw: impl FnOnce(HDC, RECT)) {
    unsafe {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let wdc = BeginPaint(hwnd, &mut ps);
        let rc = client_rect(hwnd);
        let (w, h) = (rc.right.max(1), rc.bottom.max(1));
        let dc = buf.prepare(w, h);
        if dc != 0 && !buf.bits.is_null() {
            gfx::fill(dc, &gfx::rc(0, 0, w, h), 0);
            draw(dc, rc);
            if keyed {
                GdiFlush();
                let px = std::slice::from_raw_parts_mut(buf.bits, (w * h) as usize);
                for p in px.iter_mut() {
                    *p = if *p & 0xFF_FFFF == 0 { 0 } else { *p | 0xFF00_0000 };
                }
            }
            BitBlt(wdc, 0, 0, w, h, dc, 0, 0, SRCCOPY);
        }
        EndPaint(hwnd, &ps);
    }
}

// ------------------------------------------------------------------ state

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Max,
    /// (layout, zone)
    Zone(usize, usize),
    /// (group index in the drag's snapshot, zone)
    Group(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Target {
    /// Visible area to fill.
    rect: RECT,
    kind: Kind,
    wa: RECT,
}

impl Target {
    /// Code returned to tests by WM_SNAP_SIM_MOVE.
    fn code(&self) -> isize {
        match self.kind {
            Kind::Max => 0x1000,
            Kind::Zone(l, z) => encode(Some((l, z))) as isize,
            Kind::Group(g, z) => 0x2000 + (g * 16 + z) as isize,
        }
    }
}

#[derive(Clone)]
struct BarGroup {
    layout: usize,
    icons: Vec<(usize, HICON)>,
}

struct Drag {
    hwnd: HWND,
    start: RECT,
    size: (i32, i32),
    zoomed: bool,
    /// Hit test where the window was grabbed (None: no answer).
    ht: Option<usize>,
    resize: bool,
    sim: bool,
    size_changes: u32,
    target: Option<Target>,
    prev: Option<POINT>,
    hold: Option<Hold>,
    mons: Vec<RECT>,
    /// Snap groups offered in the bar (snapshot at the start of the drag).
    groups: Vec<Group>,
    bar_groups: Vec<BarGroup>,
    // Diagnostics.
    ticks: u32,
    lo: POINT,
    hi: POINT,
    last_target: Option<Target>,
}

thread_local! {
    static CTL: Cell<HWND> = const { Cell::new(0) };
    static PREVIEW: Cell<HWND> = const { Cell::new(0) };
    static PREVIEW_AT: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static BAR: Cell<HWND> = const { Cell::new(0) };
    /// Screen rect of the bar's visual part (the window also covers the strip above it).
    static BAR_AT: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static HANDLE_WND: Cell<HWND> = const { Cell::new(0) };
    static FOLLOW: Cell<HWND> = const { Cell::new(0) };
    static FOLLOW_SZ: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    /// Real window hidden (empty window region) while its thumbnail follows the cursor.
    static HIDDEN: Cell<HWND> = const { Cell::new(0) };
    static ASSIST: Cell<HWND> = const { Cell::new(0) };
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static GROUPS: RefCell<Vec<Group>> = const { RefCell::new(Vec::new()) };
    /// Windows we snapped: (window, snapped frame size, size before snapping).
    static SNAPPED: RefCell<Vec<(HWND, (i32, i32), (i32, i32))>> = const { RefCell::new(Vec::new()) };
    /// Vertically maximized windows: (window, top, bottom before).
    static VMAX: RefCell<Vec<(HWND, i32, i32)>> = const { RefCell::new(Vec::new()) };
    /// Double-click on a top/bottom border waiting for the button release: (window, frame then, polls).
    static PENDING_DBL: Cell<Option<(HWND, RECT, u32)>> = const { Cell::new(None) };
    /// A snap just applied, checked once more shortly after.
    static VERIFY: Cell<Option<(HWND, Target)>> = const { Cell::new(None) };
}

static CTL_HWND: AtomicIsize = AtomicIsize::new(0);

fn with_drag<R>(f: impl FnOnce(&mut Drag) -> R) -> Option<R> {
    DRAG.with(|d| d.borrow_mut().as_mut().map(f))
}

// ------------------------------------------------------------------ Windows' own snapping
//
// Windows snaps too, without explorer.exe: the host of its packaged apps (apphost.rs) shows a layouts bar of its own
// and moves the window that is let go. Hiding its bar isn't enough, and `EnableSnapBar` doesn't stop a host that runs
// already, so its window arranging is off while a window is dragged. Only then: it is also what pulls a maximized
// window loose and what answers Win+arrows. It is never saved, and nobody is told: Windows reads it as it goes.

/// The left button is down, as the mouse hook saw it.
static BUTTON: AtomicBool = AtomicBool::new(false);
/// We turned Windows' arranging off.
static ARRANGING_OFF: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Press {
    hwnd: HWND,
    at: u64,
    /// When the button was let go.
    up: Option<u64>,
}

thread_local! {
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
}

fn arranging() -> bool {
    let mut v: BOOL = 1;
    unsafe { SystemParametersInfoW(0x0082 /*SPI_GETWINARRANGING*/, 0, &mut v as *mut BOOL as *mut c_void, 0) };
    v != 0
}
fn set_arranging(on: bool) {
    // (the value goes in uiParam)
    unsafe { SystemParametersInfoW(0x0083 /*SPI_SETWINARRANGING*/, on as u32, std::ptr::null_mut(), 0) };
}

/// The button went down at `p`, before Windows starts to move anything.
fn press(p: POINT) {
    let h = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
    // on again first: a maximized window needs it, right after another drag too
    end_press();
    let ours = config::get().snap_enabled;
    // (the windows of elevated programs can't be moved by us: those stay Windows')
    if !ours || !movable(h) {
        return;
    }
    PRESS.with(|c| c.set(Some(Press { hwnd: h, at: now_ms(), up: None })));
    press_tick();
    unsafe { SetTimer(ctl(), T_PRESS, POLL_MS, std::ptr::null()) };
}

fn press_tick() {
    // Windows still finishes the move after the button is let go
    const AFTER: u64 = 300;
    let Some(mut s) = PRESS.with(|c| c.get()) else {
        end_press();
        return;
    };
    let now = now_ms();
    // (the keys are for a hook that Windows removed meanwhile; at first they don't have the press yet)
    let held = BUTTON.load(Ordering::SeqCst) && (now.saturating_sub(s.at) < 200 || unsafe { GetAsyncKeyState(VK_LBUTTON) < 0 || GetAsyncKeyState(0x02 /*VK_RBUTTON, swapped*/) < 0 });
    if held {
        if !ARRANGING_OFF.load(Ordering::SeqCst) && unsafe { IsZoomed(s.hwnd) } == 0 && arranging() {
            ARRANGING_OFF.store(true, Ordering::SeqCst);
            set_arranging(false);
        }
        return;
    }
    let up = *s.up.get_or_insert(now);
    PRESS.with(|c| c.set(Some(s)));
    if now.saturating_sub(up) >= AFTER {
        end_press();
    }
}

fn end_press() {
    unsafe { KillTimer(ctl(), T_PRESS) };
    PRESS.with(|c| c.set(None));
    if ARRANGING_OFF.swap(false, Ordering::SeqCst) {
        set_arranging(true);
    }
}

/// Windows' arranging as the user has it: at the start, for a shell that ended during a drag, and before leaving.
pub fn give_back_arranging() {
    ARRANGING_OFF.store(false, Ordering::SeqCst);
    if !arranging() && reg_get_string(HKEY_CURRENT_USER, r"Control Panel\Desktop", "WindowArrangementActive").as_deref() != Some("0") {
        set_arranging(true);
    }
}

/// Install the hooks and create the controller. Call once on the shell thread.
pub fn init() {
    register_class::<Ctl>("BS_SnapCtl", 0, IDC_ARROW);
    register_class::<Preview>("BS_SnapPreview", 0, IDC_ARROW);
    register_class::<Bar>("BS_SnapBar", 0, IDC_ARROW);
    register_class::<Assist>("BS_SnapAssist", 0, IDC_ARROW);
    register_class::<Handle>("BS_SnapHandle", 0, IDC_ARROW);
    register_class::<Follow>("BS_SnapFollow", 0, IDC_ARROW);
    let ctl = create_window(Ctl, "BS_SnapCtl", "", 0, 0, 0, 0, 0, 0, HWND_MESSAGE);
    CTL.with(|c| c.set(ctl));
    CTL_HWND.store(ctl, Ordering::SeqCst);
    recover_hidden();
    if !crate::app::test_mode() {
        give_back_arranging();
    }
    let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, 0, win_event, only_pid(), 0, WINEVENT_OUTOFCONTEXT) };
    if hook == 0 {
        warn!("snap: SetWinEventHook failed: {}", last_error());
    }
    // The double-click hook observes every click of the session: in the
    // side-by-side test mode only when limited to a test process.
    if !crate::app::test_mode() || only_pid() != 0 {
        start_mouse_hook();
    }
}

unsafe extern "system" fn win_event(_hook: HANDLE, event: u32, hwnd: HWND, id_object: i32, _child: i32, _thread: u32, _time: u32) {
    if id_object != OBJID_WINDOW || hwnd == 0 {
        return;
    }
    // Handled from the message loop, never nested inside a tick (out-of-context
    // events can arrive while we wait on a cross-process SendMessage).
    match event {
        EVENT_SYSTEM_MOVESIZESTART => {
            PostMessageW(ctl(), WM_SNAP_EV_START, 0, hwnd);
        }
        EVENT_SYSTEM_MOVESIZEEND => {
            PostMessageW(ctl(), WM_SNAP_EV_END, 0, hwnd);
        }
        _ => {}
    }
}

fn drag_start(hwnd: HWND, sim: bool) {
    unsafe { KillTimer(ctl(), T_POLL) };
    end_drag_visuals();
    DRAG.with(|d| *d.borrow_mut() = None);
    if !config::get().snap_enabled || !snappable(hwnd) {
        return;
    }
    // A new drag dismisses a Snap Assist still waiting for a pick.
    if ASSIST.with(|a| a.get()) != 0 && unsafe { GetAncestor(hwnd, GA_ROOT) } != ASSIST.with(|a| a.get()) {
        close_assist();
    }
    if blocked_by_uipi(hwnd) {
        warn!("snap: {:#x} ({}) belongs to an elevated process; Rusty Explorer is not elevated and cannot move it", hwnd, class_name(hwnd));
        return;
    }
    let wr = window_rect(hwnd);
    let zoomed = unsafe { IsZoomed(hwnd) != 0 };
    // Grabbed by a resize border? Then it's a resize, not a move.
    let ht = if sim {
        Some(HTCAPTION)
    } else {
        let p = cursor_pos();
        let mut r = 0usize;
        let ok = unsafe { SendMessageTimeoutW(hwnd, WM_NCHITTEST, 0, makelong(p.x, p.y), SMTO_ABORTIFHUNG, 100, &mut r) } != 0;
        ok.then_some(r)
    };
    let resize = ht.is_some_and(|h| (HTLEFT..=HTBOTTOMRIGHT).contains(&h));
    if resize && !sim {
        // Windows' own, which stretches a border taken to the edge of the screen
        end_press();
    }
    let groups = live_groups(hwnd);
    let bar_groups =
        groups.iter().map(|g| BarGroup { layout: g.layout, icons: g.wins.iter().filter(|(_, h)| *h != hwnd).map(|&(z, h)| (z, icon_of(h))).collect() }).collect();
    let p0 = if sim { POINT::default() } else { cursor_pos() };
    if verbose() {
        debug!("snap: start {:#x} ({}) ht {:?} zoomed {} resize {} groups {}", hwnd, class_name(hwnd), ht, zoomed, resize, groups.len());
    }
    DRAG.with(|d| {
        *d.borrow_mut() = Some(Drag {
            hwnd,
            start: wr,
            size: (gfx::width(&wr), gfx::height(&wr)),
            zoomed,
            ht,
            resize,
            sim,
            size_changes: 0,
            target: None,
            prev: None,
            hold: None,
            mons: monitor_rects(),
            groups,
            bar_groups,
            ticks: 0,
            lo: p0,
            hi: p0,
            last_target: None,
        })
    });
    if !resize && !sim {
        unsafe { SetTimer(ctl(), T_POLL, POLL_MS, std::ptr::null()) };
    }
}

/// Groups that can be offered while dragging `dragged`: dead windows pruned,
/// at least one window left besides the dragged one.
fn live_groups(dragged: HWND) -> Vec<Group> {
    GROUPS.with(|g| {
        let mut g = g.borrow_mut();
        for grp in g.iter_mut() {
            grp.wins.retain(|&(_, h)| unsafe { IsWindow(h) } != 0 && snappable(h));
        }
        g.retain(|grp| !grp.wins.is_empty());
        g.iter().filter(|grp| grp.wins.iter().any(|&(_, h)| h != dragged)).cloned().collect()
    })
}

/// One step of an ongoing drag with the cursor at `p`.
fn drag_tick(p: POINT) {
    let Some((hwnd, resize)) = with_drag(|d| (d.hwnd, d.resize)) else { return };
    if resize {
        return;
    }
    if unsafe { IsWindow(hwnd) } == 0 {
        cancel_drag();
        return;
    }
    let wr = window_rect(hwnd);
    let sz = (gfx::width(&wr), gfx::height(&wr));
    let resize = with_drag(|d| {
        if sz != d.size {
            d.size = sz;
            // A window restored from maximized / unsnapped changes size once at
            // the start of a move. Only without a hit test answer does a size
            // that keeps changing mean the drag is a resize.
            if d.ht.is_none() && !d.zoomed {
                d.size_changes += 1;
                if d.size_changes >= 2 {
                    d.resize = true;
                    d.target = None;
                }
            }
        }
        d.resize
    })
    .unwrap_or(true);
    if resize {
        end_drag_visuals();
        return;
    }
    let zoomed_now = unsafe { IsZoomed(hwnd) } != 0;
    let (mons, prev, hold, groups_l, bar_groups) =
        with_drag(|d| (d.mons.clone(), d.prev, d.hold, d.groups.iter().map(|g| g.layout).collect::<Vec<_>>(), d.bar_groups.clone())).unwrap_or_default();
    let dpi0 = taskbar::monitor_dpi(unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) });
    let (hold, eff, anchor) = track_point(&mons, prev, p, hold, sc(40, dpi0), now_ms());
    let mon = anchor.unwrap_or_else(|| monitor_info_at(p).rcMonitor);
    let hm = monitor_at_rect(&mon);
    let (wa, dpi) = (snap_area(hm), taskbar::monitor_dpi(hm));
    let s = |v: i32| sc(v, dpi);
    let ng = groups_l.len();
    let slots = slot_layouts(&groups_l);
    // Snap Layouts bar near the top centre.
    let bar_r = drag_bar_rect(&mon, dpi, ng);
    let reveal = gfx::rc(bar_r.left, mon.top, bar_r.right, mon.top + s(12));
    let keep = gfx::rc(bar_r.left - s(24), mon.top, bar_r.right + s(24), bar_r.bottom + s(24));
    let bar_on = BAR.with(|b| b.get()) != 0 && BAR_AT.with(|b| b.get()) == bar_r;
    let show_bar = !zoomed_now && (inside(&reveal, eff) || (bar_on && inside(&keep, eff)));
    let mut target = None;
    if show_bar {
        let hot = bar_hit(&bar_r, dpi, &slots, eff);
        show_drag_bar(&mon, &bar_r, dpi, bar_groups, hot);
        if let Some((slot, z)) = hot {
            let l = slots[slot];
            let kind = if slot < ng { Kind::Group(slot, z) } else { Kind::Zone(l, z) };
            target = Some(Target { rect: zone_rect(&wa, LAYOUTS[l][z]), kind, wa });
        }
    } else {
        close_bar();
    }
    if target.is_none() && !zoomed_now {
        if let Some(e) = edge_at(eff, &mon, s(3).max(2), s(40)) {
            let (f, layout) = edge_zone(e);
            let kind = layout.map_or(Kind::Max, |(l, z)| Kind::Zone(l, z));
            target = Some(Target { rect: zone_rect(&wa, f), kind, wa });
        }
    }
    match target {
        Some(t) => show_preview(&gfx::inflate(&t.rect, -s(6), -s(6)), dpi, hwnd),
        None => hide_preview(),
    }
    if show_bar || zoomed_now {
        hide_handle();
    } else {
        show_handle(&mon, dpi);
    }
    // While the bar is there the window is a thumbnail at the cursor, or one would cover the other.
    if show_bar {
        show_follower(hwnd, p, dpi);
        hide_real(hwnd);
    } else {
        hide_follower();
        unhide_real();
    }
    unsafe {
        let b = BAR.with(|b| b.get());
        let f = FOLLOW.with(|f| f.get());
        if b != 0 {
            // right below the thumbnail: raised over it and back at each step, they flicker
            SetWindowPos(b, if f != 0 { f } else { HWND_TOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    let changed = with_drag(|d| {
        d.prev = Some(p);
        d.hold = hold;
        let changed = d.target != target;
        d.target = target;
        if target.is_some() {
            d.last_target = target;
        }
        d.ticks += 1;
        d.lo = POINT { x: d.lo.x.min(p.x), y: d.lo.y.min(p.y) };
        d.hi = POINT { x: d.hi.x.max(p.x), y: d.hi.y.max(p.y) };
        changed
    })
    .unwrap_or(false);
    if verbose() && changed {
        trace!("snap: tick {},{} eff {},{} hold {:?} mon {:?} target {:?}", p.x, p.y, eff.x, eff.y, hold.map(|h| h.side), mon, target.map(|t| t.kind));
    }
}

fn cancel_drag() {
    unsafe { KillTimer(ctl(), T_POLL) };
    DRAG.with(|d| d.borrow_mut().take());
    end_drag_visuals();
}

fn drag_end() {
    unsafe { KillTimer(ctl(), T_POLL) };
    let d = DRAG.with(|d| d.borrow_mut().take());
    // The real window comes back after it was placed (no flash at the drop point).
    hide_preview();
    close_bar();
    hide_handle();
    hide_follower();
    let Some(d) = d else {
        unhide_real();
        return;
    };
    if d.resize || !config::get().snap_enabled {
        unhide_real();
        return;
    }
    let edge_dist = d.mons.iter().map(|m| (d.lo.x - m.left).abs().min((d.hi.x - m.right + 1).abs()).min((d.lo.y - m.top).abs())).min().unwrap_or(i32::MAX);
    if verbose() || d.target.is_some() || d.last_target.is_some() || edge_dist <= 8 {
        debug!(
            "snap: drag of {:#x} ({}) ended: ht {:?}, {} polls, cursor x {}..{} y {}..{}, target {:?} (last seen {:?})",
            d.hwnd,
            class_name(d.hwnd),
            d.ht,
            d.ticks,
            d.lo.x,
            d.hi.x,
            d.lo.y,
            d.hi.y,
            d.target.map(|t| t.kind),
            d.last_target.map(|t| t.kind)
        );
    }
    match d.target {
        Some(t) => {
            apply(d.hwnd, &t, &d.groups);
            unhide_real();
            if !d.sim {
                // Make sure nothing (e.g. the native move loop finishing) undid it.
                VERIFY.with(|v| v.set(Some((d.hwnd, t))));
                unsafe { SetTimer(ctl(), T_VERIFY, 250, std::ptr::null()) };
            }
        }
        None => {
            unhide_real();
            if window_rect(d.hwnd) != d.start {
                unsnap_restore(d.hwnd, d.prev.unwrap_or_else(cursor_pos));
            }
        }
    }
}

fn verify_snap() {
    unsafe { KillTimer(ctl(), T_VERIFY) };
    let Some((h, t)) = VERIFY.with(|v| v.take()) else { return };
    if DRAG.with(|d| d.borrow().is_some()) || unsafe { IsWindow(h) == 0 || IsIconic(h) != 0 } || !movable(h) {
        return;
    }
    match t.kind {
        Kind::Max => {
            if unsafe { IsZoomed(h) } == 0 {
                debug!("snap: {:#x} was not maximized after the drop, maximizing again", h);
                unsafe { ShowWindow(h, SW_MAXIMIZE) };
            }
        }
        _ => {
            let f = frame_rect(h);
            if unsafe { IsZoomed(h) } == 0 && !near(&f, &t.rect, 4) {
                debug!("snap: {:#x} moved after the drop ({:?} instead of {:?}), placing again", h, f, t.rect);
                place(h, &t.rect);
            }
        }
    }
}

fn apply(hwnd: HWND, t: &Target, groups: &[Group]) {
    if !movable(hwnd) {
        return;
    }
    match t.kind {
        Kind::Max => unsafe {
            ShowWindow(hwnd, SW_MAXIMIZE);
        },
        Kind::Zone(l, z) => {
            snap_place(hwnd, &t.rect);
            assist(l, t.wa, vec![(z, hwnd)]);
        }
        Kind::Group(gi, z) => {
            let Some(g) = groups.get(gi) else { return };
            let l = g.layout;
            snap_place(hwnd, &zone_rect(&t.wa, LAYOUTS[l][z]));
            let mut filled = vec![(z, hwnd)];
            for &(gz, gh) in &g.wins {
                if gh == hwnd || filled.iter().any(|f| f.0 == gz) || gz >= LAYOUTS[l].len() || !movable(gh) {
                    continue;
                }
                snap_place(gh, &zone_rect(&t.wa, LAYOUTS[l][gz]));
                unsafe { SetWindowPos(gh, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
                filled.push((gz, gh));
            }
            unsafe {
                SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                SetForegroundWindow(hwnd);
            }
            assist(l, t.wa, filled);
        }
    }
}

/// Place a window into a zone, remembering its size from before the first snap.
fn snap_place(h: HWND, r: &RECT) {
    let zoomed = unsafe { IsZoomed(h) } != 0;
    let before = frame_rect(h);
    if !place(h, r) {
        return;
    }
    let f = frame_rect(h);
    let now = (gfx::width(&f), gfx::height(&f));
    SNAPPED.with(|s| {
        let mut s = s.borrow_mut();
        if let Some(e) = s.iter_mut().find(|e| e.0 == h) {
            e.1 = now;
        } else if !zoomed {
            s.push((h, now, (gfx::width(&before), gfx::height(&before))));
        }
        s.retain(|e| unsafe { IsWindow(e.0) } != 0);
    });
    VMAX.with(|v| v.borrow_mut().retain(|e| e.0 != h));
}

/// A window we snapped (or vertically maximized) was dragged away and dropped
/// without a target: give it its previous size back.
fn unsnap_restore(h: HWND, cursor: POINT) {
    if unsafe { IsZoomed(h) != 0 || IsIconic(h) != 0 } || !movable(h) {
        return;
    }
    let f = frame_rect(h);
    let m = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    let wa = snap_area(m);
    let tol = sc(4, taskbar::monitor_dpi(m));
    if let Some((_, top, bottom)) = VMAX.with(|v| v.borrow().iter().find(|e| e.0 == h).copied()) {
        VMAX.with(|v| v.borrow_mut().retain(|e| e.0 != h));
        // Still as tall as it was made (not resized since)?
        if (gfx::height(&f) - gfx::height(&wa)).abs() <= tol * 2 {
            let hh = bottom - top;
            let t = f.top.clamp(wa.top, (wa.bottom - hh).max(wa.top));
            place(h, &gfx::rc(f.left, t, f.right, t + hh));
        }
        return;
    }
    let Some((_, snapped, orig)) = SNAPPED.with(|s| s.borrow().iter().find(|e| e.0 == h).copied()) else { return };
    SNAPPED.with(|s| s.borrow_mut().retain(|e| e.0 != h));
    if (gfx::width(&f) - snapped.0).abs() <= tol && (gfx::height(&f) - snapped.1).abs() <= tol && orig.0 > 0 && orig.1 > 0 {
        place(h, &unsnap_rect(&f, cursor, orig, &wa));
    }
}

/// Snap a window into zone `z` of layout `l` on its monitor (Win+Z picker, tests).
pub fn snap_into(hwnd: HWND, l: usize, z: usize) {
    if l >= LAYOUTS.len() || z >= LAYOUTS[l].len() || !movable(hwnd) {
        return;
    }
    let wa = snap_area(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) });
    apply(hwnd, &Target { rect: zone_rect(&wa, LAYOUTS[l][z]), kind: Kind::Zone(l, z), wa }, &[]);
}

// ------------------------------------------------------------------ vertical maximize (double-click on the top/bottom border)

fn start_mouse_hook() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| unsafe {
        let h = SetWindowsHookExW(WH_MOUSE_LL, ll_mouse, hinst(), 0);
        if h == 0 {
            warn!("snap: mouse hook failed: {}", last_error());
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {}
        UnhookWindowsHookEx(h);
    });
}

thread_local! {
    static LAST_DOWN: Cell<Option<(u32, POINT)>> = const { Cell::new(None) };
}

/// Low-level mouse hook: only watches the left button, for drags and
/// double-clicks, and always passes everything on.
unsafe extern "system" fn ll_mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && wp as u32 == WM_LBUTTONUP {
        BUTTON.store(false, Ordering::SeqCst);
    }
    if code >= 0 && wp as u32 == WM_LBUTTONDOWN && lp != 0 {
        let m = &*(lp as *const MSLLHOOKSTRUCT);
        BUTTON.store(true, Ordering::SeqCst);
        let c = CTL_HWND.load(Ordering::Relaxed);
        if c != 0 && !crate::app::test_mode() {
            PostMessageW(c, WM_SNAP_PRESS, 0, makelong(m.pt.x, m.pt.y));
        }
        let now = (m.time, m.pt);
        let prev = LAST_DOWN.with(|l| l.get());
        let dbl = prev.is_some_and(|p| is_double_click(p, now, GetDoubleClickTime(), GetSystemMetrics(SM_CXDOUBLECLK), GetSystemMetrics(SM_CYDOUBLECLK)));
        LAST_DOWN.with(|l| l.set(if dbl { None } else { Some(now) }));
        if dbl {
            let c = CTL_HWND.load(Ordering::Relaxed);
            if c != 0 {
                PostMessageW(c, WM_SNAP_DBL, 0, makelong(m.pt.x, m.pt.y));
            }
        }
    }
    CallNextHookEx(0, code, wp, lp)
}

/// A double-click at `p`: on the top or bottom resize border of a window,
/// toggle its vertical maximize. Real clicks wait for the button release and
/// check that the window didn't change meanwhile (Windows may handle it
/// itself); simulated ones act at once.
fn dbl_click(p: POINT, sim: bool) -> bool {
    if !config::get().snap_enabled {
        return false;
    }
    let h = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
    if !movable(h) || unsafe { IsZoomed(h) != 0 || IsIconic(h) != 0 } {
        return false;
    }
    let mut ht = 0usize;
    if unsafe { SendMessageTimeoutW(h, WM_NCHITTEST, 0, makelong(p.x, p.y), SMTO_ABORTIFHUNG, 100, &mut ht) } == 0 || (ht != HTTOP && ht != HTBOTTOM) {
        return false;
    }
    if sim {
        return vmax_toggle(h);
    }
    PENDING_DBL.with(|c| c.set(Some((h, frame_rect(h), 0))));
    unsafe { SetTimer(ctl(), T_DBL, 60, std::ptr::null()) };
    true
}

fn dbl_pending() {
    let Some((h, f0, n)) = PENDING_DBL.with(|c| c.get()) else {
        unsafe { KillTimer(ctl(), T_DBL) };
        return;
    };
    if unsafe { GetAsyncKeyState(VK_LBUTTON) } < 0 && n < 50 {
        PENDING_DBL.with(|c| c.set(Some((h, f0, n + 1))));
        return;
    }
    unsafe { KillTimer(ctl(), T_DBL) };
    PENDING_DBL.with(|c| c.set(None));
    if unsafe { IsWindow(h) != 0 && IsZoomed(h) == 0 } && frame_rect(h) == f0 {
        vmax_toggle(h);
    } else if verbose() {
        debug!("snap: double-click on a border: the window changed by itself, leaving it");
    }
}

/// Stretch a window to the full height of its work area, or give it back its
/// previous height.
fn vmax_toggle(h: HWND) -> bool {
    let m = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
    let wa = snap_area(m);
    let f = frame_rect(h);
    let tol = sc(4, taskbar::monitor_dpi(m));
    let saved = VMAX.with(|v| v.borrow().iter().find(|e| e.0 == h).copied());
    if let (Some((_, top, bottom)), true) = (saved, is_vmaxed(&f, &wa, tol)) {
        VMAX.with(|v| v.borrow_mut().retain(|e| e.0 != h));
        return place(h, &gfx::rc(f.left, top, f.right, bottom));
    }
    if is_vmaxed(&f, &wa, tol) {
        return false;
    }
    VMAX.with(|v| {
        let mut v = v.borrow_mut();
        v.retain(|e| e.0 != h && unsafe { IsWindow(e.0) } != 0);
        v.push((h, f.top, f.bottom));
    });
    place(h, &vmax_rect(&f, &wa))
}

// ------------------------------------------------------------------ overlays

fn end_drag_visuals() {
    hide_preview();
    close_bar();
    hide_handle();
    hide_follower();
    unhide_real();
}

/// Overlay state for tests: 1 bar, 2 preview, 4 handle, 8 follower thumbnail,
/// 16 real window hidden, 32 Snap Assist, 64 bar fully slid in; groups << 8.
fn state_flags() -> isize {
    let vis = |h: HWND| h != 0 && unsafe { IsWindowVisible(h) } != 0;
    let mut f = 0isize;
    let bar = BAR.with(|b| b.get());
    if vis(bar) {
        f |= 1;
        if window_rect(bar).bottom == BAR_AT.with(|b| b.get()).bottom && unsafe { SendMessageW(bar, WM_APP + 1, 0, 0) } == 0 {
            f |= 64;
        }
    }
    if vis(PREVIEW.with(|p| p.get())) {
        f |= 2;
    }
    if vis(HANDLE_WND.with(|p| p.get())) {
        f |= 4;
    }
    if vis(FOLLOW.with(|p| p.get())) {
        f |= 8;
    }
    if HIDDEN.with(|p| p.get()) != 0 {
        f |= 16;
    }
    if ASSIST.with(|p| p.get()) != 0 {
        f |= 32;
    }
    f | (GROUPS.with(|g| g.borrow().len()) as isize) << 8
}

fn show_preview(r: &RECT, dpi: u32, below: HWND) {
    let mut h = PREVIEW.with(|p| p.get());
    if h != 0 && unsafe { IsWindowVisible(h) } == 0 {
        // a new one for each drag: the theme or the transparency setting may have changed
        unsafe { DestroyWindow(h) };
        PREVIEW.with(|p| p.set(0));
        h = 0;
    }
    if h == 0 {
        h = create_window(
            Preview { buf: Default::default(), dpi, acrylic: false },
            "BS_SnapPreview",
            "",
            WS_POPUP,
            WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            0,
            0,
            0,
            0,
            0,
        );
        if h == 0 {
            return;
        }
        PREVIEW.with(|p| p.set(h));
    }
    let visible = unsafe { IsWindowVisible(h) } != 0;
    if visible && PREVIEW_AT.with(|p| p.get()) == *r {
        return;
    }
    PREVIEW_AT.with(|p| p.set(*r));
    let (w, hh) = (gfx::width(r), gfx::height(r));
    unsafe {
        SendMessageW(h, WM_BAR_HOT, dpi as usize, 0);
        SetWindowRgn(h, CreateRoundRectRgn(0, 0, w + 1, hh + 1, sc(16, dpi), sc(16, dpi)), 1);
        // Right below the dragged window, like Windows' own preview.
        let after = if below != 0 && IsWindowVisible(below) != 0 && HIDDEN.with(|x| x.get()) != below { below } else { HWND_TOPMOST };
        SetWindowPos(h, after, r.left, r.top, w, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    invalidate(h);
}

fn hide_preview() {
    let h = PREVIEW.with(|p| p.get());
    if h != 0 {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}

fn preview_tint(dark: bool) -> (COLORREF, u8) {
    if dark {
        (gfx::rgb(70, 72, 78), 0x88)
    } else {
        (gfx::rgb(225, 228, 233), 0x88)
    }
}

struct Preview {
    buf: ABuf,
    dpi: u32,
    acrylic: bool,
}
impl Wnd for Preview {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                let (c, a) = preview_tint(gfx::theme().dark);
                self.acrylic = set_acrylic(hwnd, c, a);
                if !self.acrylic {
                    // no blur here: a plain see-through panel
                    unsafe {
                        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) | WS_EX_LAYERED as isize);
                        SetLayeredWindowAttributes(hwnd, 0, 0x80, 2 /*LWA_ALPHA*/);
                    }
                }
                None
            }
            WM_PAINT => {
                let (dpi, acrylic) = (self.dpi, self.acrylic);
                paint_keyed(hwnd, &mut self.buf, acrylic, |dc, r| {
                    let t = gfx::theme();
                    if !acrylic {
                        gfx::fill(dc, &r, if t.dark { gfx::rgb(105, 109, 118) } else { gfx::rgb(225, 228, 233) });
                    }
                    let edge = if t.dark { gfx::rgb(150, 152, 158) } else { gfx::rgb(170, 172, 178) };
                    let b = sc(1, dpi).max(1);
                    for i in 0..b {
                        gfx::round_frame(dc, &gfx::rc(i, i, r.right - i, r.bottom - i), sc(8, dpi), if acrylic { edge } else { gfx::rgb(250, 250, 250) });
                    }
                });
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST => Some(HTTRANSPARENT),
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_BAR_HOT => {
                self.dpi = wp as u32;
                Some(0)
            }
            WM_DESTROY => {
                PREVIEW.with(|p| {
                    if p.get() == hwnd {
                        p.set(0)
                    }
                });
                Some(0)
            }
            _ => None,
        }
    }
}

// ---- the handle at the top centre while dragging

struct Handle {
    bb: gfx::BackBuf,
}
impl Wnd for Handle {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                gfx::paint(hwnd, &mut self.bb, |dc, r| {
                    let t = gfx::theme();
                    gfx::fill(dc, &r, if t.dark { gfx::rgb(236, 236, 236) } else { gfx::rgb(70, 70, 70) });
                });
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST => Some(HTTRANSPARENT),
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_DESTROY => {
                HANDLE_WND.with(|p| {
                    if p.get() == hwnd {
                        p.set(0)
                    }
                });
                Some(0)
            }
            _ => None,
        }
    }
}

fn show_handle(mon: &RECT, dpi: u32) {
    let r = handle_rect(mon, dpi);
    let (w, h) = (gfx::width(&r), gfx::height(&r));
    let mut hw = HANDLE_WND.with(|p| p.get());
    if hw == 0 {
        hw = create_window(Handle { bb: Default::default() }, "BS_SnapHandle", "", WS_POPUP, WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, 0, 0, 0);
        if hw == 0 {
            return;
        }
        HANDLE_WND.with(|p| p.set(hw));
    }
    if unsafe { IsWindowVisible(hw) } != 0 && window_rect(hw) == r {
        return;
    }
    unsafe {
        // A pill hanging from the top edge: rounded at the bottom.
        SetWindowRgn(hw, CreateRoundRectRgn(0, -h, w + 1, h + 1, h * 2, h * 2), 1);
        SetWindowPos(hw, HWND_TOPMOST, r.left, r.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

fn hide_handle() {
    let h = HANDLE_WND.with(|p| p.get());
    if h != 0 {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}

// ---- the dragged window as a thumbnail at the cursor

/// A snapshot of the dragged window (PrintWindow, taken before the window is
/// hidden: a DWM thumbnail would go blank with it), drawn scaled.
struct Follow {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    /// Visible frame inside the captured window rect.
    crop: RECT,
    bb: gfx::BackBuf,
}
impl Follow {
    fn capture(&mut self, src: HWND) {
        let wr = window_rect(src);
        let fr = frame_rect(src);
        let (w, h) = (gfx::width(&wr), gfx::height(&wr));
        if w <= 0 || h <= 0 {
            return;
        }
        unsafe {
            let sdc = GetDC(0);
            self.dc = CreateCompatibleDC(sdc);
            self.bmp = CreateCompatibleBitmap(sdc, w, h);
            ReleaseDC(0, sdc);
            if self.dc == 0 || self.bmp == 0 {
                return;
            }
            self.old = SelectObject(self.dc, self.bmp);
            if PrintWindow(src, self.dc, PW_RENDERFULLCONTENT) == 0 {
                gfx::fill(self.dc, &gfx::rc(0, 0, w, h), gfx::rgb(60, 60, 60));
            }
        }
        let c = invisible_border(&wr, &fr);
        self.crop = gfx::rc(c.0, c.1, w - c.2, h - c.3);
    }
}
impl Drop for Follow {
    fn drop(&mut self) {
        unsafe {
            if self.bmp != 0 {
                SelectObject(self.dc, self.old);
                DeleteObject(self.bmp);
            }
            if self.dc != 0 {
                DeleteDC(self.dc);
            }
        }
    }
}
impl Wnd for Follow {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_FOLLOW_SRC => {
                self.capture(lp as HWND);
                invalidate(hwnd);
                Some(0)
            }
            WM_PAINT => {
                let (sdc, crop) = (self.dc, self.crop);
                gfx::paint(hwnd, &mut self.bb, |dc, r| {
                    let t = gfx::theme();
                    gfx::fill(dc, &r, if t.dark { gfx::rgb(40, 40, 40) } else { gfx::rgb(230, 230, 230) });
                    if sdc != 0 && gfx::width(&crop) > 0 {
                        unsafe {
                            SetStretchBltMode(dc, HALFTONE);
                            StretchBlt(dc, 0, 0, r.right, r.bottom, sdc, crop.left, crop.top, gfx::width(&crop), gfx::height(&crop), SRCCOPY);
                        }
                    }
                });
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST => Some(HTTRANSPARENT),
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_DESTROY => {
                FOLLOW.with(|p| {
                    if p.get() == hwnd {
                        p.set(0)
                    }
                });
                Some(0)
            }
            _ => None,
        }
    }
}

fn show_follower(src: HWND, p: POINT, dpi: u32) {
    let mut h = FOLLOW.with(|f| f.get());
    if h == 0 {
        h = create_window(Follow { dc: 0, bmp: 0, old: 0, crop: RECT::default(), bb: Default::default() }, "BS_SnapFollow", "", WS_POPUP, WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, 0, 0, 0);
        if h == 0 {
            return;
        }
        FOLLOW.with(|f| f.set(h));
        let fr = frame_rect(src);
        FOLLOW_SZ.with(|s| s.set((gfx::width(&fr), gfx::height(&fr))));
        unsafe { SendMessageW(h, WM_FOLLOW_SRC, 0, src) };
    }
    let (sw, sh) = FOLLOW_SZ.with(|s| s.get());
    let r = follower_rect(p, sw, sh, sc(220, dpi), sc(14, dpi));
    let (w, hh) = (gfx::width(&r), gfx::height(&r));
    let old = window_rect(h);
    unsafe {
        if gfx::width(&old) != w || gfx::height(&old) != hh {
            SetWindowRgn(h, CreateRoundRectRgn(0, 0, w + 1, hh + 1, sc(10, dpi), sc(10, dpi)), 1);
        }
        SetWindowPos(h, HWND_TOPMOST, r.left, r.top, w, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

fn hide_follower() {
    let h = FOLLOW.with(|f| f.replace(0));
    if h != 0 {
        unsafe { DestroyWindow(h) };
    }
}

/// Hide the real window while its snapshot follows the cursor: an empty window
/// region (works across processes, changes no window style).
/// Windows that already have a region of their own are left visible.
fn hide_real(h: HWND) {
    if HIDDEN.with(|x| x.get()) == h {
        return;
    }
    unhide_real();
    unsafe {
        let tmp = CreateRectRgn(0, 0, 0, 0);
        let has = GetWindowRgn(h, tmp) != 0;
        DeleteObject(tmp);
        if has {
            return;
        }
        SetPropW(h, wz(PROP_HIDDEN).as_ptr(), 1);
        if SetWindowRgn(h, CreateRectRgn(0, 0, 0, 0), 1) == 0 {
            RemovePropW(h, wz(PROP_HIDDEN).as_ptr());
            return;
        }
    }
    HIDDEN.with(|x| x.set(h));
}

fn unhide_real() {
    let h = HIDDEN.with(|x| x.replace(0));
    if h != 0 {
        unsafe {
            SetWindowRgn(h, 0, 1);
            RemovePropW(h, wz(PROP_HIDDEN).as_ptr());
        }
    }
}

unsafe extern "system" fn enum_hidden(h: HWND, _lp: LPARAM) -> BOOL {
    if GetPropW(h, wz(PROP_HIDDEN).as_ptr()) != 0 {
        SetWindowRgn(h, 0, 1);
        RemovePropW(h, wz(PROP_HIDDEN).as_ptr());
        debug!("snap: gave back window {:#x} hidden by an earlier run", h);
    }
    1
}

/// A previous run that died while a window was hidden: show it again.
fn recover_hidden() {
    unsafe { EnumWindows(enum_hidden, 0) };
}

// ------------------------------------------------------------------ the layouts bar

struct Bar {
    /// Win+Z picker for this window; None while dragging (display only).
    picker: Option<HWND>,
    dpi: u32,
    hot: Option<(usize, usize)>,
    groups: Vec<BarGroup>,
    /// Space above the bar inside the window (the bar slides down through it).
    inset: i32,
    /// Slide start (0: no animation) and current offset.
    t0: u64,
    off: i32,
    acrylic: bool,
    buf: ABuf,
}

fn bar_tint(dark: bool) -> (COLORREF, u8) {
    if dark {
        (gfx::rgb(36, 38, 44), 0xC8)
    } else {
        (gfx::rgb(240, 242, 246), 0xC8)
    }
}

fn show_drag_bar(mon: &RECT, r: &RECT, dpi: u32, groups: Vec<BarGroup>, hot: Option<(usize, usize)>) {
    if BAR.with(|b| b.get()) != 0 && BAR_AT.with(|b| b.get()) != *r {
        close_bar();
    }
    let mut h = BAR.with(|b| b.get());
    if h == 0 {
        let win = gfx::rc(r.left, mon.top, r.right, r.bottom);
        h = create_bar(&win, r.top - mon.top, dpi, None, groups, true);
        if h == 0 {
            return;
        }
        BAR_AT.with(|b| b.set(*r));
        unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
    }
    unsafe { SendMessageW(h, WM_BAR_HOT, encode(hot), 0) };
}

fn create_bar(win: &RECT, inset: i32, dpi: u32, picker: Option<HWND>, groups: Vec<BarGroup>, animate: bool) -> HWND {
    let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    if picker.is_none() {
        ex |= WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
    }
    let (w, hh) = (gfx::width(win), gfx::height(win));
    let st = Bar { picker, dpi, hot: None, groups, inset, t0: if animate { now_ms().max(1) } else { 0 }, off: if animate { -(hh) } else { 0 }, acrylic: false, buf: Default::default() };
    let h = create_window(st, "BS_SnapBar", tr!("Snap layouts"), WS_POPUP, ex, win.left, win.top, w, hh, 0);
    if h != 0 {
        BAR.with(|b| b.set(h));
        if animate {
            unsafe { SetTimer(h, T_ANIM, 10, std::ptr::null()) };
        }
    }
    h
}

fn close_bar() {
    let h = BAR.with(|b| b.replace(0));
    if h != 0 {
        unsafe { DestroyWindow(h) };
    }
}

/// Win+Z: the layouts picker for a window.
pub fn show_picker(target: HWND) {
    close_bar();
    if !movable(target) {
        return;
    }
    let frame = frame_rect(target);
    let m = unsafe { MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST) };
    let dpi = taskbar::monitor_dpi(m);
    let r = picker_rect(&frame, &snap_area(m), dpi);
    let h = create_bar(&r, 0, dpi, Some(target), Vec::new(), false);
    if h != 0 {
        BAR_AT.with(|b| b.set(r));
        unsafe { ShowWindow(h, SW_SHOW) };
        force_foreground(h);
    }
}

impl Bar {
    fn bar_h(&self, hwnd: HWND) -> i32 {
        client_rect(hwnd).bottom - self.inset
    }
    /// The bar's visual rect in client coordinates.
    fn visual(&self, hwnd: HWND) -> RECT {
        let r = client_rect(hwnd);
        gfx::rc(0, self.inset + self.off, r.right, self.inset + self.off + self.bar_h(hwnd))
    }
    fn update_region(&self, hwnd: HWND) {
        let v = self.visual(hwnd);
        let rad = sc(16, self.dpi);
        unsafe { SetWindowRgn(hwnd, CreateRoundRectRgn(v.left, v.top, v.right + 1, v.bottom + 1, rad, rad), 1) };
    }
    fn slots(&self) -> Vec<usize> {
        slot_layouts(&self.groups.iter().map(|g| g.layout).collect::<Vec<_>>())
    }
    fn draw(&self, dc: HDC, v: &RECT) {
        let t = gfx::theme();
        let s = |x| sc(x, self.dpi);
        if !self.acrylic {
            gfx::fill(dc, v, t.flyout);
        }
        let edge = if t.dark { gfx::rgb(78, 80, 88) } else { gfx::rgb(205, 207, 212) };
        gfx::round_frame(dc, &gfx::rc(v.left, v.top, v.right - 1, v.bottom - 1), s(8), edge);
        let (tile, tile_edge, dim) = if t.dark {
            (gfx::rgb(66, 69, 77), gfx::rgb(108, 111, 120), gfx::rgb(54, 56, 63))
        } else {
            (gfx::rgb(252, 252, 253), gfx::rgb(186, 188, 194), gfx::rgb(232, 233, 236))
        };
        let gap = s(2).max(1);
        let slots = self.slots();
        let ng = self.groups.len();
        for (i, th) in bar_slots(v, self.dpi, ng).iter().enumerate() {
            let l = slots[i];
            let in_hot = self.hot.is_some_and(|(hs, _)| hs == i);
            for (z, &f) in LAYOUTS[l].iter().enumerate() {
                let zr = zone_rect(th, f);
                let zr = gfx::rc(zr.left + gap, zr.top + gap, zr.right - gap, zr.bottom - gap);
                let hot = self.hot == Some((i, z));
                let c = if hot {
                    t.accent
                } else if in_hot {
                    dim
                } else {
                    tile
                };
                gfx::round_fill(dc, &zr, s(4), c);
                gfx::round_frame(dc, &zr, s(4), if hot { t.accent } else { tile_edge });
                if i < ng {
                    if let Some(&(_, icon)) = self.groups[i].icons.iter().find(|e| e.0 == z) {
                        let sz = s(20).min(gfx::height(&zr) - s(4)).min(gfx::width(&zr) - s(4)).max(8);
                        if icon != 0 {
                            crate::thumbs::draw_hicon(dc, icon, (zr.left + zr.right - sz) / 2, (zr.top + zr.bottom - sz) / 2, sz);
                        }
                    }
                }
            }
        }
    }
}

impl Wnd for Bar {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                let (c, a) = bar_tint(gfx::theme().dark);
                self.acrylic = set_acrylic(hwnd, c, a);
                self.update_region(hwnd);
                None
            }
            // Test query: still sliding?
            m if m == WM_APP + 1 => Some((self.off != 0) as LRESULT),
            WM_TIMER if wp == T_ANIM => {
                let h = client_rect(hwnd).bottom;
                self.off = slide_offset(now_ms().saturating_sub(self.t0), SLIDE_MS, h);
                if self.off == 0 {
                    unsafe { KillTimer(hwnd, T_ANIM) };
                }
                self.update_region(hwnd);
                invalidate(hwnd);
                Some(0)
            }
            WM_PAINT => {
                let mut buf = std::mem::take(&mut self.buf);
                let v = self.visual(hwnd);
                paint_keyed(hwnd, &mut buf, self.acrylic, |dc, _| self.draw(dc, &v));
                self.buf = buf;
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST if self.picker.is_none() => Some(HTTRANSPARENT),
            WM_MOUSEACTIVATE if self.picker.is_none() => Some(MA_NOACTIVATE),
            WM_BAR_HOT => {
                let h = decode(wp);
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let h = bar_hit(&self.visual(hwnd), self.dpi, &self.slots(), POINT { x: x_of(lp), y: y_of(lp) });
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if self.hot.is_some() {
                    self.hot = None;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                let hit = bar_hit(&self.visual(hwnd), self.dpi, &self.slots(), POINT { x: x_of(lp), y: y_of(lp) });
                if let (Some(target), Some((l, z))) = (self.picker, hit) {
                    unsafe { PostMessageW(ctl(), WM_SNAP_ZONE, l * 16 + z, target) };
                }
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_ACTIVATE => {
                if self.picker.is_some() && loword(wp) == 0 {
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
                None
            }
            WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_CLOSE => {
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_DESTROY => {
                BAR.with(|b| {
                    if b.get() == hwnd {
                        b.set(0)
                    }
                });
                Some(0)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ Snap Assist

struct Tile {
    hwnd: HWND,
    title: String,
    icon: HICON,
    thumb: isize,
    rect: RECT,
    shot: RECT,
}

struct Assist {
    layout: usize,
    wa: RECT,
    zone: usize,
    /// Zones already filled in this snap: (zone, window).
    filled: Vec<(usize, HWND)>,
    tiles: Vec<Tile>,
    hot: Option<usize>,
    dpi: u32,
    fonts: Fonts,
    acrylic: bool,
    buf: ABuf,
}

struct AssistPick {
    layout: usize,
    wa: RECT,
    zone: usize,
    filled: Vec<(usize, HWND)>,
    hwnd: HWND,
}

unsafe extern "system" fn enum_z(h: HWND, lp: LPARAM) -> BOOL {
    let v = &mut *(lp as *mut Vec<HWND>);
    if taskbar::is_task_window(h) {
        v.push(h);
    }
    1
}

/// Task windows, top of the z-order first.
fn windows_by_z() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(enum_z, &mut v as *mut _ as isize) };
    v
}

/// After a snap into layout `l` on the work area `wa`: remember the snap group
/// and offer the other windows for the first empty zone.
fn assist(l: usize, wa: RECT, filled: Vec<(usize, HWND)>) {
    close_assist();
    let mid = POINT { x: (wa.left + wa.right) / 2, y: (wa.top + wa.bottom) / 2 };
    let dpi = taskbar::monitor_dpi(unsafe { MonitorFromPoint(mid, MONITOR_DEFAULTTONEAREST) });
    let tol = sc(12, dpi);
    let zones: Vec<RECT> = LAYOUTS[l].iter().map(|&f| zone_rect(&wa, f)).collect();
    let wins: Vec<HWND> = windows_by_z().into_iter().filter(|h| !filled.iter().any(|f| f.1 == *h)).collect();
    let in_zone = |h: HWND| -> Option<usize> {
        if unsafe { IsIconic(h) } != 0 {
            return None;
        }
        let fr = frame_rect(h);
        zones.iter().position(|z| near(&fr, z, tol))
    };
    // Windows already in the other zones belong to the group too.
    let mut group = filled.clone();
    for &h in &wins {
        if let Some(z) = in_zone(h) {
            if !group.iter().any(|g| g.0 == z) && snappable(h) {
                group.push((z, h));
            }
        }
    }
    GROUPS.with(|g| record_group(&mut g.borrow_mut(), Group { layout: l, wins: group.clone() }));
    if !config::get().snap_assist {
        return;
    }
    let occupied: Vec<usize> = group.iter().map(|f| f.0).collect();
    let Some(zone) = (0..zones.len()).find(|z| !occupied.contains(z)) else { return };
    let cands: Vec<HWND> = wins.into_iter().filter(|&h| movable(h) && in_zone(h).is_none()).collect();
    if cands.len() < MIN_ASSIST_CANDIDATES {
        return;
    }
    let tiles: Vec<Tile> = cands.iter().map(|&h| Tile { hwnd: h, title: window_text(h), icon: icon_of(h), thumb: 0, rect: RECT::default(), shot: RECT::default() }).collect();
    let zr = gfx::inflate(&zones[zone], -sc(6, dpi), -sc(6, dpi));
    let st = Assist { layout: l, wa, zone, filled: group, tiles, hot: None, dpi, fonts: Fonts::new(dpi), acrylic: false, buf: Default::default() };
    let (w, h) = (gfx::width(&zr), gfx::height(&zr));
    let hwnd = create_window(st, "BS_SnapAssist", tr!("Snap assist"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, zr.left, zr.top, w, h, 0);
    if hwnd == 0 {
        return;
    }
    ASSIST.with(|a| a.set(hwnd));
    unsafe {
        SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, dpi), sc(16, dpi)), 0);
        PostMessageW(hwnd, WM_APP + 1, 0, 0); // lay out the tiles once created
        ShowWindow(hwnd, SW_SHOW);
    }
    force_foreground(hwnd);
}

fn close_assist() {
    let h = ASSIST.with(|a| a.replace(0));
    if h != 0 {
        unsafe { DestroyWindow(h) };
    }
}

impl Assist {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn layout_tiles(&mut self, hwnd: HWND) {
        let r = client_rect(hwnd);
        let pad = self.s(16);
        let head = self.s(36);
        let gap = self.s(12);
        let title_h = self.s(32);
        let area = gfx::rc(r.left + pad, r.top + head, r.right - pad, r.bottom - pad);
        let (cols, tw, th) = assist_grid(self.tiles.len(), gfx::width(&area), gfx::height(&area), gap, self.s(300), title_h);
        let rows = self.tiles.len().div_ceil(cols) as i32;
        let used_w = cols as i32 * tw + (cols as i32 - 1) * gap;
        let used_h = rows * th + (rows - 1) * gap;
        let x0 = area.left + (gfx::width(&area) - used_w).max(0) / 2;
        let y0 = area.top + (gfx::height(&area) - used_h).max(0) / 2;
        let s4 = self.s(4);
        for (i, t) in self.tiles.iter_mut().enumerate() {
            let (row, col) = ((i / cols) as i32, (i % cols) as i32);
            t.rect = gfx::rcw(x0 + col * (tw + gap), y0 + row * (th + gap), tw, th);
            let shot_area = gfx::rc(t.rect.left + s4 * 2, t.rect.top + title_h, t.rect.right - s4 * 2, t.rect.bottom - s4 * 2);
            t.shot = shot_area;
            unsafe {
                if t.thumb == 0 {
                    t.thumb = crate::preview::picture_of(hwnd, t.hwnd).map_or(0, |p| p.0);
                }
                if t.thumb != 0 {
                    let mut sz = SIZE::default();
                    DwmQueryThumbnailSourceSize(t.thumb, &mut sz);
                    t.shot = fit_aspect(&shot_area, sz.cx, sz.cy);
                    let p = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                        rcDestination: t.shot,
                        rcSource: RECT::default(),
                        opacity: 255,
                        fVisible: 1,
                        fSourceClientAreaOnly: 0,
                    };
                    DwmUpdateThumbnailProperties(t.thumb, &p);
                }
            }
        }
        invalidate(hwnd);
    }
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.tiles.iter().position(|t| gfx::hit(&t.rect, x, y))
    }
    fn draw(&self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        if !self.acrylic {
            let bg = if t.dark { gfx::rgb(28, 28, 28) } else { gfx::rgb(238, 238, 238) };
            gfx::fill(dc, r, bg);
        }
        let edge = if t.dark { gfx::rgb(90, 92, 100) } else { gfx::rgb(200, 202, 208) };
        gfx::round_frame(dc, &gfx::rc(0, 0, r.right - 1, r.bottom - 1), self.s(8), edge);
        let head = gfx::rc(self.s(16), self.s(8), r.right - self.s(16), self.s(36));
        gfx::label(dc, tr!("Choose a window for this area"), &head, t.text, self.fonts.ui);
        let tile_bg = if t.dark { gfx::rgb(44, 44, 48) } else { gfx::rgb(252, 252, 252) };
        for (i, tl) in self.tiles.iter().enumerate() {
            let hov = self.hot == Some(i);
            gfx::round_fill(dc, &tl.rect, self.s(6), if hov { t.hover } else { tile_bg });
            if hov {
                gfx::round_frame(dc, &tl.rect, self.s(6), t.accent);
            }
            let ip = self.s(16);
            let tx = tl.rect.left + self.s(10);
            let ty = tl.rect.top + self.s(8);
            if tl.icon != 0 {
                crate::thumbs::draw_hicon(dc, tl.icon, tx, ty, ip);
            }
            gfx::label(dc, &tl.title, &gfx::rc(tx + ip + self.s(8), ty - self.s(2), tl.rect.right - self.s(10), ty + ip + self.s(2)), t.text, self.fonts.ui);
            if tl.thumb == 0 {
                // No picture of it: a big icon instead.
                let big = self.s(48);
                let c = gfx::rcw((tl.shot.left + tl.shot.right - big) / 2, (tl.shot.top + tl.shot.bottom - big) / 2, big, big);
                if tl.icon != 0 {
                    crate::thumbs::draw_hicon(dc, tl.icon, c.left, c.top, big);
                }
            }
        }
    }
}

impl Wnd for Assist {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                let (c, a) = bar_tint(gfx::theme().dark);
                self.acrylic = set_acrylic(hwnd, c, a);
                None
            }
            m if m == WM_APP + 1 => {
                self.layout_tiles(hwnd);
                Some(0)
            }
            WM_PAINT => {
                let mut buf = std::mem::take(&mut self.buf);
                paint_keyed(hwnd, &mut buf, self.acrylic, |dc, r| self.draw(dc, &r));
                self.buf = buf;
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let h = self.hit(x_of(lp), y_of(lp));
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                if let Some(i) = self.hit(x_of(lp), y_of(lp)) {
                    let pick = AssistPick { layout: self.layout, wa: self.wa, zone: self.zone, filled: self.filled.clone(), hwnd: self.tiles[i].hwnd };
                    post_box(ctl(), WM_ASSIST_PICK, 0, pick);
                }
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_RBUTTONUP => {
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_ACTIVATE => {
                if loword(wp) == 0 {
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
                None
            }
            WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_CLOSE => {
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_DESTROY => {
                for t in &mut self.tiles {
                    if t.thumb != 0 {
                        unsafe { DwmUnregisterThumbnail(t.thumb) };
                        t.thumb = 0;
                    }
                }
                ASSIST.with(|a| {
                    if a.get() == hwnd {
                        a.set(0)
                    }
                });
                Some(0)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ controller

struct Ctl;
impl Wnd for Ctl {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_TIMER if wp == T_POLL => {
                if DRAG.with(|d| d.borrow().is_none()) {
                    unsafe { KillTimer(hwnd, T_POLL) };
                } else {
                    drag_tick(cursor_pos());
                }
                Some(0)
            }
            WM_TIMER if wp == T_DBL => {
                dbl_pending();
                Some(0)
            }
            WM_TIMER if wp == T_VERIFY => {
                verify_snap();
                Some(0)
            }
            WM_TIMER if wp == T_PRESS => {
                press_tick();
                Some(0)
            }
            WM_SNAP_PRESS => {
                press(POINT { x: x_of(lp), y: y_of(lp) });
                Some(0)
            }
            WM_SNAP_EV_START => {
                drag_start(lp as HWND, false);
                Some(0)
            }
            WM_SNAP_EV_END => {
                if DRAG.with(|d| d.borrow().as_ref().is_some_and(|d| d.hwnd == lp as HWND && !d.sim)) {
                    drag_end();
                }
                Some(0)
            }
            WM_SNAP_DBL => {
                dbl_click(POINT { x: x_of(lp), y: y_of(lp) }, false);
                Some(0)
            }
            WM_SNAP_SIM_START => {
                drag_start(lp as HWND, true);
                Some(DRAG.with(|d| d.borrow().is_some()) as LRESULT)
            }
            WM_SNAP_SIM_MOVE => {
                drag_tick(POINT { x: x_of(wp as isize), y: y_of(wp as isize) });
                Some(with_drag(|d| d.target.map_or(-1, |t| t.code())).unwrap_or(-1))
            }
            WM_SNAP_SIM_END => {
                drag_end();
                Some(0)
            }
            WM_SNAP_SIM_DBL => Some(dbl_click(POINT { x: x_of(wp as isize), y: y_of(wp as isize) }, true) as LRESULT),
            WM_SNAP_SIM_STATE => Some(state_flags()),
            WM_SNAP_ZONE => {
                snap_into(lp as HWND, wp / 16, wp % 16);
                Some(0)
            }
            WM_SNAP_PICKER => {
                show_picker(lp as HWND);
                Some(0)
            }
            WM_ASSIST_PICK => {
                let p = unsafe { take_box::<AssistPick>(lp) };
                close_assist();
                if movable(p.hwnd) {
                    snap_place(p.hwnd, &zone_rect(&p.wa, LAYOUTS[p.layout][p.zone]));
                    unsafe { SetForegroundWindow(p.hwnd) };
                    let mut filled = p.filled;
                    filled.push((p.zone, p.hwnd));
                    assist(p.layout, p.wa, filled);
                }
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
        RECT { left: l, top: t, right: rr, bottom: b }
    }
    fn pt(x: i32, y: i32) -> POINT {
        POINT { x, y }
    }

    #[test]
    fn layouts_tile_the_work_area() {
        // Work area of a 1920x1080 monitor with a 48 px taskbar at the bottom.
        let wa = r(0, 0, 1920, 1032);
        for (i, l) in LAYOUTS.iter().enumerate() {
            let area: i64 = l
                .iter()
                .map(|&f| {
                    let z = zone_rect(&wa, f);
                    (gfx::width(&z) as i64) * (gfx::height(&z) as i64)
                })
                .sum();
            assert_eq!(area, 1920 * 1032, "layout {i} must cover the work area exactly");
            for a in 0..l.len() {
                for b in a + 1..l.len() {
                    assert!(!gfx::intersects(&zone_rect(&wa, l[a]), &zone_rect(&wa, l[b])), "layout {i} zones {a}/{b} overlap");
                }
            }
        }
        assert_eq!(zone_rect(&wa, LAYOUTS[0][1]), r(960, 0, 1920, 1032));
        assert_eq!(zone_rect(&wa, LAYOUTS[1][0]), r(0, 0, 1280, 1032));
        assert_eq!(zone_rect(&wa, LAYOUTS[2][2]), r(960, 516, 1920, 1032));
        assert_eq!(zone_rect(&wa, LAYOUTS[3][3]), r(960, 516, 1920, 1032));
        assert_eq!(zone_rect(&wa, LAYOUTS[5][1]), r(480, 0, 1440, 1032));
        // The user's primary: 3440x1440 with a 48 px taskbar on the right.
        let wa = r(0, 0, 3392, 1440);
        assert_eq!(zone_rect(&wa, LAYOUTS[0][0]), r(0, 0, 1696, 1440));
        assert_eq!(zone_rect(&wa, LAYOUTS[4][2]), r(2261, 0, 3392, 1440));
        // Offset work areas (monitor above the primary at negative coordinates).
        let wa2 = r(-752, -1440, 1808, 0);
        assert_eq!(zone_rect(&wa2, LAYOUTS[4][1]), r(-752 + 853, -1440, -752 + 1706, 0));
        assert_eq!(zone_rect(&wa2, LAYOUTS[3][2]), r(-752, -720, 528, 0));
    }

    #[test]
    fn edges_and_corners() {
        let mon = r(0, 0, 1920, 1080);
        let e = |x, y| edge_at(pt(x, y), &mon, 3, 40);
        assert_eq!(e(0, 500), Some(Edge::Left));
        assert_eq!(e(2, 500), Some(Edge::Left));
        assert_eq!(e(3, 500), None);
        assert_eq!(e(1919, 500), Some(Edge::Right));
        assert_eq!(e(900, 0), Some(Edge::Top));
        assert_eq!(e(0, 10), Some(Edge::TopLeft));
        assert_eq!(e(30, 0), Some(Edge::TopLeft));
        assert_eq!(e(1919, 39), Some(Edge::TopRight));
        assert_eq!(e(1919, 40), Some(Edge::Right));
        assert_eq!(e(1919, 1079), Some(Edge::BottomRight));
        assert_eq!(e(1900, 1079), Some(Edge::BottomRight));
        assert_eq!(e(0, 1060), Some(Edge::BottomLeft));
        assert_eq!(e(900, 1079), None); // bottom edge alone does nothing
        assert_eq!(e(900, 500), None);
        assert_eq!(e(5, 500), None);
        assert_eq!(e(-5, 500), None); // other monitor
        // A monitor at negative coordinates.
        let m2 = r(-1920, -200, 0, 880);
        assert_eq!(edge_at(pt(-1, 300), &m2, 3, 40), Some(Edge::Right));
        assert_eq!(edge_at(pt(-1000, -200), &m2, 3, 40), Some(Edge::Top));
        assert_eq!(edge_zone(Edge::Top).1, None);
        assert_eq!(edge_zone(Edge::Right), (Frac(6, 0, 12, 12), Some((0, 1))));
        assert_eq!(edge_zone(Edge::BottomLeft).1, Some((3, 2)));
        assert_eq!(edge_zone(Edge::TopRight).0, Frac(6, 0, 12, 6));
    }

    /// The user's monitors: the primary with two monitors above it.
    fn user_mons() -> Vec<RECT> {
        vec![r(0, 0, 3440, 1440), r(-752, -1440, 1808, 0), r(1808, -1080, 3728, 0)]
    }

    /// Drive `track_point` along a path like the shell's timer would and return
    /// the snap edge seen at every sample.
    fn run_path(mons: &[RECT], path: &[(i32, i32, u64)]) -> Vec<Option<Edge>> {
        let mut prev = None;
        let mut hold = None;
        path.iter()
            .map(|&(x, y, t)| {
                let p = pt(x, y);
                let (h, eff, mon) = track_point(mons, prev, p, hold, 40, t);
                hold = h;
                prev = Some(p);
                mon.and_then(|m| edge_at(eff, &m, 3, 40))
            })
            .collect()
    }

    #[test]
    fn shared_top_edge_is_held() {
        let mons = user_mons();
        // Dragging up at ~2400 px/s sampled every 15 ms: 36 px per sample. The
        // samples jump over the 3 px edge band from y=12 to y=-24: without the
        // hold the top edge is never seen (that was the bug).
        let path: Vec<(i32, i32, u64)> = (0..14).map(|i| (1700, 408 - 36 * i, 15 * i as u64)).collect();
        let naive: Vec<Option<Edge>> = path.iter().map(|&(x, y, _)| mons.iter().find(|m| inside(m, pt(x, y))).and_then(|m| edge_at(pt(x, y), m, 3, 40))).collect();
        assert!(naive.iter().all(|e| e.is_none()), "{naive:?}");
        let seen = run_path(&mons, &path);
        // y = -24 is in the upper monitor, 24 px past the primary's top: held as Top.
        assert_eq!(seen[11], None); // y = 12: inside, no edge yet
        let idx = path.iter().position(|p| p.1 == -24).unwrap();
        assert_eq!(seen[idx], Some(Edge::Top));
        assert_eq!(seen[idx + 1], None); // y = -60: on its way to the upper monitor
        // Past the overshoot the hold is released and the window moves on.
        let far = run_path(&mons, &[(1700, 20, 0), (1700, -10, 15), (1700, -60, 30)]);
        assert_eq!(far, vec![None, Some(Edge::Top), None]);
        // Coming back down into the primary releases the hold.
        let back = run_path(&mons, &[(1700, 20, 0), (1700, -10, 15), (1700, 200, 30)]);
        assert_eq!(back, vec![None, Some(Edge::Top), None]);
        // Crossing near the primary's top left corner gives the quarter.
        let tl = run_path(&mons, &[(20, 30, 0), (20, -5, 15)]);
        assert_eq!(tl, vec![None, Some(Edge::TopLeft)]);
        // From the upper right monitor going up: a true edge, no hold needed.
        let up = run_path(&mons, &[(2500, -1000, 0), (2500, -1080, 15)]);
        assert_eq!(up, vec![None, Some(Edge::Top)]);
    }

    #[test]
    fn true_edges_of_the_primary() {
        let mons = user_mons();
        // x = 0 and x = 3439 are not shared: the cursor stops there.
        assert_eq!(run_path(&mons, &[(500, 700, 0), (0, 700, 15)]), vec![None, Some(Edge::Left)]);
        assert_eq!(run_path(&mons, &[(3000, 700, 0), (3439, 700, 15)]), vec![None, Some(Edge::Right)]);
        assert_eq!(run_path(&mons, &[(3000, 1300, 0), (3439, 1439, 15)]), vec![None, Some(Edge::BottomRight)]);
        assert_eq!(run_path(&mons, &[(300, 1300, 0), (0, 1439, 15)]), vec![None, Some(Edge::BottomLeft)]);
        assert_eq!(run_path(&mons, &[(3000, 100, 0), (3439, 2, 15)]), vec![None, Some(Edge::TopRight)]);
    }

    #[test]
    fn shared_side_edge_needs_a_dwell() {
        let mons = user_mons();
        // From the upper left monitor across x = 1808 into the upper right one.
        let quick = run_path(&mons, &[(1700, -500, 0), (1820, -500, 15), (1900, -500, 30)]);
        assert_eq!(quick, vec![None, None, None]);
        let dwell = run_path(&mons, &[(1700, -500, 0), (1820, -500, 15), (1822, -500, 150), (1821, -500, 15 + SIDE_DWELL_MS)]);
        assert_eq!(dwell, vec![None, None, None, Some(Edge::Right)]);
        // Leaving downwards out of the upper monitor is not a snap side.
        assert_eq!(run_path(&mons, &[(1000, -10, 0), (1000, 10, 15)]), vec![None, None]);
    }

    #[test]
    fn frame_compensation() {
        // Windows 11 window: 7 px invisible borders left/right/bottom, none on top.
        let wr = r(93, 100, 1107, 908);
        let frame = r(100, 100, 1100, 901);
        let b = invisible_border(&wr, &frame);
        assert_eq!(b, (7, 0, 7, 7));
        let target = r(0, 0, 960, 1032);
        let set = compensate(&target, b);
        assert_eq!(set, r(-7, 0, 967, 1039));
        // Applying the same border to the new rect gives back the target as the visible frame.
        assert_eq!(r(set.left + b.0, set.top + b.1, set.right - b.2, set.bottom - b.3), target);
        // Garbage frame bounds are clamped.
        assert_eq!(invisible_border(&wr, &r(0, 0, 5000, 5000)), (0, 0, 0, 0));
    }

    #[test]
    fn bar_geometry_and_hits() {
        let dpi = 96;
        let (w, h) = bar_size(dpi, 0);
        assert_eq!((w, h), (24 + 6 * 72 + 5 * 10, 24 + 48));
        let mon = r(0, 0, 1920, 1080);
        let bar = drag_bar_rect(&mon, dpi, 0);
        assert_eq!(gfx::width(&bar), w);
        assert_eq!((bar.left + bar.right) / 2, 960);
        assert_eq!(bar.top, 8);
        let sl = slot_layouts(&[]);
        let th = bar_slots(&bar, dpi, 0);
        assert_eq!(th.len(), LAYOUTS.len());
        // Left part of the first thumbnail = layout 0 zone 0; right part = zone 1.
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[0].left + 5, th[0].top + 5)), Some((0, 0)));
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[0].right - 5, th[0].bottom - 5)), Some((0, 1)));
        // Main + stacked: right top / right bottom.
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[2].right - 2, th[2].top + 2)), Some((2, 1)));
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[2].right - 2, th[2].bottom - 2)), Some((2, 2)));
        // Quarters: bottom right.
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[3].right - 2, th[3].bottom - 2)), Some((3, 3)));
        // Gaps between thumbnails and the padding hit nothing.
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[0].right + 2, th[0].top + 5)), None);
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(bar.left + 2, bar.top + 2)), None);
        for v in 0..LAYOUTS.len() + MAX_GROUPS {
            for z in 0..4 {
                assert_eq!(decode(encode(Some((v, z)))), Some((v, z)));
            }
        }
        assert_eq!(decode(0), None);
        // With two snap groups (main+stacked and halves) in front.
        let sl = slot_layouts(&[2, 0]);
        assert_eq!(sl.len(), 8);
        let (w2, _) = bar_size(dpi, 2);
        assert_eq!(w2, w + 2 * (72 + 10) + 14);
        let bar = drag_bar_rect(&mon, dpi, 2);
        let th = bar_slots(&bar, dpi, 2);
        assert_eq!(th[1].left - th[0].left, 82);
        assert_eq!(th[2].left - th[1].left, 82 + 14);
        assert_eq!(th.last().unwrap().right, bar.right - 12);
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[0].right - 2, th[0].bottom - 2)), Some((0, 2)));
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[1].left + 2, th[1].top + 2)), Some((1, 0)));
        // First layout after the groups is the halves again.
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[2].right - 2, th[2].top + 2)), Some((2, 1)));
        assert_eq!(sl[2], 0);
        // The separator between the groups and the layouts hits nothing.
        assert_eq!(bar_hit(&bar, dpi, &sl, pt(th[1].right + 12, th[1].top + 5)), None);
        // 150 % scale.
        let (w3, h3) = bar_size(144, 0);
        assert_eq!((w3, h3), (36 + 6 * 108 + 5 * 15, 36 + 72));
    }

    #[test]
    fn handle_and_slide() {
        let mon = r(0, 0, 3440, 1440);
        let hr = handle_rect(&mon, 96);
        assert_eq!(hr, r(1720 - 22, 0, 1720 + 22, 6));
        assert_eq!(slide_offset(0, 170, 80), -80);
        assert_eq!(slide_offset(170, 170, 80), 0);
        assert_eq!(slide_offset(1000, 170, 80), 0);
        let mut last = -81;
        for t in (0..=170).step_by(10) {
            let o = slide_offset(t, 170, 80);
            assert!(o >= last && o <= 0, "monotonic slide at {t}: {o}");
            last = o;
        }
        // Ease-out: more than half way after a third of the time.
        assert!(slide_offset(57, 170, 80) > -40);
    }

    #[test]
    fn follower_fits_the_cursor() {
        let f = follower_rect(pt(1000, 30), 1600, 900, 220, 14);
        assert_eq!((gfx::width(&f), gfx::height(&f)), (220, 123));
        assert_eq!((f.left + f.right) / 2, 1000);
        assert_eq!(f.top, 16);
        let tall = follower_rect(pt(0, 0), 600, 1200, 220, 14);
        assert_eq!((gfx::width(&tall), gfx::height(&tall)), (110, 220));
        let tiny = follower_rect(pt(0, 0), 0, 0, 220, 14);
        assert!(gfx::width(&tiny) >= 8 && gfx::height(&tiny) >= 8);
    }

    #[test]
    fn vertical_maximize() {
        let wa = r(0, 0, 3392, 1440);
        let f = r(500, 300, 1300, 900);
        let v = vmax_rect(&f, &wa);
        assert_eq!(v, r(500, 0, 1300, 1440));
        assert!(is_vmaxed(&v, &wa, 4));
        assert!(!is_vmaxed(&f, &wa, 4));
        assert!(is_vmaxed(&r(500, 2, 1300, 1437), &wa, 4));
        // Taskbar at the bottom of another monitor: never under it.
        let wa2 = r(1808, -1080, 3728, -48);
        assert_eq!(vmax_rect(&r(2000, -900, 2600, -400), &wa2), r(2000, -1080, 2600, -48));
        // Double-click rules.
        let a = (1000u32, pt(100, 100));
        assert!(is_double_click(a, (1300, pt(102, 98)), 500, 4, 4));
        assert!(!is_double_click(a, (1600, pt(100, 100)), 500, 4, 4));
        assert!(!is_double_click(a, (1100, pt(103, 100)), 500, 4, 4));
        // Tick counter wrap-around.
        assert!(is_double_click((u32::MAX - 100, pt(0, 0)), (100, pt(0, 0)), 500, 4, 4));
    }

    #[test]
    fn unsnap_keeps_the_cursor() {
        let wa = r(0, 0, 3392, 1440);
        // A left half dragged by its middle and dropped: original 1200x800.
        let frame = r(800, 300, 2496, 1740);
        let cursor = pt(1648, 315);
        let u = unsnap_rect(&frame, cursor, (1200, 800), &wa);
        assert_eq!((gfx::width(&u), gfx::height(&u)), (1200, 800));
        assert_eq!(cursor.x - u.left, 600);
        assert_eq!(u.top, 300);
        // Near the right edge: kept inside the work area.
        let u = unsnap_rect(&r(3000, 100, 4000, 900), pt(3380, 110), (1200, 800), &wa);
        assert_eq!(u.right, 3392);
    }

    #[test]
    fn snap_groups() {
        let mut g = Vec::new();
        record_group(&mut g, Group { layout: 0, wins: vec![(0, 1)] });
        assert!(g.is_empty(), "a single window is no group");
        record_group(&mut g, Group { layout: 0, wins: vec![(0, 1), (1, 2)] });
        record_group(&mut g, Group { layout: 2, wins: vec![(0, 3), (1, 4), (2, 5)] });
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].layout, 2);
        // Window 2 snapped with window 6: the old group with window 2 goes away.
        record_group(&mut g, Group { layout: 3, wins: vec![(0, 2), (3, 6)] });
        assert_eq!(g.iter().map(|x| x.layout).collect::<Vec<_>>(), vec![3, 2]);
        record_group(&mut g, Group { layout: 4, wins: vec![(0, 7), (1, 8)] });
        record_group(&mut g, Group { layout: 5, wins: vec![(0, 9), (1, 10)] });
        assert_eq!(g.len(), MAX_GROUPS);
        assert_eq!(g[0].layout, 5);
        record_group(&mut g, Group { layout: 9, wins: vec![(0, 11), (1, 12)] });
        assert_eq!(g[0].layout, 5, "invalid layout ignored");
    }

    #[test]
    fn picker_stays_on_screen() {
        let wa = r(0, 0, 1920, 1032);
        let (w, h) = bar_size(96, 0);
        // Window near the right edge: picker is pushed left but stays under the frame top.
        let p = picker_rect(&r(1000, 100, 1920, 900), &wa, 96);
        assert_eq!(p.right, 1920 - 4);
        assert_eq!(p.top, 136);
        assert_eq!((gfx::width(&p), gfx::height(&p)), (w, h));
        // Maximized window: just below the top of the work area.
        let p = picker_rect(&wa, &wa, 96);
        assert!(p.top >= wa.top && p.bottom <= wa.bottom && p.left >= wa.left && p.right <= wa.right);
        // Small window at the left edge.
        let p = picker_rect(&r(0, 0, 300, 200), &wa, 96);
        assert_eq!(p.left, 4);
    }

    #[test]
    fn assist_grid_fits() {
        // Half of a 1080p screen, 3 windows: one column would be tall, so 2 columns or more.
        for n in 1..12 {
            let (cols, tw, th) = assist_grid(n, 900, 980, 12, 300, 32);
            let rows = n.div_ceil(cols) as i32;
            assert!(cols as i32 * tw + (cols as i32 - 1) * 12 <= 900, "n={n}");
            assert!(rows * th + (rows - 1) * 12 <= 980, "n={n}");
            assert!(tw <= 300 && tw > 50);
        }
        // Wide short area: everything in one row.
        let (cols, _, _) = assist_grid(3, 2000, 300, 12, 300, 32);
        assert_eq!(cols, 3);
        assert_eq!(fit_aspect(&r(0, 0, 400, 300), 1600, 900), r(0, 37, 400, 262));
        assert_eq!(fit_aspect(&r(0, 0, 400, 300), 900, 1600), r(116, 0, 284, 300));
        assert!(near(&r(0, 0, 10, 10), &r(3, -3, 7, 13), 3));
        assert!(!near(&r(0, 0, 10, 10), &r(4, 0, 10, 10), 3));
    }
}
