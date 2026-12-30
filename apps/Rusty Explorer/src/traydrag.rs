//! Arranging notification area icons like Explorer: which icons sit on the
//! taskbar and which live in the hidden-icons flyout, in which order, and
//! dragging icons between (and within) the two.
//!
//! The taskbar and the flyout publish where their icon slots are on screen;
//! whichever window the drag started in feeds mouse moves here, so a drag can
//! cross from one window to the other.
use crate::config;
use crate::gfx::{self, sc};
use crate::sys::*;
use crate::util::*;
use std::cell::RefCell;

// ------------------------------------------------------------------ arrangement (pure)

/// The key of an icon without the version its program has in its path, which changes with every update:
/// `...\\windowsapps\\claude_20.3.1.0_x64__pub\\app\\claude.exe*3`, `...\\discord\\app-1.0.9\\discord.exe*1`.
pub fn plain_key(k: &str) -> String {
    let number = |s: &str| s.contains('.') && s.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    let folder = |p: &str| -> String {
        let f: Vec<&str> = p.split('_').collect();
        if f.len() == 5 && number(f[1]) {
            return format!("{}__{}", f[0], f[4]);
        }
        match p.rsplit_once('-') {
            Some((name, v)) if number(v) => name.to_string(),
            _ if number(p) => String::new(),
            _ => p.to_string(),
        }
    };
    k.split('\\').map(folder).collect::<Vec<_>>().join("\\")
}
/// Where an icon is in a list: as itself, or as another version of the same program.
fn place(list: &[String], key: &str) -> Option<usize> {
    list.iter().position(|x| x == key).or_else(|| {
        let p = plain_key(key);
        list.iter().position(|x| plain_key(x) == p)
    })
}

/// Split icons (given by key, in arrival order) into (taskbar, hidden) index
/// lists. Known icons follow their saved order; icons never arranged by the
/// user go to the end of the taskbar, or of the hidden list with `new_hidden`.
pub fn arrange(keys: &[&str], shown: &[String], hidden: &[String], new_hidden: bool) -> (Vec<usize>, Vec<usize>) {
    let mut bar: Vec<(usize, usize)> = vec![];
    let mut ovf: Vec<(usize, usize)> = vec![];
    for (i, k) in keys.iter().enumerate() {
        if let Some(p) = place(shown, k) {
            bar.push((p, i));
        } else if let Some(p) = place(hidden, k) {
            ovf.push((p, i));
        } else if new_hidden {
            ovf.push((usize::MAX, i));
        } else {
            bar.push((usize::MAX, i));
        }
    }
    bar.sort();
    ovf.sort();
    (bar.into_iter().map(|x| x.1).collect(), ovf.into_iter().map(|x| x.1).collect())
}

/// Move `key` to position `index` of the taskbar (`to_hidden` false) or the
/// hidden list, where `index` counts the icons currently displayed in that
/// area (`displayed`, in display order). Icons displayed there but not saved
/// yet are saved too, so the position means what the user saw.
pub fn move_key(shown: &mut Vec<String>, hidden: &mut Vec<String>, key: &str, to_hidden: bool, index: usize, displayed: &[String]) {
    // (and what an older version of the program left)
    let me = plain_key(key);
    shown.retain(|k| plain_key(k) != me);
    hidden.retain(|k| plain_key(k) != me);
    let disp: Vec<&String> = displayed.iter().filter(|k| *k != key).collect();
    let (list, other) = if to_hidden { (hidden, shown) } else { (shown, hidden) };
    let mut prev: Option<usize> = None;
    for k in &disp {
        if place(other, k).is_some() {
            continue;
        }
        match place(list, k) {
            Some(p) => prev = Some(p),
            None => {
                let at = prev.map(|p| p + 1).unwrap_or(0);
                list.insert(at, (*k).clone());
                prev = Some(at);
            }
        }
    }
    let at = match disp.get(index) {
        Some(anchor) => place(list, anchor).unwrap_or(list.len()),
        None => disp.last().and_then(|l| place(list, l)).map(|p| p + 1).unwrap_or(list.len()),
    };
    list.insert(at.min(list.len()), key.to_string());
}

/// Insertion index for a point along a row of slots: the number of slots
/// whose centre lies before the point (along x, or y for a vertical bar).
pub fn insertion_index(slots: &[RECT], x: i32, y: i32, vertical: bool) -> usize {
    slots
        .iter()
        .filter(|r| if vertical { (r.top + r.bottom) / 2 < y } else { (r.left + r.right) / 2 < x })
        .count()
}

/// Insertion index in a grid of slots (rows left to right, top to bottom).
pub fn grid_index(slots: &[RECT], x: i32, y: i32) -> usize {
    for (k, r) in slots.iter().enumerate() {
        if y < r.top {
            return k;
        }
        if y < r.bottom && x < (r.left + r.right) / 2 {
            return k;
        }
    }
    slots.len()
}

