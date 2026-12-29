//! A panel a plugin adds to the taskbar (`"place": "taskbar"`): its icon is beside ours, and the
//! panel slides out from under the taskbar like the others, as large as what is in it needs
//! (panelview.rs draws that).
use crate::audio::apps::AppList;
use crate::gfx::{self, sc, Fonts};
use crate::panelview::{bg_color, Act, View};
use crate::plugins::panels::{self, Def, Key, Place};
use crate::popmenu;
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use std::cell::{Cell, RefCell};
use std::time::Instant;

const CLASS: &str = "BS_PluginPanel";
const HEADER_H: i32 = 48;
/// The plugin gets this long to say what is in the panel before it opens without.
const PATIENCE_MS: u32 = 1500;
const T_WAIT: usize = 1;
const T_APPS: usize = 2;
const T_METER: usize = 3;

thread_local! {
    static OPEN: Cell<HWND> = const { Cell::new(0) };
    /// The one closed last, and when: a click on its icon closes it (losing the focus) and mustn't
    /// open it again.
    static CLOSED: RefCell<Option<(Key, Instant)>> = const { RefCell::new(None) };
    static SHOWN: RefCell<Option<Key>> = const { RefCell::new(None) };
}

struct Panel {
    hwnd: HWND,
    def: Def,
    anchor: RECT,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    view: View,
    apps: AppList,
    /// It slid out (before that it waits for the content, to know its size).
    shown: bool,
    in_menu: bool,
    ticks: u32,
}

pub fn is_open() -> bool {
    OPEN.with(|o| o.get()) != 0
}
/// The panel of this icon is open.
pub fn shows(key: &Key) -> bool {
    is_open() && SHOWN.with(|s| s.borrow().as_ref() == Some(key))
}
pub fn close() {
    let h = OPEN.with(|o| o.get());
    if h != 0 {
        unsafe { SendMessageW(h, WM_CLOSE, 0, 0) };
    }
}

/// A click on the icon at `anchor` (on the screen).
pub fn toggle(anchor: RECT, def: Def) {
    let same = shows(&def.key);
    close();
    if same || CLOSED.with(|c| c.borrow().as_ref().is_some_and(|(k, at)| *k == def.key && at.elapsed().as_millis() < 300)) {
        CLOSED.with(|c| *c.borrow_mut() = None);
        return;
    }
    crate::quick::close();
    crate::flyouts::close_any();
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Panel>(CLASS, CS_DBLCLKS, IDC_ARROW));
    let m = unsafe { MonitorFromPoint(POINT { x: (anchor.left + anchor.right) / 2, y: (anchor.top + anchor.bottom) / 2 }, MONITOR_DEFAULTTOPRIMARY) };
    let dpi = taskbar::monitor_dpi(m);
    let mut apps = AppList::new();
    apps.rebuild();
    let (key, title) = (def.key.clone(), def.title.clone());
    let p = Panel { hwnd: 0, view: View::new(key.clone(), dpi, true), def, anchor, dpi, fonts: Fonts::new(dpi), bb: Default::default(), apps, shown: false, in_menu: false, ticks: 0 };
    let hwnd = create_window(p, CLASS, &title, WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, 0, 0, 1, 1, 0);
    if hwnd == 0 {
        return;
    }
    OPEN.with(|o| o.set(hwnd));
    SHOWN.with(|s| *s.borrow_mut() = Some(key.clone()));
    panels::open(&key, Place::Taskbar, hwnd);
    unsafe { SetTimer(hwnd, T_WAIT, PATIENCE_MS, std::ptr::null()) };
    taskbar::repaint_all();
}

