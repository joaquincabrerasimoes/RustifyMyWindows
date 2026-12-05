//! Window snapping for when BetterShell is the shell (explorer's Aero Snap,
//! Snap Layouts and Win+Z are gone with it):
//!  - drag a window to a monitor edge / corner / the top to get a translucent
//!    preview and snap it there on release;
//!  - drag to the top centre to get the Snap Layouts bar and drop into a zone;
//!  - Win+Z shows the same layouts as a picker for the foreground window;
//!  - Snap Assist offers the other open windows for the zones still empty.
//!
//! Drags are detected with a WinEvent hook (EVENT_SYSTEM_MOVESIZESTART/END) on
//! the shell thread and the cursor is polled with a timer while one lasts. The
//! geometry (layouts, edge detection, invisible border compensation, tile grid)
//! is in pure functions at the top of the file and unit tested.
use crate::config;
use crate::gfx::{self, sc, Fonts};
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use core::ffi::c_void;
use std::cell::{Cell, RefCell};

// ------------------------------------------------------------------ FFI (not in sys.rs)

type WinEventProc = unsafe extern "system" fn(hook: HANDLE, event: u32, hwnd: HWND, id_object: i32, id_child: i32, thread: u32, time: u32);

#[link(name = "user32")]
extern "system" {
    fn SetWinEventHook(min: u32, max: u32, module: HINSTANCE, f: WinEventProc, pid: u32, tid: u32, flags: u32) -> HANDLE;
}

#[repr(C)]
#[allow(non_snake_case)]
struct DWM_THUMBNAIL_PROPERTIES {
    dwFlags: u32,
    rcDestination: RECT,
    rcSource: RECT,
    opacity: u8,
    fVisible: BOOL,
    fSourceClientAreaOnly: BOOL,
}

#[link(name = "dwmapi")]
extern "system" {
    fn DwmRegisterThumbnail(dest: HWND, src: HWND, id: *mut isize) -> HRESULT;
    fn DwmUnregisterThumbnail(id: isize) -> HRESULT;
    fn DwmUpdateThumbnailProperties(id: isize, p: *const DWM_THUMBNAIL_PROPERTIES) -> HRESULT;
    fn DwmQueryThumbnailSourceSize(id: isize, size: *mut SIZE) -> HRESULT;
}

const EVENT_SYSTEM_MOVESIZESTART: u32 = 0x000A;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const WINEVENT_OUTOFCONTEXT: u32 = 0;
const OBJID_WINDOW: i32 = 0;
const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
const LWA_ALPHA: u32 = 2;
const HTTRANSPARENT: LRESULT = -1;
const HTLEFT: usize = 10;
const HTBOTTOMRIGHT: usize = 17;
const DWM_TNP_RECTDESTINATION: u32 = 0x1;
const DWM_TNP_OPACITY: u32 = 0x4;
const DWM_TNP_VISIBLE: u32 = 0x8;
const DWM_TNP_SOURCECLIENTAREAONLY: u32 = 0x10;

/// Messages understood by the controller window ("BS_SnapCtl", message-only).
/// Besides internal use they let tests drive the snapping code paths without
/// a real mouse drag (no input is injected).
pub const WM_SNAP_SIM_START: u32 = WM_APP + 10; // lp = window being "dragged"
pub const WM_SNAP_SIM_MOVE: u32 = WM_APP + 11; // wp = makelong(x, y) screen cursor
pub const WM_SNAP_SIM_END: u32 = WM_APP + 12; // release
pub const WM_SNAP_ZONE: u32 = WM_APP + 13; // wp = layout * 16 + zone, lp = window
pub const WM_SNAP_PICKER: u32 = WM_APP + 14; // lp = window (Win+Z picker for it)
const WM_ASSIST_PICK: u32 = WM_APP + 15; // lp = Box<AssistPick>
const WM_BAR_HOT: u32 = WM_APP + 16; // to the bar: wp = encoded hot zone

