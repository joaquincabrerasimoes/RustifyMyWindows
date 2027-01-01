//! Alt+Tab when Rusty Shell is not running.
use crate::gfx::{self, sc, BackBuf, Fonts};
use crate::quick::pal;
use crate::sys::*;
use crate::util::{self, Wnd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const CLASS: &str = "RustySwitcher";
pub const NEXT: usize = 110;
pub const PREV: usize = 111;
pub const RELEASE: usize = 112;
pub const CANCEL: usize = 113;
pub const STICKY: usize = 114;
pub const LEFT: usize = 115;
pub const RIGHT: usize = 116;
pub const UP: usize = 117;
pub const DOWN: usize = 118;
pub const CHOOSE: usize = 119;
pub const CLOSE: usize = 120;
pub const WIN_TAB: usize = 121;
const TIMER: usize = 1;
const WATCH: usize = 2;
const CARD_W: i32 = 220;
const CARD_H: i32 = 166;
const PAD: i32 = 16;
const GAP: i32 = 10;
static ENABLED: AtomicBool = AtomicBool::new(true);
/// Alt is held and Tab was pressed with it.
static TAKING: AtomicBool = AtomicBool::new(false);
static OPEN: AtomicBool = AtomicBool::new(false);
static RECENT: Mutex<Vec<HWND>> = Mutex::new(Vec::new());

pub fn set(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
    if !on {
        TAKING.store(false, Ordering::Relaxed);
    }
}
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}
fn post(cmd: usize) {
    unsafe { PostMessageW(crate::taskbar::primary(), crate::taskbar::WM_SHELL_CMD, cmd, 0) };
}
/// Called from the low-level hook: nothing here may wait. Whether Alt is held comes with the key itself, because
/// the release of one may have gone to a program run as administrator, which we don't see.
pub fn key(vk: u32, down: bool, flags: u32) -> bool {
    if !ENABLED.load(Ordering::Relaxed) {
        return false;
    }
    if matches!(vk, 0xA4 | 0xA5 | 0x12) && !down {
        if TAKING.swap(false, Ordering::Relaxed) {
            post(RELEASE);
        }
        return false;
    }
    let held = |k: i32| unsafe { GetAsyncKeyState(k) } < 0;
    let alt = flags & 0x20 /*LLKHF_ALTDOWN*/ != 0;
    if vk == VK_TAB && alt && !held(0x5B) && !held(0x5C) {
        if down {
            if !TAKING.swap(true, Ordering::Relaxed) {
                // the program in front saw Alt, but won't see Tab: Alt alone would open its menu
                unsafe {
                    keybd_event(0xE8, 0, 0, crate::shell::OWN_INPUT);
                    keybd_event(0xE8, 0, 2 /*KEYEVENTF_KEYUP*/, crate::shell::OWN_INPUT);
                }
            }
            post(if held(VK_CONTROL) {
                STICKY
            } else if held(VK_SHIFT) {
                PREV
            } else {
                NEXT
            });
        }
        return true;
    }
    if OPEN.load(Ordering::Relaxed) || TAKING.load(Ordering::Relaxed) && alt {
        let cmd = match vk {
            VK_ESCAPE => CANCEL,
            VK_LEFT => LEFT,
            VK_RIGHT => RIGHT,
            VK_UP => UP,
            VK_DOWN => DOWN,
            VK_RETURN => CHOOSE,
            VK_DELETE => CLOSE,
            _ => 0,
        };
        if cmd != 0 {
            if down {
                post(cmd);
            }
            return true;
        }
    }
    false
}
pub fn note_foreground(h: HWND) {
    if h == 0 || !crate::taskbar::is_task_window(h) {
        return;
    }
    let mut r = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    r.retain(|&x| x != h);
    r.insert(0, h);
    r.truncate(128);
}