// ------------------------------------------------------------------ geometry published by the windows

#[derive(Default)]
struct Geo {
    bar: HWND,
    slots: Vec<RECT>,
    zone: RECT,
    chevron: RECT,
    vertical: bool,
    ovf: HWND,
    ovf_slots: Vec<RECT>,
    /// Leading overflow icons that belong to the taskbar list but did not fit.
    ovf_spill: usize,
}

struct Drag {
    hwnd: HWND,
    key: String,
    icon: HICON,
    start: POINT,
    active: bool,
    target: Option<(bool, usize)>,
    ghost: HWND,
}

thread_local! {
    static GEO: RefCell<Geo> = RefCell::new(Geo::default());
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
}

/// The primary taskbar's inline icon slots (screen coordinates, display order),
/// the area that accepts drops and the chevron.
pub fn publish_bar(bar: HWND, slots: Vec<RECT>, zone: RECT, chevron: RECT, vertical: bool) {
    GEO.with(|g| {
        let mut g = g.borrow_mut();
        g.bar = bar;
        g.slots = slots;
        g.zone = zone;
        g.chevron = chevron;
        g.vertical = vertical;
    });
}
/// The open hidden-icons flyout's slots (screen coordinates).
pub fn publish_overflow(hwnd: HWND, slots: Vec<RECT>, spill: usize) {
    GEO.with(|g| {
        let mut g = g.borrow_mut();
        g.ovf = hwnd;
        g.ovf_slots = slots;
        g.ovf_spill = spill;
    });
}
pub fn clear_overflow(hwnd: HWND) {
    GEO.with(|g| {
        let mut g = g.borrow_mut();
        if g.ovf == hwnd {
            g.ovf = 0;
            g.ovf_slots.clear();
        }
    });
}

pub fn is_active() -> bool {
    DRAG.with(|d| d.borrow().as_ref().is_some_and(|d| d.active))
}
/// Key of the icon being dragged (drawn as an empty slot at its origin).
pub fn dragging_key() -> Option<String> {
    DRAG.with(|d| d.borrow().as_ref().filter(|d| d.active).map(|d| d.key.clone()))
}
/// Where the icon would land: (in the hidden flyout, display index).
pub fn target() -> Option<(bool, usize)> {
    DRAG.with(|d| d.borrow().as_ref().filter(|d| d.active).and_then(|d| d.target))
}

/// Mouse button down on an icon: a drag starts once the mouse moves far enough.
pub fn press(hwnd: HWND, key: &str, icon: HICON, pt: POINT) {
    cancel();
    let icon = if icon != 0 { unsafe { CopyIcon(icon) } } else { 0 };
    DRAG.with(|d| *d.borrow_mut() = Some(Drag { hwnd, key: key.to_string(), icon, start: pt, active: false, target: None, ghost: 0 }));
}

fn hit_target(pt: POINT) -> Option<(bool, usize)> {
    GEO.with(|g| {
        let g = g.borrow();
        if g.ovf != 0 && unsafe { IsWindowVisible(g.ovf) } != 0 && gfx::hit(&window_rect(g.ovf), pt.x, pt.y) {
            let k = grid_index(&g.ovf_slots, pt.x, pt.y);
            return Some((true, k.saturating_sub(g.ovf_spill)));
        }
        if g.bar != 0 && gfx::hit(&g.zone, pt.x, pt.y) {
            return Some((false, insertion_index(&g.slots, pt.x, pt.y, g.vertical)));
        }
        None
    })
}

fn repaint() {
    let (bar, ovf) = GEO.with(|g| {
        let g = g.borrow();
        (g.bar, g.ovf)
    });
    for h in [bar, ovf] {
        if h != 0 {
            invalidate(h);
        }
    }
}

/// Mouse moved (screen coordinates). Returns true while a drag is in
/// progress: the caller then skips its normal hover handling.
pub fn on_move(pt: POINT) -> bool {
    let Some((active, start, hwnd)) = DRAG.with(|d| d.borrow().as_ref().map(|d| (d.active, d.start, d.hwnd))) else { return false };
    if unsafe { GetKeyState(0x01) } >= 0 {
        // the button was released somewhere we did not see
        cancel();
        return false;
    }
    if !active {
        let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
        if (pt.x - start.x).abs() <= dx && (pt.y - start.y).abs() <= dy {
            return false;
        }
        crate::tooltip::hide();
        unsafe { SetCapture(hwnd) };
        let ghost = make_ghost();
        DRAG.with(|d| {
            if let Some(d) = d.borrow_mut().as_mut() {
                d.active = true;
                d.ghost = ghost;
            }
        });
        // room for one more icon in an open (or soon opened) flyout
        crate::flyouts::overflow_refresh();
    }
    let t = hit_target(pt);
    let changed = DRAG.with(|d| {
        let mut d = d.borrow_mut();
        let d = d.as_mut().unwrap();
        let c = d.target != t;
        d.target = t;
        if d.ghost != 0 {
            let s = ghost_size();
            unsafe { SetWindowPos(d.ghost, HWND_TOPMOST, pt.x - s / 2, pt.y - s / 2, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) };
        }
        c
    });
    // Hovering the chevron opens the hidden icons, like Explorer.
    let chevron = GEO.with(|g| g.borrow().chevron);
    if gfx::hit(&chevron, pt.x, pt.y) && !crate::flyouts::overflow_open() {
        crate::flyouts::open_overflow_for_drag(chevron);
    }
    if changed {
        repaint();
    }
    true
}