const T_POLL: usize = 1;
/// Snap Assist is not offered with fewer candidate windows than this.
const MIN_ASSIST_CANDIDATES: usize = 2;

// ------------------------------------------------------------------ geometry (pure)

/// A zone as a fraction of the work area, in twelfths: (left, top, right, bottom).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frac(pub i32, pub i32, pub i32, pub i32);

/// The Snap Layouts, in the order they appear in the bar.
pub const LAYOUTS: [&[Frac]; 6] = [
    // 50 / 50
    &[Frac(0, 0, 6, 12), Frac(6, 0, 12, 12)],
    // 2/3 + 1/3
    &[Frac(0, 0, 8, 12), Frac(8, 0, 12, 12)],
    // thirds
    &[Frac(0, 0, 4, 12), Frac(4, 0, 8, 12), Frac(8, 0, 12, 12)],
    // quarters
    &[Frac(0, 0, 6, 6), Frac(6, 0, 12, 6), Frac(0, 6, 6, 12), Frac(6, 6, 12, 12)],
    // main + two stacked
    &[Frac(0, 0, 6, 12), Frac(6, 0, 12, 6), Frac(6, 6, 12, 12)],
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

/// Size of the Snap Layouts bar.
pub fn bar_size(dpi: u32) -> (i32, i32) {
    let (tw, th, gap, pad) = bar_metrics(dpi);
    let n = LAYOUTS.len() as i32;
    (2 * pad + n * tw + (n - 1) * gap, 2 * pad + th)
}

/// The layout thumbnails inside a bar placed at `bar`.
pub fn bar_thumbs(bar: &RECT, dpi: u32) -> Vec<RECT> {
    let (tw, th, gap, pad) = bar_metrics(dpi);
    (0..LAYOUTS.len() as i32).map(|i| gfx::rcw(bar.left + pad + i * (tw + gap), bar.top + pad, tw, th)).collect()
}

/// Which (layout, zone) of the bar is under `p` (same coordinate space as `bar`).
pub fn bar_hit(bar: &RECT, dpi: u32, p: POINT) -> Option<(usize, usize)> {
    for (l, t) in bar_thumbs(bar, dpi).iter().enumerate() {
        if gfx::hit(t, p.x, p.y) {
            return LAYOUTS[l].iter().position(|&f| {
                let z = zone_rect(t, f);
                gfx::hit(&z, p.x, p.y)
            }).map(|z| (l, z));
        }
    }
    None
}

/// Where the drag-time bar goes: top centre of the monitor.
pub fn drag_bar_rect(mon: &RECT, dpi: u32) -> RECT {
    let (w, h) = bar_size(dpi);
    gfx::rcw((mon.left + mon.right) / 2 - w / 2, mon.top + sc(8, dpi), w, h)
}

/// Where the Win+Z picker goes: under the maximize button of the window frame,
/// kept inside the work area.
pub fn picker_rect(frame: &RECT, wa: &RECT, dpi: u32) -> RECT {
    let (w, h) = bar_size(dpi);
    let cx = frame.right - sc(69, dpi);
    let x = (cx - w / 2).clamp(wa.left + sc(4, dpi), (wa.right - w - sc(4, dpi)).max(wa.left));
    let y = (frame.top + sc(36, dpi)).clamp(wa.top + sc(4, dpi), (wa.bottom - h - sc(4, dpi)).max(wa.top));
    gfx::rcw(x, y, w, h)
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
        Some(((v - 1) / 16, (v - 1) % 16)).filter(|&(l, z)| l < LAYOUTS.len() && z < LAYOUTS[l].len())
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
pub fn place(h: HWND, target: &RECT) {
    unsafe {
        if IsZoomed(h) != 0 || IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        for _ in 0..2 {
            let b = border_of(h);
            let r = compensate(target, b);
            SetWindowPos(h, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            // Moving to a monitor with another DPI can change the border: settle once more.
            if border_of(h) == b {
                break;
            }
        }
    }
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

/// Testing aid: `BS_SNAP_PID=<pid>` limits snapping (hook, picker, assist
/// candidates) to the windows of one process, so tests never touch other windows.
fn only_pid() -> u32 {
    static PID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *PID.get_or_init(|| std::env::var("BS_SNAP_PID").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

fn work_area_at(p: POINT) -> (RECT, RECT, u32) {
    let mi = monitor_info_at(p);
    let m = unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) };
    (mi.rcMonitor, mi.rcWork, taskbar::monitor_dpi(m))
}

// ------------------------------------------------------------------ state

#[derive(Clone, Copy, PartialEq, Debug)]
struct Target {
    /// Visible area to fill.
    rect: RECT,
    maximize: bool,
    /// (layout, zone) for Snap Assist.
    layout: Option<(usize, usize)>,
    wa: RECT,
}

struct Drag {
    hwnd: HWND,
    size: (i32, i32),
    zoomed: bool,
    resize: bool,
    sim: bool,
    target: Option<Target>,
}

thread_local! {
    static CTL: Cell<HWND> = const { Cell::new(0) };
    static PREVIEW: Cell<HWND> = const { Cell::new(0) };
    static PREVIEW_AT: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static BAR: Cell<HWND> = const { Cell::new(0) };
    static ASSIST: Cell<HWND> = const { Cell::new(0) };
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// Install the move/size hook and create the controller. Call once on the shell thread.
pub fn init() {
    register_class::<Ctl>("BS_SnapCtl", 0, IDC_ARROW);
    register_class::<Preview>("BS_SnapPreview", 0, IDC_ARROW);
    register_class::<Bar>("BS_SnapBar", 0, IDC_ARROW);
    register_class::<Assist>("BS_SnapAssist", 0, IDC_ARROW);
    let ctl = create_window(Ctl, "BS_SnapCtl", "", 0, 0, 0, 0, 0, 0, HWND_MESSAGE);
    CTL.with(|c| c.set(ctl));
    let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND, 0, win_event, only_pid(), 0, WINEVENT_OUTOFCONTEXT) };
    if hook == 0 {
        log(&format!("snap: SetWinEventHook failed: {}", last_error()));
    }
}

unsafe extern "system" fn win_event(_hook: HANDLE, event: u32, hwnd: HWND, id_object: i32, _child: i32, _thread: u32, _time: u32) {
    if id_object != OBJID_WINDOW || hwnd == 0 {
        return;
    }
    let r = std::panic::catch_unwind(|| match event {
        EVENT_SYSTEM_MOVESIZESTART => drag_start(hwnd, false),
        EVENT_SYSTEM_MOVESIZEEND => {
            if DRAG.with(|d| d.borrow().as_ref().is_some_and(|d| d.hwnd == hwnd && !d.sim)) {
                drag_end();
            }
        }
        _ => {}
    });
    if r.is_err() {
        log("snap: panic in the move/size hook");
    }
}

fn drag_start(hwnd: HWND, sim: bool) {
    hide_overlays();
    if !config::get().snap_enabled || !snappable(hwnd) {
        DRAG.with(|d| *d.borrow_mut() = None);
        return;
    }
    let wr = window_rect(hwnd);
    let zoomed = unsafe { IsZoomed(hwnd) != 0 };
    // Grabbed by a resize border? Then it's a resize, not a move.
    let mut ht = 0usize;
    if !sim {
        let p = cursor_pos();
        unsafe { SendMessageTimeoutW(hwnd, WM_NCHITTEST, 0, makelong(p.x, p.y), SMTO_ABORTIFHUNG, 50, &mut ht) };
    }
    let resize = (HTLEFT..=HTBOTTOMRIGHT).contains(&ht);
    DRAG.with(|d| *d.borrow_mut() = Some(Drag { hwnd, size: (gfx::width(&wr), gfx::height(&wr)), zoomed, resize, sim, target: None }));
    if !resize && !sim {
        unsafe { SetTimer(CTL.with(|c| c.get()), T_POLL, 30, std::ptr::null()) };
    }
}

/// One step of an ongoing drag with the cursor at `p`.
fn drag_tick(p: POINT) {
    let Some((hwnd, size, zoomed, resize)) = DRAG.with(|d| d.borrow().as_ref().map(|d| (d.hwnd, d.size, d.zoomed, d.resize))) else { return };
    if resize {
        return;
    }
    let wr = window_rect(hwnd);
    if unsafe { IsWindow(hwnd) } == 0 || (!zoomed && (gfx::width(&wr), gfx::height(&wr)) != size) {
        // The size changes: it's a resize after all.
        DRAG.with(|d| {
            if let Some(d) = d.borrow_mut().as_mut() {
                d.resize = true;
                d.target = None;
            }
        });
        hide_overlays();
        return;
    }
    let (mon, wa, dpi) = work_area_at(p);
    // Snap Layouts bar near the top centre.
    let bar_r = drag_bar_rect(&mon, dpi);
    let reveal = gfx::rc(bar_r.left, mon.top, bar_r.right, mon.top + sc(12, dpi));
    let keep = gfx::rc(bar_r.left - sc(24, dpi), mon.top, bar_r.right + sc(24, dpi), bar_r.bottom + sc(24, dpi));
    let bar_shown = BAR.with(|b| b.get()) != 0 && window_rect(BAR.with(|b| b.get())) == bar_r;
    let show_bar = gfx::hit(&reveal, p.x, p.y) || (bar_shown && gfx::hit(&keep, p.x, p.y));
    let mut target = None;
    if show_bar {
        let hot = bar_hit(&bar_r, dpi, p);
        show_drag_bar(&bar_r, dpi, hot);
        if let Some((l, z)) = hot {
            target = Some(Target { rect: zone_rect(&wa, LAYOUTS[l][z]), maximize: false, layout: Some((l, z)), wa });
        }
    } else {
        close_bar();
    }
    if target.is_none() {
        if let Some(e) = edge_at(p, &mon, sc(3, dpi).max(2), sc(40, dpi)) {
            let (f, layout) = edge_zone(e);
            target = Some(Target { rect: zone_rect(&wa, f), maximize: e == Edge::Top, layout, wa });
        }
    }
    match target {
        Some(t) => show_preview(&gfx::inflate(&t.rect, -sc(6, dpi), -sc(6, dpi)), dpi),
        None => hide_preview(),
    }
    if show_bar {
        // Keep the bar above the preview.
        let b = BAR.with(|b| b.get());
        unsafe { SetWindowPos(b, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
    DRAG.with(|d| {
        if let Some(d) = d.borrow_mut().as_mut() {
            d.target = target;
        }
    });
}

fn drag_end() {
    unsafe { KillTimer(CTL.with(|c| c.get()), T_POLL) };
    let d = DRAG.with(|d| d.borrow_mut().take());
    hide_overlays();
    let Some(d) = d else { return };
    if d.resize || !config::get().snap_enabled {
        return;
    }
    if let Some(t) = d.target {
        apply(d.hwnd, &t);
    }
}

fn apply(hwnd: HWND, t: &Target) {
    if !snappable(hwnd) {
        return;
    }
    if t.maximize {
        unsafe { ShowWindow(hwnd, SW_MAXIMIZE) };
        return;
    }
    place(hwnd, &t.rect);
    if let Some((l, z)) = t.layout {
        assist(l, t.wa, vec![(z, hwnd)]);
    }
}

/// Snap a window into zone `z` of layout `l` on its monitor (Win+Z picker, tests).
pub fn snap_into(hwnd: HWND, l: usize, z: usize) {
    if l >= LAYOUTS.len() || z >= LAYOUTS[l].len() || !snappable(hwnd) {
        return;
    }
    let wa = monitor_info_of(hwnd).rcWork;
    apply(hwnd, &Target { rect: zone_rect(&wa, LAYOUTS[l][z]), maximize: false, layout: Some((l, z)), wa });
}

// ------------------------------------------------------------------ overlays

fn hide_overlays() {
    hide_preview();
    close_bar();
}

fn show_preview(r: &RECT, dpi: u32) {
    let mut h = PREVIEW.with(|p| p.get());
    if h == 0 {
        h = create_window(
            Preview { bb: Default::default(), dpi },
            "BS_SnapPreview",
            "",
            WS_POPUP,
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            0,
            0,
            0,
            0,
            0,
        );
        if h == 0 {
            return;
        }
        unsafe { SetLayeredWindowAttributes(h, 0, 150, LWA_ALPHA) };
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
        SetWindowPos(h, HWND_TOPMOST, r.left, r.top, w, hh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetWindowRgn(h, CreateRoundRectRgn(0, 0, w + 1, hh + 1, sc(16, dpi), sc(16, dpi)), 1);
    }
    invalidate(h);
}

fn hide_preview() {
    let h = PREVIEW.with(|p| p.get());
    if h != 0 {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}

struct Preview {
    bb: gfx::BackBuf,
    dpi: u32,
}
impl Wnd for Preview {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                let dpi = self.dpi;
                gfx::paint(hwnd, &mut self.bb, |dc, r| {
                    let t = gfx::theme();
                    let bg = if t.dark { gfx::rgb(32, 32, 32) } else { gfx::rgb(250, 250, 250) };
                    gfx::fill(dc, &r, gfx::blend(t.accent, bg, 0.45));
                    let b = sc(2, dpi).max(1);
                    for i in 0..b {
                        gfx::round_frame(dc, &gfx::rc(i, i, r.right - i, r.bottom - i), sc(8, dpi), t.accent);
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

// ------------------------------------------------------------------ the layouts bar

struct Bar {
    /// Win+Z picker for this window; None while dragging (display only).
    picker: Option<HWND>,
    dpi: u32,
    hot: Option<(usize, usize)>,
    bb: gfx::BackBuf,
}

fn show_drag_bar(r: &RECT, dpi: u32, hot: Option<(usize, usize)>) {
    let cur = BAR.with(|b| b.get());
    if cur != 0 && window_rect(cur) != *r {
        close_bar();
    }
    let mut h = BAR.with(|b| b.get());
    if h == 0 {
        h = create_bar(r, dpi, None);
        if h == 0 {
            return;
        }
        unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
    }
    unsafe { SendMessageW(h, WM_BAR_HOT, encode(hot), 0) };
}

fn create_bar(r: &RECT, dpi: u32, picker: Option<HWND>) -> HWND {
    let mut ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    if picker.is_none() {
        ex |= WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
    }
    let (w, hh) = (gfx::width(r), gfx::height(r));
    let h = create_window(Bar { picker, dpi, hot: None, bb: Default::default() }, "BS_SnapBar", "Snap layouts", WS_POPUP, ex, r.left, r.top, w, hh, 0);
    if h != 0 {
        unsafe { SetWindowRgn(h, CreateRoundRectRgn(0, 0, w + 1, hh + 1, sc(16, dpi), sc(16, dpi)), 0) };
        BAR.with(|b| b.set(h));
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
    if !snappable(target) {
        return;
    }
    let frame = frame_rect(target);
    let mi = monitor_info_of(target);
    let dpi = taskbar::monitor_dpi(unsafe { MonitorFromWindow(target, MONITOR_DEFAULTTONEAREST) });
    let r = picker_rect(&frame, &mi.rcWork, dpi);
    let h = create_bar(&r, dpi, Some(target));
    if h != 0 {
        unsafe { ShowWindow(h, SW_SHOW) };
        force_foreground(h);
    }
}

impl Bar {
    fn draw(&self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        let s = |v| sc(v, self.dpi);
        gfx::fill(dc, r, t.flyout);
        gfx::round_frame(dc, &gfx::rc(0, 0, r.right, r.bottom), s(8), t.border);
        let base = if t.dark { gfx::rgb(80, 80, 80) } else { gfx::rgb(200, 200, 200) };
        let dim = if t.dark { gfx::rgb(64, 64, 64) } else { gfx::rgb(222, 222, 222) };
        let gap = s(2).max(1);
        for (l, th) in bar_thumbs(r, self.dpi).iter().enumerate() {
            let in_hot = self.hot.is_some_and(|(hl, _)| hl == l);
            for (z, &f) in LAYOUTS[l].iter().enumerate() {
                let zr = zone_rect(th, f);
                let zr = gfx::rc(zr.left + gap, zr.top + gap, zr.right - gap, zr.bottom - gap);
                let c = if self.hot == Some((l, z)) {
                    t.accent
                } else if in_hot {
                    dim
                } else {
                    base
                };
                gfx::round_fill(dc, &zr, s(3), c);
            }
        }
    }
}

impl Wnd for Bar {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, r| self.draw(dc, &r));
                self.bb = bb;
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
                let h = bar_hit(&client_rect(hwnd), self.dpi, POINT { x: x_of(lp), y: y_of(lp) });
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
                let hit = bar_hit(&client_rect(hwnd), self.dpi, POINT { x: x_of(lp), y: y_of(lp) });
                if let (Some(target), Some((l, z))) = (self.picker, hit) {
                    unsafe { PostMessageW(CTL.with(|c| c.get()), WM_SNAP_ZONE, l * 16 + z, target) };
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
    bb: gfx::BackBuf,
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

/// Offer the other windows for the first empty zone of layout `l` on the work area `wa`.
fn assist(l: usize, wa: RECT, filled: Vec<(usize, HWND)>) {
    close_assist();
    if !config::get().snap_assist {
        return;
    }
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
    let mut occupied: Vec<usize> = filled.iter().map(|f| f.0).collect();
    occupied.extend(wins.iter().filter_map(|&h| in_zone(h)));
    let Some(zone) = (0..zones.len()).find(|z| !occupied.contains(z)) else { return };
    let cands: Vec<HWND> = wins.into_iter().filter(|&h| snappable(h) && in_zone(h).is_none()).collect();
    if cands.len() < MIN_ASSIST_CANDIDATES {
        return;
    }
    let icons: Vec<(HWND, HICON)> = taskbar::with(|s| s.tasks.iter().map(|t| (t.hwnd, t.icon)).collect()).unwrap_or_default();
    let tiles: Vec<Tile> = cands
        .iter()
        .map(|&h| {
            let mut icon = icons.iter().find(|x| x.0 == h).map_or(0, |x| x.1);
            if icon == 0 {
                icon = taskbar::exe_icon(&process_path(window_pid(h)).unwrap_or_default());
            }
            Tile { hwnd: h, title: window_text(h), icon, thumb: 0, rect: RECT::default(), shot: RECT::default() }
        })
        .collect();
    let zr = gfx::inflate(&zones[zone], -sc(6, dpi), -sc(6, dpi));
    let st = Assist { layout: l, wa, zone, filled, tiles, hot: None, dpi, fonts: Fonts::new(dpi), bb: Default::default() };
    let (w, h) = (gfx::width(&zr), gfx::height(&zr));
    let hwnd = create_window(st, "BS_SnapAssist", "Snap assist", WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED, zr.left, zr.top, w, h, 0);
    if hwnd == 0 {
        return;
    }
    ASSIST.with(|a| a.set(hwnd));
    unsafe {
        SetLayeredWindowAttributes(hwnd, 0, 242, LWA_ALPHA);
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
                if t.thumb == 0 && IsIconic(t.hwnd) == 0 {
                    let mut id = 0isize;
                    if DwmRegisterThumbnail(hwnd, t.hwnd, &mut id) == 0 {
                        t.thumb = id;
                    }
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
        let bg = if t.dark { gfx::rgb(28, 28, 28) } else { gfx::rgb(238, 238, 238) };
        gfx::fill(dc, r, bg);
        gfx::round_frame(dc, &gfx::rc(0, 0, r.right, r.bottom), self.s(8), t.accent);
        let head = gfx::rc(self.s(16), self.s(8), r.right - self.s(16), self.s(36));
        gfx::label(dc, "Choose a window for this area", &head, t.dim, self.fonts.ui);
        let tile_bg = if t.dark { gfx::rgb(44, 44, 44) } else { gfx::rgb(252, 252, 252) };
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
                unsafe { DrawIconEx(dc, tx, ty, tl.icon, ip, ip, 0, 0, DI_NORMAL) };
            }
            gfx::label(dc, &tl.title, &gfx::rc(tx + ip + self.s(8), ty - self.s(2), tl.rect.right - self.s(10), ty + ip + self.s(2)), t.text, self.fonts.ui);
            if tl.thumb == 0 {
                // No live thumbnail (minimized): a big icon instead.
                let big = self.s(48);
                let c = gfx::rcw((tl.shot.left + tl.shot.right - big) / 2, (tl.shot.top + tl.shot.bottom - big) / 2, big, big);
                if tl.icon != 0 {
                    unsafe { DrawIconEx(dc, c.left, c.top, tl.icon, big, big, 0, 0, DI_NORMAL) };
                }
            }
        }
    }
}

impl Wnd for Assist {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            m if m == WM_APP + 1 => {
                self.layout_tiles(hwnd);
                Some(0)
            }
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, r| self.draw(dc, &r));
                self.bb = bb;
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
                    post_box(CTL.with(|c| c.get()), WM_ASSIST_PICK, 0, pick);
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
    fn handle(&mut self, _hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_TIMER if wp == T_POLL => {
                if DRAG.with(|d| d.borrow().is_none()) {
                    unsafe { KillTimer(_hwnd, T_POLL) };
                } else {
                    drag_tick(cursor_pos());
                }
                Some(0)
            }
            WM_SNAP_SIM_START => {
                drag_start(lp as HWND, true);
                Some(DRAG.with(|d| d.borrow().is_some()) as LRESULT)
            }
            WM_SNAP_SIM_MOVE => {
                drag_tick(POINT { x: x_of(wp as isize), y: y_of(wp as isize) });
                let t = DRAG.with(|d| d.borrow().as_ref().and_then(|d| d.target.map(|t| encode(t.layout) as isize + if t.maximize { 0x1000 } else { 0 })));
                Some(t.map_or(-1, |v| v))
            }
            WM_SNAP_SIM_END => {
                drag_end();
                Some(0)
            }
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
                if snappable(p.hwnd) {
                    place(p.hwnd, &zone_rect(&p.wa, LAYOUTS[p.layout][p.zone]));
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

    #[test]
    fn layouts_tile_the_work_area() {
        // Work area of a 1920x1080 monitor with a 48 px taskbar at the bottom.
        let wa = r(0, 0, 1920, 1032);
        for (i, l) in LAYOUTS.iter().enumerate() {
            let area: i64 = l.iter().map(|&f| {
                let z = zone_rect(&wa, f);
                (gfx::width(&z) as i64) * (gfx::height(&z) as i64)
            }).sum();
            assert_eq!(area, 1920 * 1032, "layout {i} must cover the work area exactly");
            for a in 0..l.len() {
                for b in a + 1..l.len() {
                    assert!(!gfx::intersects(&zone_rect(&wa, l[a]), &zone_rect(&wa, l[b])), "layout {i} zones {a}/{b} overlap");
                }
            }
        }
        assert_eq!(zone_rect(&wa, LAYOUTS[0][1]), r(960, 0, 1920, 1032));
        assert_eq!(zone_rect(&wa, LAYOUTS[1][0]), r(0, 0, 1280, 1032));
        assert_eq!(zone_rect(&wa, LAYOUTS[3][3]), r(960, 516, 1920, 1032));
        // Offset work areas (second monitor left of the primary, taskbar on top).
        let wa2 = r(-2560, 40, 0, 1440);
        assert_eq!(zone_rect(&wa2, LAYOUTS[2][1]), r(-2560 + 853, 40, -2560 + 1706, 1440));
    }

    #[test]
    fn edges_and_corners() {
        let mon = r(0, 0, 1920, 1080);
        let e = |x, y| edge_at(POINT { x, y }, &mon, 3, 40);
        assert_eq!(e(0, 500), Some(Edge::Left));
        assert_eq!(e(1919, 500), Some(Edge::Right));
        assert_eq!(e(900, 0), Some(Edge::Top));
        assert_eq!(e(0, 10), Some(Edge::TopLeft));
        assert_eq!(e(30, 0), Some(Edge::TopLeft));
        assert_eq!(e(1919, 1079), Some(Edge::BottomRight));
        assert_eq!(e(1900, 1079), Some(Edge::BottomRight));
        assert_eq!(e(0, 1060), Some(Edge::BottomLeft));
        assert_eq!(e(900, 1079), None); // bottom edge alone does nothing
        assert_eq!(e(900, 500), None);
        assert_eq!(e(5, 500), None);
        assert_eq!(e(-5, 500), None); // other monitor
        // A monitor at negative coordinates.
        let m2 = r(-1920, -200, 0, 880);
        assert_eq!(edge_at(POINT { x: -1, y: 300 }, &m2, 3, 40), Some(Edge::Right));
        assert_eq!(edge_at(POINT { x: -1000, y: -200 }, &m2, 3, 40), Some(Edge::Top));
        assert_eq!(edge_zone(Edge::Top).1, None);
        assert_eq!(edge_zone(Edge::Right), (Frac(6, 0, 12, 12), Some((0, 1))));
        assert_eq!(edge_zone(Edge::BottomLeft).1, Some((3, 2)));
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
        let (w, h) = bar_size(dpi);
        assert_eq!((w, h), (24 + 6 * 72 + 5 * 10, 24 + 48));
        let mon = r(0, 0, 1920, 1080);
        let bar = drag_bar_rect(&mon, dpi);
        assert_eq!(gfx::width(&bar), w);
        assert_eq!((bar.left + bar.right) / 2, 960);
        let th = bar_thumbs(&bar, dpi);
        assert_eq!(th.len(), LAYOUTS.len());
        // Left part of the first thumbnail = layout 0 zone 0; right part = zone 1.
        let p = |x, y| POINT { x, y };
        assert_eq!(bar_hit(&bar, dpi, p(th[0].left + 5, th[0].top + 5)), Some((0, 0)));
        assert_eq!(bar_hit(&bar, dpi, p(th[0].right - 5, th[0].bottom - 5)), Some((0, 1)));
        // Quarters: bottom right.
        assert_eq!(bar_hit(&bar, dpi, p(th[3].right - 2, th[3].bottom - 2)), Some((3, 3)));
        // Main + stacked: right top.
        assert_eq!(bar_hit(&bar, dpi, p(th[4].right - 2, th[4].top + 2)), Some((4, 1)));
        // Gaps between thumbnails and the padding hit nothing.
        assert_eq!(bar_hit(&bar, dpi, p(th[0].right + 2, th[0].top + 5)), None);
        assert_eq!(bar_hit(&bar, dpi, p(bar.left + 2, bar.top + 2)), None);
        for v in 0..LAYOUTS.len() {
            for z in 0..LAYOUTS[v].len() {
                assert_eq!(decode(encode(Some((v, z)))), Some((v, z)));
            }
        }
        assert_eq!(decode(0), None);
        assert_eq!(decode(encode(Some((0, 5)))), None);
    }

    #[test]
    fn picker_stays_on_screen() {
        let wa = r(0, 0, 1920, 1032);
        let (w, h) = bar_size(96);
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