use crate::preview::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES,
};
struct Card {
    /// The window with the button on the taskbar, and what is shown of it: its dialog, when it has one open.
    task: HWND,
    hwnd: HWND,
    title: String,
    icon: HICON,
    thumb: isize,
    minimized: bool,
}
struct Panel {
    cards: Vec<Card>,
    selected: usize,
    page: usize,
    cols: usize,
    per_page: usize,
    dpi: u32,
    w: i32,
    h: i32,
    sticky: bool,
    shown: bool,
    /// Where the mouse was: what opens under it isn't chosen until it moves.
    mouse: POINT,
    bb: BackBuf,
    fonts: Fonts,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.clear_thumbs();
        OPEN.store(false, Ordering::Relaxed);
        PANEL.with(|cell| cell.set(0));
    }
}
impl Panel {
    fn clear_thumbs(&mut self) {
        for c in &mut self.cards {
            if c.thumb != 0 {
                unsafe {
                    DwmUnregisterThumbnail(c.thumb);
                }
                c.thumb = 0;
            }
        }
    }
    fn slot(&self, i: usize) -> RECT {
        let n = i - self.page * self.per_page;
        let x = sc(PAD + (n % self.cols) as i32 * (CARD_W + GAP), self.dpi);
        let y = sc(PAD + (n / self.cols) as i32 * (CARD_H + GAP), self.dpi);
        gfx::rc(x, y, x + sc(CARD_W, self.dpi), y + sc(CARD_H, self.dpi))
    }
    fn sync_thumbs(&mut self, hwnd: HWND) {
        self.clear_thumbs();
        if !self.shown {
            return;
        }
        for i in self.page * self.per_page..((self.page + 1) * self.per_page).min(self.cards.len()) {
            if self.cards[i].minimized {
                continue;
            }
            let r = self.slot(i);
            let inset = sc(8, self.dpi);
            let area = gfx::rc(r.left + inset, r.top + inset, r.right - inset, r.bottom - sc(40, self.dpi));
            let mut thumb = 0;
            unsafe {
                if DwmRegisterThumbnail(hwnd, self.cards[i].hwnd, &mut thumb) != 0 || thumb == 0 {
                    continue;
                }
                let mut size = SIZE::default();
                if DwmQueryThumbnailSourceSize(thumb, &mut size) == 0 && size.cx > 0 && size.cy > 0 {
                    let aw = area.right - area.left;
                    let ah = area.bottom - area.top;
                    let scale = (aw as f64 / size.cx as f64).min(ah as f64 / size.cy as f64);
                    let tw = (size.cx as f64 * scale) as i32;
                    let th = (size.cy as f64 * scale) as i32;
                    let dest = gfx::rc(
                        area.left + (aw - tw) / 2,
                        area.top + (ah - th) / 2,
                        area.left + (aw + tw) / 2,
                        area.top + (ah + th) / 2,
                    );
                    let props = DWM_THUMBNAIL_PROPERTIES {
                        dwFlags: 1 | 4 | 8,
                        rcDestination: dest,
                        rcSource: gfx::rc(0, 0, 0, 0),
                        opacity: 255,
                        fVisible: 1,
                        fSourceClientAreaOnly: 0,
                    };
                    DwmUpdateThumbnailProperties(thumb, &props);
                }
            }
            self.cards[i].thumb = thumb;
        }
    }
    fn draw(&self, dc: HDC) {
        let theme = gfx::theme();
        let colors = pal(&theme);
        gfx::fill(dc, &gfx::rc(0, 0, self.w, self.h), colors.card);
        for i in self.page * self.per_page..((self.page + 1) * self.per_page).min(self.cards.len()) {
            let r = self.slot(i);
            let c = &self.cards[i];
            gfx::round_fill(
                dc,
                &r,
                sc(8, self.dpi),
                if i == self.selected { colors.on_hover } else { colors.tile },
            );
            gfx::round_frame(
                dc,
                &r,
                sc(8, self.dpi),
                if i == self.selected { colors.on } else { colors.tile_border },
            );
            if c.hwnd == 0 && !c.minimized {
                let edge = sc(10, self.dpi);
                let preview = gfx::rc(r.left + edge, r.top + edge, r.right - edge, r.bottom - sc(42, self.dpi));
                gfx::round_fill(
                    dc,
                    &preview,
                    sc(5, self.dpi),
                    if i % 2 == 0 { theme.surface } else { theme.sidebar },
                );
                gfx::fill(
                    dc,
                    &gfx::rc(
                        preview.left + edge,
                        preview.top + edge,
                        preview.right - edge,
                        preview.top + sc(28, self.dpi),
                    ),
                    colors.on_hover,
                );
                gfx::fill(
                    dc,
                    &gfx::rc(
                        preview.left + edge,
                        preview.top + sc(48, self.dpi),
                        preview.right - sc(48, self.dpi),
                        preview.top + sc(56, self.dpi),
                    ),
                    theme.dim,
                );
                gfx::fill(
                    dc,
                    &gfx::rc(
                        preview.left + edge,
                        preview.top + sc(66, self.dpi),
                        preview.right - sc(80, self.dpi),
                        preview.top + sc(73, self.dpi),
                    ),
                    theme.border,
                );
            }
            if c.minimized && c.icon != 0 {
                let size = sc(48, self.dpi);
                crate::thumbs::draw_hicon(dc, c.icon, (r.left + r.right - size) / 2, r.top + sc(38, self.dpi), size);
            } else if c.minimized {
                let size = sc(48, self.dpi);
                fallback_icon(
                    dc,
                    (r.left + r.right - size) / 2,
                    r.top + sc(38, self.dpi),
                    size,
                    if i == self.selected { colors.on_text } else { colors.on },
                );
            }
            if c.icon != 0 {
                crate::thumbs::draw_hicon(dc, c.icon, r.left + sc(9, self.dpi), r.bottom - sc(30, self.dpi), sc(18, self.dpi));
            } else {
                fallback_icon(
                    dc,
                    r.left + sc(9, self.dpi),
                    r.bottom - sc(30, self.dpi),
                    sc(18, self.dpi),
                    if i == self.selected { colors.on_text } else { colors.on },
                );
            }
            let text = gfx::rc(
                r.left + sc(34, self.dpi),
                r.bottom - sc(34, self.dpi),
                r.right - sc(8, self.dpi),
                r.bottom - sc(8, self.dpi),
            );
            gfx::text(
                dc,
                &c.title,
                &text,
                if i == self.selected { colors.on_text } else { theme.text },
                self.fonts.ui,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS,
            );
        }
        if self.cards.len() > self.per_page {
            let label = format!("{} / {}", self.page + 1, self.cards.len().div_ceil(self.per_page));
            gfx::text(
                dc,
                &label,
                &gfx::rc(0, self.h - sc(22, self.dpi), self.w, self.h),
                theme.dim,
                self.fonts.small,
                DT_CENTER | DT_SINGLELINE,
            );
        }
    }
    fn select(&mut self, hwnd: HWND, i: usize) {
        if self.cards.is_empty() {
            return;
        }
        self.selected = i % self.cards.len();
        let page = self.selected / self.per_page;
        if page != self.page {
            self.page = page;
            self.sync_thumbs(hwnd);
        }
        util::invalidate(hwnd);
    }
    fn step(&mut self, hwnd: HWND, delta: isize) {
        self.select(hwnd, advance(self.selected, self.cards.len(), delta));
    }
    fn finish(&mut self, hwnd: HWND, choose: bool) {
        let target = if choose {
            self.cards.get(self.selected).map_or(0, |c| c.task)
        } else {
            0
        };
        self.clear_thumbs();
        self.shown = false;
        OPEN.store(false, Ordering::Relaxed);
        TAKING.store(false, Ordering::Relaxed);
        unsafe {
            DestroyWindow(hwnd);
        }
        if target != 0 {
            activate(target);
        }
    }
    fn close_selected(&mut self, hwnd: HWND) {
        if self.cards.is_empty() {
            return;
        }
        let c = self.cards.remove(self.selected);
        if c.thumb != 0 {
            unsafe {
                DwmUnregisterThumbnail(c.thumb);
            }
        }
        unsafe {
            PostMessageW(c.hwnd, WM_CLOSE, 0, 0);
        }
        if self.cards.is_empty() {
            self.finish(hwnd, false);
            return;
        }
        self.selected = self.selected.min(self.cards.len() - 1);
        self.page = self.selected / self.per_page;
        self.sync_thumbs(hwnd);
        util::invalidate(hwnd);
    }
}
fn fallback_icon(dc: HDC, x: i32, y: i32, size: i32, color: COLORREF) {
    let r = gfx::rc(x, y, x + size, y + size);
    gfx::round_frame(dc, &r, (size / 7).max(1), color);
    let top = (size / 4).max(1);
    gfx::fill(dc, &gfx::rc(x + top, y + top, x + size - top, y + top + (size / 10).max(1)), color);
}
fn activate(h: HWND) {
    if unsafe { IsWindow(h) } == 0 {
        return;
    }
    crate::taskbar::activate_window(h);
    note_foreground(h);
}
/// On the screen; only the one that stays open without a key held takes the focus.
fn show(hwnd: HWND, p: &mut Panel) {
    p.shown = true;
    unsafe {
        KillTimer(hwnd, TIMER);
        ShowWindow(hwnd, if p.sticky { SW_SHOW } else { SW_SHOWNOACTIVATE });
        SetTimer(hwnd, WATCH, 50, std::ptr::null());
    }
    if p.sticky {
        util::force_foreground(hwnd);
    }
    p.sync_thumbs(hwnd);
}
fn advance(index: usize, count: usize, delta: isize) -> usize {
    if count == 0 {
        0
    } else {
        (index as isize + delta).rem_euclid(count as isize) as usize
    }
}
#[cfg(test)]
mod tests {
    use super::advance;
    #[test]
    fn cycle_wraps_both_ways() {
        assert_eq!(advance(0, 4, -1), 3);
        assert_eq!(advance(3, 4, 1), 0);
        assert_eq!(advance(2, 4, 4), 2);
    }
    #[test]
    fn empty_cycle_is_safe() {
        assert_eq!(advance(0, 0, 1), 0);
    }
}
fn hit(p: &Panel, lp: isize) -> Option<usize> {
    let x = lp as i16 as i32;
    let y = (lp >> 16) as i16 as i32;
    (p.page * p.per_page..((p.page + 1) * p.per_page).min(p.cards.len())).find(|&i| gfx::hit(&p.slot(i), x, y))
}
impl Wnd for Panel {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        match msg {
            WM_TIMER if wp == TIMER => {
                unsafe {
                    KillTimer(hwnd, TIMER);
                }
                if !self.sticky && unsafe { GetAsyncKeyState(VK_MENU) } >= 0 {
                    self.finish(hwnd, true);
                    return Some(0);
                }
                show(hwnd, self);
                Some(0)
            }
            WM_TIMER if wp == WATCH => {
                if !self.sticky && unsafe { GetAsyncKeyState(VK_MENU) } >= 0 {
                    self.finish(hwnd, true);
                }
                Some(0)
            }
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, _| self.draw(dc));
                self.bb = bb;
                Some(0)
            }
            WM_KILLFOCUS if self.shown => {
                self.finish(hwnd, false);
                Some(0)
            }
            WM_MOUSEACTIVATE if !self.sticky => Some(MA_NOACTIVATE),
            WM_MOUSEMOVE if self.shown => {
                let at = util::cursor_pos();
                if (at.x, at.y) == (self.mouse.x, self.mouse.y) {
                    return Some(0);
                }
                self.mouse = at;
                if let Some(i) = hit(self, lp) {
                    self.select(hwnd, i);
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if let Some(i) = hit(self, lp) {
                    self.select(hwnd, i);
                    self.finish(hwnd, true);
                }
                Some(0)
            }
            WM_MBUTTONUP => {
                if let Some(i) = hit(self, lp) {
                    self.select(hwnd, i);
                    self.close_selected(hwnd);
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                self.step(hwnd, if (wp as i32) < 0 { 1 } else { -1 });
                Some(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if self.sticky => {
                match wp as u32 {
                    VK_TAB if unsafe { GetAsyncKeyState(VK_SHIFT) } < 0 => self.step(hwnd, -1),
                    VK_TAB | VK_RIGHT | VK_DOWN => self.step(hwnd, 1),
                    VK_LEFT | VK_UP => self.step(hwnd, -1),
                    VK_RETURN => self.finish(hwnd, true),
                    VK_ESCAPE => self.finish(hwnd, false),
                    VK_DELETE => self.close_selected(hwnd),
                    _ => {}
                }
                Some(0)
            }
            WM_CLOSE => {
                self.finish(hwnd, false);
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            _ => None,
        }
    }
}
thread_local! { static PANEL: std::cell::Cell<HWND> = const { std::cell::Cell::new(0) }; }
fn state(hwnd: HWND) -> Option<&'static mut Panel> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Panel;
    unsafe { ptr.as_mut() }
}
pub fn command(cmd: usize) {
    PANEL.with(|cell| {
        let hwnd = cell.get();
        if hwnd != 0 && unsafe { IsWindow(hwnd) } != 0 {
            if let Some(p) = state(hwnd) {
                match cmd {
                    RELEASE if !p.sticky => p.finish(hwnd, true),
                    CANCEL => p.finish(hwnd, false),
                    CHOOSE => p.finish(hwnd, true),
                    CLOSE => p.close_selected(hwnd),
                    NEXT | STICKY => {
                        if cmd == STICKY && !p.sticky {
                            p.sticky = true;
                            show(hwnd, p);
                        }
                        p.step(hwnd, 1);
                    }
                    PREV => p.step(hwnd, -1),
                    LEFT => p.step(hwnd, -1),
                    RIGHT => p.step(hwnd, 1),
                    UP => p.step(hwnd, -(p.cols as isize)),
                    DOWN => p.step(hwnd, p.cols as isize),
                    // a second time closes it
                    WIN_TAB if p.sticky => p.finish(hwnd, false),
                    WIN_TAB => {
                        p.sticky = true;
                        show(hwnd, p);
                    }
                    _ => {}
                }
                return;
            }
        }
        if !matches!(cmd, NEXT | PREV | STICKY | WIN_TAB) || !ENABLED.load(Ordering::Relaxed) {
            return;
        }
        let cards = collect();
        if cards.is_empty() {
            return;
        }
        let mi = util::monitor_info_in_use();
        let work = mi.rcWork;
        let center = POINT { x: (work.left + work.right) / 2, y: (work.top + work.bottom) / 2 };
        let dpi = crate::taskbar::monitor_dpi(unsafe { MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST) });
        // with nothing of these in front (the desktop is), the first one is the one to go to
        let front = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
        let second = front != 0 && unsafe { GetAncestor(cards[0].task, GA_ROOTOWNER) } == front;
        let max_cols = ((work.right - work.left - sc(2 * PAD, dpi)) / sc(CARD_W + GAP, dpi)).max(1) as usize;
        let cols = cards.len().min(4).min(max_cols);
        let max_rows = ((work.bottom - work.top - sc(2 * PAD + 22, dpi)) / sc(CARD_H + GAP, dpi)).max(1) as usize;
        let per_page = (cols * max_rows.min(3)).min(12).max(1);
        let rows = cards.len().min(per_page).div_ceil(cols);
        let w = sc(2 * PAD + cols as i32 * CARD_W + (cols - 1) as i32 * GAP, dpi);
        let h = sc(
            2 * PAD + rows as i32 * CARD_H + (rows - 1) as i32 * GAP + if cards.len() > per_page { 22 } else { 0 },
            dpi,
        );
        let x = work.left + (work.right - work.left - w) / 2;
        let y = work.top + (work.bottom - work.top - h) / 2;
        util::register_class::<Panel>(CLASS, 0, IDC_ARROW);
        let p = Panel {
            selected: if cmd == PREV {
                cards.len() - 1
            } else if cmd == WIN_TAB {
                0
            } else {
                usize::from(second).min(cards.len() - 1)
            },
            cards,
            page: 0,
            cols,
            per_page,
            dpi,
            w,
            h,
            sticky: matches!(cmd, STICKY | WIN_TAB),
            shown: false,
            mouse: util::cursor_pos(),
            bb: BackBuf::default(),
            fonts: Fonts::new(dpi),
        };
        let hwin = util::create_window(p, CLASS, "", WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW, x, y, w, h, 0);
        if hwin == 0 {
            return;
        }
        cell.set(hwin);
        OPEN.store(true, Ordering::Relaxed);
        crate::taskbar::keep_above(hwin);
        unsafe {
            let (round, line): (u32, u32) = (2, gfx::theme().border);
            DwmSetWindowAttribute(hwin, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const u32 as *const std::ffi::c_void, 4);
            DwmSetWindowAttribute(hwin, 34 /*DWMWA_BORDER_COLOR*/, &line as *const u32 as *const std::ffi::c_void, 4);
        }
        if cmd == WIN_TAB || cmd == STICKY {
            if let Some(p) = state(hwin) {
                show(hwin, p);
            }
        } else {
            unsafe {
                SetTimer(hwin, TIMER, 80, std::ptr::null());
            }
        }
    });
}
fn collect() -> Vec<Card> {
    unsafe extern "system" fn add(h: HWND, lp: isize) -> BOOL {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| add_one(h, lp))).unwrap_or(0)
    }
    unsafe fn add_one(h: HWND, lp: isize) -> BOOL {
        let out = &mut *(lp as *mut Vec<Card>);
        if !crate::taskbar::is_task_window(h) {
            return 1;
        }
        let root = GetAncestor(h, GA_ROOTOWNER);
        let popup = GetLastActivePopup(root);
        let target = if popup != 0 && IsWindowVisible(popup) != 0 { popup } else { h };
        if out.iter().any(|c| c.hwnd == target) {
            return 1;
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(target, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        out.push(Card {
            task: h,
            hwnd: target,
            title,
            icon: 0,
            thumb: 0,
            minimized: IsIconic(h) != 0,
        });
        1
    }
    let mut cards: Vec<Card> = Vec::new();
    unsafe {
        EnumWindows(add, &mut cards as *mut Vec<Card> as isize);
    }
    let recent = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    cards.sort_by_key(|c| recent.iter().position(|&h| h == c.task).unwrap_or(usize::MAX));
    drop(recent);
    for c in &mut cards {
        c.icon = crate::snap::icon_of(c.task);
    }
    cards
}
pub fn screenshots(dir: &str) {
    let _ = std::fs::create_dir_all(dir);
    for (dark, name) in [(true, "dark"), (false, "light")] {
        gfx::refresh_theme(Some(dark));
        let cards = (0..7)
            .map(|i| Card {
                task: 0,
                hwnd: 0,
                title: tf!("Example window {0}", i + 1),
                icon: 0,
                thumb: 0,
                minimized: i == 2,
            })
            .collect();
        let p = Panel {
            cards,
            selected: 1,
            page: 0,
            cols: 4,
            per_page: 8,
            dpi: 96,
            w: 950,
            h: 374,
            sticky: true,
            shown: false,
            mouse: POINT { x: 0, y: 0 },
            bb: BackBuf::default(),
            fonts: Fonts::new(96),
        };
        gfx::draw_to_png(&format!("{dir}\\switcher-{name}.png"), p.w, p.h, |dc, _| p.draw(dc));
    }
}