impl Panel {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    /// Its place on the screen, for what is in it now.
    fn place(&self) -> RECT {
        let (cx, cy) = ((self.anchor.left + self.anchor.right) / 2, (self.anchor.top + self.anchor.bottom) / 2);
        let wa = taskbar::usable_area(unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTOPRIMARY) });
        let gap = self.s(12);
        let (w, h) = self.view.wanted(gfx::width(&wa) - 2 * gap, &self.apps);
        let h = (h + self.s(HEADER_H)).min(gfx::height(&wa) - 2 * gap);
        let (x, y) = taskbar::popup_origin(&self.anchor, w, h, gap);
        gfx::rcw(x, y, w, h)
    }
    fn fit(&mut self) {
        let (r, now) = (self.place(), window_rect(self.hwnd));
        let (w, h) = (gfx::width(&r), gfx::height(&r));
        if self.shown && now.left == r.left && now.top == r.top && now.right == r.right && now.bottom == r.bottom {
            return;
        }
        unsafe {
            let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, self.s(16), self.s(16));
            if self.shown {
                crate::slide::set_shape(self.hwnd, rgn);
            } else {
                SetWindowRgn(self.hwnd, rgn, 0);
            }
            SetWindowPos(self.hwnd, 0, r.left, r.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    fn show(&mut self) {
        if self.shown {
            return;
        }
        self.fit();
        self.shown = true;
        unsafe {
            KillTimer(self.hwnd, T_WAIT);
            crate::slide::open(self.hwnd);
            ShowWindow(self.hwnd, SW_SHOW);
            SetTimer(self.hwnd, T_APPS, 500, std::ptr::null());
            SetTimer(self.hwnd, T_METER, 50, std::ptr::null());
        }
        force_foreground(self.hwnd);
    }
    /// Does anything in it show apps?
    fn wants_apps(&self) -> bool {
        self.view.content().is_some_and(|c| c.sections.iter().flat_map(|s| &s.items).any(|i| !i.apps.is_empty()))
    }

    fn draw(&mut self, dc: HDC, w: i32, h: i32) {
        let t = gfx::theme();
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        gfx::fill(dc, &gfx::rc(0, 0, w, h), bg_color(&t));
        let (title, badge) = self.view.content().map(|c| (c.title.clone(), c.badge.clone())).unwrap_or_default();
        crate::panelview::panel_icon(dc, &self.def, self.fonts.icon, &gfx::rc(s(14), s(8), s(38), s(40)), s(20), t.accent);
        let mut right = w - s(14);
        if !badge.is_empty() {
            let bw = gfx::measure(dc, self.fonts.small, &badge) + s(16);
            let r = gfx::rc(right - bw, s(14), right, s(34));
            gfx::round_fill(dc, &r, s(10), gfx::blend(t.accent, bg_color(&t), 0.18));
            gfx::text(dc, &badge, &r, t.text, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            right = r.left - s(8);
        }
        gfx::label(dc, if title.is_empty() { &self.def.title } else { &title }, &gfx::rc(s(46), s(8), right, s(40)), t.text, self.fonts.title);
        gfx::hline(dc, 0, w, s(HEADER_H) - 1, t.border);
        self.view.draw(dc, &gfx::rc(0, s(HEADER_H), w, h), &self.fonts, &t, &self.apps);
        gfx::round_frame(dc, &gfx::rc(0, 0, w, h), s(8), t.border);
    }
}

impl Wnd for Panel {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                self.hwnd = hwnd;
                crate::app::register(hwnd);
                None
            }
            panels::WM_APP_PANEL => {
                if self.view.news(wp) {
                    if wp == 0 {
                        if self.shown && !self.view.busy() {
                            self.fit();
                        }
                        self.show();
                    }
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    self.draw(dc, r.right, r.bottom);
                    self.bb.present(wdc, &ps.rcPaint);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_ACTIVATE => {
                if loword(wp) == 0 && self.shown && !self.in_menu {
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
                None
            }
            WM_TIMER => {
                match wp {
                    T_WAIT => self.show(),
                    T_APPS if !self.view.busy() && !self.in_menu && self.wants_apps() => {
                        self.ticks += 1;
                        if self.ticks % 8 == 0 {
                            self.apps.refresh_devices();
                        }
                        self.apps.rebuild();
                        self.fit();
                        invalidate(hwnd);
                    }
                    T_METER if !self.view.busy() && !self.in_menu => {
                        if self.apps.update_meters() {
                            invalidate(hwnd);
                        }
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                if self.view.mouse(x_of(lp), y_of(lp), &mut self.apps) {
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if !self.view.busy() {
                    self.view.leave();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if self.view.down(x_of(lp), y_of(lp), msg == WM_LBUTTONDBLCLK, &mut self.apps) {
                    unsafe { SetCapture(hwnd) };
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                let act = self.view.up(x_of(lp), y_of(lp), &mut self.apps);
                unsafe { ReleaseCapture() };
                if let Act::Menu(mut ask) = act {
                    let items = std::mem::take(&mut ask.menu);
                    let mut p = POINT { x: ask.at.left, y: ask.at.bottom + self.s(2) };
                    unsafe { ClientToScreen(hwnd, &mut p) };
                    self.in_menu = true;
                    let id = popmenu::track(hwnd, p.x, p.y, items, &mut |_| vec![], false);
                    self.in_menu = false;
                    self.view.chosen(&ask, id);
                    if unsafe { GetForegroundWindow() } != hwnd {
                        // the click that ended the menu was somewhere else
                        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd {
                    self.view.leave();
                }
                None
            }
            WM_MOUSEWHEEL => {
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                self.view.wheel(p.x, p.y, (hiword(wp) as i16) as i32, &mut self.apps);
                invalidate(hwnd);
                Some(0)
            }
            WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            crate::slide::WM_PICTURE => {
                let r = client_rect(hwnd);
                self.draw(wp as HDC, r.right, r.bottom);
                Some(0)
            }
            crate::slide::WM_ARRIVED => {
                crate::slide::arrived(hwnd);
                Some(0)
            }
            m if m == crate::app::WM_APP_THEME || m == crate::app::WM_APP_CONFIG => {
                invalidate(hwnd);
                Some(0)
            }
            m if m == crate::plugins::WM_APP_PLUGINS => {
                // turned off, or its panel is somewhere else now
                if wp & crate::plugins::what::PANELS != 0 {
                    match panels::at(Place::Taskbar).into_iter().find(|d| d.key == self.def.key) {
                        Some(d) => {
                            // (it may have another icon)
                            self.def = d;
                            invalidate(hwnd);
                        }
                        None => unsafe {
                            PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        },
                    }
                }
                Some(0)
            }
            WM_CLOSE => {
                if OPEN.with(|o| o.get()) != hwnd {
                    return Some(0); // already closing
                }
                OPEN.with(|o| o.set(0));
                CLOSED.with(|c| *c.borrow_mut() = Some((self.def.key.clone(), Instant::now())));
                panels::close(&self.def.key, hwnd);
                crate::app::unregister(hwnd);
                if self.shown {
                    crate::slide::close(hwnd);
                }
                taskbar::repaint_all();
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            _ => None,
        }
    }
}