/// Mouse button released (screen coordinates). Returns true when it ended a
/// drag (the caller must not treat it as a click).
pub fn on_up(pt: POINT) -> bool {
    let Some(d) = DRAG.with(|d| d.borrow_mut().take()) else { return false };
    let was_active = d.active;
    let target = if d.active { hit_target(pt) } else { None };
    let key = d.key.clone();
    finish(d);
    if let Some((to_hidden, index)) = target {
        drop_icon(&key, to_hidden, index);
    }
    if was_active {
        repaint();
        crate::flyouts::overflow_refresh();
        crate::flyouts::overflow_activate();
    }
    was_active
}

fn finish(d: Drag) {
    unsafe {
        if d.active && GetCapture() == d.hwnd {
            ReleaseCapture();
        }
        if d.ghost != 0 {
            DestroyWindow(d.ghost);
        }
        if d.icon != 0 {
            DestroyIcon(d.icon);
        }
    }
}

/// Abandon a drag (capture lost, Esc...).
pub fn cancel() {
    if let Some(d) = DRAG.with(|d| d.borrow_mut().take()) {
        let active = d.active;
        finish(d);
        if active {
            repaint();
            crate::flyouts::overflow_refresh();
        }
    }
}

/// --shell-test: show `key` as being dragged (ghost at the cursor, no capture).
pub fn test_begin(hwnd: HWND, key: &str, icon: HICON) {
    press(hwnd, key, icon, cursor_pos());
    let ghost = make_ghost();
    DRAG.with(|d| {
        if let Some(d) = d.borrow_mut().as_mut() {
            d.active = true;
            d.ghost = ghost;
        }
    });
    crate::flyouts::overflow_refresh();
    repaint();
}
/// --shell-test: set the drop target shown while dragging.
pub fn test_target(t: Option<(bool, usize)>) {
    DRAG.with(|d| {
        if let Some(d) = d.borrow_mut().as_mut() {
            d.target = t;
        }
    });
    repaint();
}

/// Save the new arrangement.
pub(crate) fn drop_icon(key: &str, to_hidden: bool, index: usize) {
    let keys: Vec<String> = crate::taskbar::with(|s| s.tray.visible().map(|(_, i)| i.key.clone()).collect()).unwrap_or_default();
    let cfg = config::snapshot();
    let refs: Vec<&str> = keys.iter().map(|k| k.as_str()).collect();
    let (bar, ovf) = arrange(&refs, &cfg.tray_shown, &cfg.tray_hidden, cfg.tray_new_hidden);
    let displayed: Vec<String> = if to_hidden { ovf } else { bar }.into_iter().map(|i| keys[i].clone()).collect();
    let key = key.to_string();
    config::update(move |c| move_key(&mut c.tray_shown, &mut c.tray_hidden, &key, to_hidden, index, &displayed));
}

// ------------------------------------------------------------------ drag ghost

fn ghost_size() -> i32 {
    let dpi = GEO.with(|g| g.borrow().bar);
    sc(36, if dpi != 0 { dpi_of(dpi) } else { 96 })
}

struct Ghost;
impl Wnd for Ghost {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let t = gfx::theme();
                    gfx::fill(dc, &r, t.flyout);
                    gfx::round_frame(dc, &r, r.right / 3, t.border);
                    let icon = DRAG.with(|d| d.borrow().as_ref().map(|d| d.icon)).unwrap_or(0);
                    let ip = r.right * 4 / 9;
                    if icon != 0 {
                        crate::thumbs::draw_hicon(dc, icon, (r.right - ip) / 2, (r.bottom - ip) / 2, ip);
                    }
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_NCHITTEST => Some(-1), // HTTRANSPARENT
            _ => None,
        }
    }
}

fn make_ghost() -> HWND {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Ghost>("BS_TrayGhost", 0, IDC_ARROW));
    let s = ghost_size();
    let h = create_window(Ghost, "BS_TrayGhost", "", WS_POPUP, WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, s, s, 0);
    if h != 0 {
        unsafe {
            SetLayeredWindowAttributes(h, 0, 225, LWA_ALPHA_);
            let rgn = CreateRoundRectRgn(0, 0, s + 1, s + 1, s / 3, s / 3);
            SetWindowRgn(h, rgn, 0);
        }
    }
    h
}

const LWA_ALPHA_: u32 = 2;
