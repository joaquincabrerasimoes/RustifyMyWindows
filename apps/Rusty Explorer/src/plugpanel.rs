//! A panel a plugin adds to the taskbar (`"place": "taskbar"`): its icon is beside ours, and the
//! panel slides out from under the taskbar like the others, as large as what is in it needs
//! (panelview.rs draws that).
//!
//! One the plugin declares as `pinnable` can be pinned, with the button in its header or by dragging it
//! away: then it stays on the screen where the user puts it (floating.rs), without the focus, until its
//! close button or its icon closes it. It is open again after a restart (`panel_pins` in the config).
//!
//! A widget (`"place": "widget"`) is one that is always pinned: without an icon and a header, it is there from when
//! its plugin declares it until the plugin takes it back or the user closes it, which the plugin is told.
use crate::audio::apps::AppList;
use crate::floating::{self, Corner, Float, Sizing, Spot};
use crate::gfx::{self, g, sc, Fonts};
use crate::panelview::{bg_color, Act, View};
use crate::plugins::panels::{self, Def, Key, Place};
use crate::popmenu::{self, Icon, PItem};
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use std::cell::RefCell;
use std::time::Instant;

const CLASS: &str = "BS_PluginPanel";
const HEADER_H: i32 = 48;
/// The plugin gets this long to say what is in the panel before it opens without.
const PATIENCE_MS: u32 = 1500;
const T_WAIT: usize = 1;
const T_APPS: usize = 2;
const T_METER: usize = 3;
/// The user closes one that is pinned.
const WM_BY_USER: u32 = WM_APP + 1;

thread_local! {
    static OPEN: RefCell<Vec<Open>> = const { RefCell::new(vec![]) };
    /// The one closed last, and when: a click on its icon closes it (losing the focus) and mustn't
    /// open it again.
    static CLOSED: RefCell<Option<(Key, Instant)>> = const { RefCell::new(None) };
    /// Widgets the user closed, which their plugins have not taken back yet.
    static GONE: RefCell<Vec<Key>> = const { RefCell::new(vec![]) };
}
/// In the menu of the right button, after what the plugin has in it.
const M_TOP: u32 = 60_001;
const M_CLOSE: u32 = 60_002;
const M_SETTINGS: u32 = 60_003;
#[derive(Clone)]
struct Open {
    hwnd: HWND,
    key: Key,
    pinned: bool,
}

/// The buttons in the header.
#[derive(Clone, Copy, PartialEq)]
enum Head {
    Pin,
    Close,
    Menu,
    Settings,
}

struct Panel {
    hwnd: HWND,
    def: Def,
    /// Its icon.
    anchor: RECT,
    /// Where the user put it, instead of beside the icon.
    spot: Option<Spot>,
    pinned: bool,
    /// Over the other windows. Only a pinned one can be under them.
    top: bool,
    /// The mouse is over it: a widget shows its buttons.
    inside: bool,
    float: Float,
    /// A corner is being dragged, and the scale the drawing had and has now.
    sizing: Option<(Sizing, f32, f32)>,
    heads: Vec<(RECT, Head)>,
    hot: Option<Head>,
    pressed: Option<Head>,
    tip: bool,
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

fn list() -> Vec<Open> {
    OPEN.with(|o| o.borrow().clone())
}
thread_local! {
    /// A menu of a panel is open, and whether the panel has to close after it.
    static MENU: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}
/// One that closes when it loses the focus is open.
pub fn is_open() -> bool {
    OPEN.with(|o| o.borrow().iter().any(|p| !p.pinned))
}
/// The panel of this icon is open.
pub fn shows(key: &Key) -> bool {
    OPEN.with(|o| o.borrow().iter().any(|p| p.key == *key))
}
/// Close the one that isn't pinned.
pub fn close() {
    for p in list().iter().filter(|p| !p.pinned) {
        unsafe { SendMessageW(p.hwnd, WM_CLOSE, 0, 0) };
    }
}

// ---- the pins, "is it open|place|plugin|panel"; 2 = open, but not over the other windows

struct Pin {
    open: bool,
    top: bool,
    spot: Spot,
}
fn read_pin(line: &str) -> Option<(Key, Pin)> {
    let mut p = line.splitn(4, '|');
    let (open, spot, plugin, id) = (p.next()?, p.next()?, p.next()?, p.next()?);
    Some((Key { plugin: plugin.into(), id: id.into() }, Pin { open: open != "0", top: open != "2", spot: Spot::parse(spot)? }))
}
fn pin_of(key: &Key) -> Option<Pin> {
    crate::config::get().panel_pins.iter().filter_map(|l| read_pin(l)).find(|(k, _)| k == key).map(|(_, p)| p)
}
/// Remember it; None: it isn't pinned any more.
fn save_pin(key: &Key, pin: Option<Pin>) {
    crate::config::update(|c| {
        c.panel_pins.retain(|l| read_pin(l).is_some_and(|(k, _)| k != *key));
        if let Some(p) = pin {
            c.panel_pins.push(format!("{}|{}|{}|{}", if !p.open { 0 } else if p.top { 1 } else { 2 }, p.spot.text(), key.plugin, key.id));
        }
    });
}
/// Open the widgets, and the pinned panels that were open, as soon as their plugins are there.
pub fn restore() {
    let widgets = panels::at(Place::Widget);
    GONE.with(|g| g.borrow_mut().retain(|k| widgets.iter().any(|d| d.key == *k)));
    for d in widgets {
        if !shows(&d.key) && !GONE.with(|g| g.borrow().contains(&d.key)) {
            open(RECT::default(), d);
        }
    }
    let pins: Vec<Key> = crate::config::get().panel_pins.iter().filter_map(|l| read_pin(l)).filter(|(_, p)| p.open).map(|(k, _)| k).collect();
    if pins.is_empty() {
        return;
    }
    for d in panels::at(Place::Taskbar) {
        if d.pinnable && pins.contains(&d.key) && !shows(&d.key) {
            open(RECT::default(), d);
        }
    }
}
/// A new widget goes to the first free place, down the right side of the main screen and then to the left.
fn free_place(w: i32, h: i32, dpi: u32) -> Spot {
    let a = taskbar::usable_area(taskbar::primary_monitor());
    let gap = sc(floating::MARGIN, dpi);
    let taken: Vec<RECT> = list().iter().filter(|p| p.pinned && unsafe { IsWindowVisible(p.hwnd) } != 0).map(|p| window_rect(p.hwnd)).collect();
    let mut x = a.right - gap - w;
    while x >= a.left + gap {
        let mut y = a.top + gap;
        while y + h <= a.bottom - gap {
            match taken.iter().filter(|r| r.left < x + w + gap && r.right + gap > x && r.top < y + h + gap && r.bottom + gap > y).map(|r| r.bottom).max() {
                None => return Spot::of(&gfx::rcw(x, y, w, h)),
                Some(bottom) => y = bottom + gap,
            }
        }
        x -= w + gap;
    }
    Spot::of(&gfx::rcw(a.right - gap - w, a.top + gap, w, h))
}

/// A click on the icon at `anchor` (on the screen).
pub fn toggle(anchor: RECT, def: Def) {
    if let Some(p) = list().into_iter().find(|p| p.key == def.key && p.pinned) {
        unsafe { SendMessageW(p.hwnd, WM_BY_USER, 0, 0) };
        return;
    }
    let same = shows(&def.key);
    close();
    if same || CLOSED.with(|c| c.borrow().as_ref().is_some_and(|(k, at)| *k == def.key && at.elapsed().as_millis() < 300)) {
        CLOSED.with(|c| *c.borrow_mut() = None);
        return;
    }
    crate::quick::close();
    crate::flyouts::close_any();
    open(anchor, def);
}
fn open(anchor: RECT, def: Def) {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Panel>(CLASS, CS_DBLCLKS, IDC_ARROW));
    let pin = pin_of(&def.key).filter(|_| def.pinnable);
    let top = pin.as_ref().is_none_or(|p| p.top);
    let spot = pin.map(|p| p.spot);
    let (widget, pinned) = (def.place == Place::Widget, spot.is_some() || def.place == Place::Widget);
    let m = match &spot {
        Some(s) => s.monitor(),
        None => unsafe { MonitorFromPoint(POINT { x: (anchor.left + anchor.right) / 2, y: (anchor.top + anchor.bottom) / 2 }, MONITOR_DEFAULTTOPRIMARY) },
    };
    if let Some(s) = spot.clone().filter(|_| pinned) {
        save_pin(&def.key, Some(Pin { open: true, top, spot: s }));
    }
    let dpi = taskbar::monitor_dpi(m);
    let mut apps = AppList::new();
    apps.rebuild();
    let (key, title, place) = (def.key.clone(), def.title.clone(), def.place);
    let p = Panel {
        hwnd: 0,
        view: View::new(key.clone(), dpi, true),
        def,
        anchor,
        spot,
        pinned,
        top,
        inside: false,
        float: Float::default(),
        sizing: None,
        heads: vec![],
        hot: None,
        pressed: None,
        tip: false,
        dpi,
        fonts: Fonts::new(dpi),
        bb: Default::default(),
        apps,
        shown: false,
        in_menu: false,
        ticks: 0,
    };
    let hwnd = create_window(p, CLASS, &title, WS_POPUP, WS_EX_TOOLWINDOW | if top { WS_EX_TOPMOST } else { 0 }, 0, 0, 1, 1, 0);
    if hwnd == 0 {
        return;
    }
    OPEN.with(|o| o.borrow_mut().push(Open { hwnd, key: key.clone(), pinned }));
    panels::open(&key, place, hwnd);
    unsafe { SetTimer(hwnd, T_WAIT, PATIENCE_MS, std::ptr::null()) };
    if !widget {
        taskbar::repaint_all();
    }
}

/// For the pictures of the guides: the panel an icon of its own opens, at 0, 0 of the DC, on its section `tab`. `place` is
/// told its size before it is drawn.
pub fn guide_draw(dc: HDC, most: i32, def: Def, content: panels::Content, apps: AppList, tab: usize, place: &mut dyn FnMut(i32, i32)) {
    let mut view = View::new(def.key.clone(), 96, true);
    view.set_content(content);
    view.set_tab(tab);
    let (w, h) = view.wanted(most, &apps);
    let mut p = Panel {
        hwnd: 0,
        view,
        def,
        anchor: RECT::default(),
        spot: None,
        pinned: false,
        top: true,
        inside: false,
        float: Float::default(),
        sizing: None,
        heads: vec![],
        hot: None,
        pressed: None,
        tip: false,
        dpi: 96,
        fonts: Fonts::new(96),
        bb: Default::default(),
        apps,
        shown: true,
        in_menu: false,
        ticks: 0,
    };
    let h = h + p.header();
    place(w, h);
    p.draw(dc, w, h);
}

impl Panel {
    fn widget(&self) -> bool {
        self.def.place == Place::Widget
    }
    /// (A panel without a window is a picture for the guides.)
    fn has_settings(&self) -> bool {
        self.hwnd == 0 || crate::plugins::has_settings(&self.def.key.plugin)
    }
    fn header(&self) -> i32 {
        if self.widget() { 0 } else { self.s(HEADER_H) }
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    /// Its place on the screen, for what is in it now.
    fn place(&self) -> RECT {
        if let Some(spot) = &self.spot {
            let wa = taskbar::usable_area(spot.monitor());
            let gap = self.s(floating::MARGIN);
            let (w, h) = self.view.wanted(gfx::width(&wa) - 2 * gap, &self.apps);
            return spot.rect(w, (h + self.header()).min(gfx::height(&wa) - 2 * gap));
        }
        let (cx, cy) = ((self.anchor.left + self.anchor.right) / 2, (self.anchor.top + self.anchor.bottom) / 2);
        let wa = taskbar::usable_area(unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTOPRIMARY) });
        let gap = self.s(12);
        let (w, h) = self.view.wanted(gfx::width(&wa) - 2 * gap, &self.apps);
        let h = (h + self.header()).min(gfx::height(&wa) - 2 * gap);
        let (x, y) = taskbar::popup_origin(&self.anchor, w, h, gap);
        gfx::rcw(x, y, w, h)
    }
    fn fit(&mut self) {
        // (it is fitted when it arrives)
        if self.float.moving() || self.sizing.is_some() {
            return;
        }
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
        if self.pinned && self.spot.is_none() {
            let wa = taskbar::usable_area(taskbar::primary_monitor());
            let (w, h) = self.view.wanted(gfx::width(&wa), &self.apps);
            let spot = free_place(w, h + self.header(), self.dpi);
            self.spot = Some(spot.clone());
            save_pin(&self.def.key, Some(Pin { open: true, top: self.top, spot }));
        }
        self.fit();
        self.shown = true;
        unsafe {
            KillTimer(self.hwnd, T_WAIT);
            if self.pinned {
                floating::show(self.hwnd, true);
            } else {
                crate::slide::open(self.hwnd);
                ShowWindow(self.hwnd, SW_SHOW);
            }
            SetTimer(self.hwnd, T_APPS, 500, std::ptr::null());
            SetTimer(self.hwnd, T_METER, 50, std::ptr::null());
        }
        if !self.pinned {
            force_foreground(self.hwnd);
        }
    }
    fn set_pinned(&mut self, on: bool) {
        if self.pinned == on || on && !self.def.pinnable || self.widget() {
            return;
        }
        self.pinned = on;
        let hwnd = self.hwnd;
        OPEN.with(|o| o.borrow_mut().iter_mut().filter(|p| p.hwnd == hwnd).for_each(|p| p.pinned = on));
        if on {
            self.keep_place();
            floating::show(hwnd, true);
        } else {
            // it stays where it is until it loses the focus; the next time it is beside its icon
            floating::forget(hwnd);
            save_pin(&self.def.key, None);
            self.set_top(true);
            force_foreground(hwnd);
        }
        invalidate(hwnd);
    }
    /// Where it is now is its place.
    fn keep_place(&mut self) {
        let spot = Spot::of(&window_rect(self.hwnd));
        self.spot = Some(spot.clone());
        if self.pinned {
            save_pin(&self.def.key, Some(Pin { open: true, top: self.top, spot }));
        }
    }
    fn set_top(&mut self, on: bool) {
        if self.top == on {
            return;
        }
        self.top = on;
        unsafe { SetWindowPos(self.hwnd, if on { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        if self.pinned {
            self.keep_place();
        }
    }
    /// Show a menu of the plugin, with ours after it when it is the one of the right button.
    fn menu(&mut self, mut ask: crate::panelview::Ask, at: POINT, ours: bool) {
        let hwnd = self.hwnd;
        let mut items = std::mem::take(&mut ask.menu);
        if ours {
            if !items.is_empty() {
                items.push(PItem::sep());
            }
            items.push(PItem::new(M_TOP, tr!("Always on top"), Icon::None).checked(self.top));
            if self.has_settings() {
                items.push(PItem::new(M_SETTINGS, tr!("Settings"), Icon::Glyph(g::SETTINGS)));
            }
            items.push(PItem::new(M_CLOSE, tr!("Close"), Icon::Glyph(g::CLOSE)));
        }
        crate::tooltip::hide();
        self.in_menu = true;
        MENU.set(Some(false));
        let id = popmenu::track(hwnd, at.x, at.y, items, &mut |_| vec![], false);
        self.in_menu = false;
        match id {
            Some(M_TOP) if ours => self.set_top(!self.top),
            Some(M_SETTINGS) if ours => crate::cpanel::open_plugin_settings(&self.def.key.plugin),
            Some(M_CLOSE) if ours => unsafe {
                PostMessageW(hwnd, WM_BY_USER, 0, 0);
            },
            _ => self.view.chosen(&ask, id),
        }
        if MENU.take() == Some(true) {
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
    }
    /// The display it is on may have another scale, or be gone.
    fn moved(&mut self) {
        if let Some(s) = &self.spot {
            let dpi = taskbar::monitor_dpi(s.monitor());
            if dpi != self.dpi {
                self.dpi = dpi;
                self.fonts = Fonts::new(dpi);
                self.view.set_dpi(dpi);
            }
        }
        self.fit();
        invalidate(self.hwnd);
    }
    fn head_at(&self, x: i32, y: i32) -> Option<Head> {
        self.heads.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| *h)
    }
    /// What the mouse is on says what it is.
    fn show_tip(&mut self) {
        let tip = match self.hot {
            Some(h) => {
                let settings = tf!("{0} settings", self.def.title);
                let text = match h {
                    Head::Settings => settings.as_str(),
                    Head::Close => tr!("Close"),
                    Head::Menu => tr!("More"),
                    Head::Pin if self.pinned => tr!("Unpin: it closes when you click somewhere else"),
                    Head::Pin => tr!("Keep it on the screen. You can also drag it away"),
                };
                self.heads.iter().find(|(_, x)| *x == h).map(|(r, _)| (text.to_string(), *r))
            }
            None => self.view.tip(),
        };
        self.tip = tip.is_some();
        match tip {
            Some((text, r)) => {
                let w = window_rect(self.hwnd);
                crate::tooltip::show_beside(&text, &gfx::rc(r.left + w.left, r.top + w.top, r.right + w.left, r.bottom + w.top), 0);
            }
            None => crate::tooltip::hide(),
        }
    }
    /// The corner of a widget at this place, if it can be dragged to change its size.
    fn corner(&self, x: i32, y: i32) -> Option<Corner> {
        if !self.def.resizable || !self.shown || self.float.moving() || self.view.scale().is_none() || self.head_at(x, y).is_some() {
            return None;
        }
        let r = client_rect(self.hwnd);
        Corner::at((r.right, r.bottom), x, y, self.dpi)
    }
    /// The hand moves a corner.
    fn resize(&mut self) {
        let Some((z, was, now)) = &mut self.sizing else { return };
        let m = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        let a = taskbar::usable_area(m);
        let (w, h) = (z.was().0.max(1) as f32, z.was().1.max(1) as f32);
        let most = (gfx::width(&a) as f32 / w).min(gfx::height(&a) as f32 / h);
        let (least, limit) = crate::canvas::SCALES;
        let k = ((*was * (z.size(true).0 / w).min(most)).clamp(least, limit) * 100.0).round() / 100.0;
        if k == *now {
            return;
        }
        *now = k;
        self.view.set_scale(k, false);
        if let Some((w, h)) = self.view.size_at(k) {
            z.put(w, h, sc(16, self.dpi));
        }
    }
    fn let_go(&mut self) {
        if let Some((_, was, now)) = self.sizing.take() {
            if was != now {
                self.view.set_scale(now, true);
                self.keep_place();
                panels::scaled(&self.def.key, now);
                self.fit();
            }
            invalidate(self.hwnd);
            return;
        }
        if self.float.release() {
            // (`frame` says when it is there)
            self.view.leave();
        }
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
        if self.widget() {
            self.view.draw(dc, &gfx::rc(0, 0, w, h), &self.fonts, &t, &self.apps);
            self.heads.clear();
            if self.inside && !self.float.dragging() && self.sizing.is_none() {
                let mut right = w - s(6);
                for (x, gl) in [(Head::Close, g::CLOSE), (Head::Menu, g::MORE)] {
                    let r = gfx::rc(right - s(24), s(6), right, s(30));
                    gfx::round_fill(dc, &r, s(5), if self.hot == Some(x) { t.press } else { bg_color(&t) });
                    gfx::round_frame(dc, &r, s(5), t.border);
                    gfx::glyph(dc, self.fonts.icon_sm, gl, &r, t.text);
                    self.heads.push((r, x));
                    right = r.left - s(4);
                }
            }
            gfx::round_frame(dc, &gfx::rc(0, 0, w, h), s(8), t.border);
            return;
        }
        let (title, badge) = self.view.content().map(|c| (c.title.clone(), c.badge.clone())).unwrap_or_default();
        crate::panelview::panel_icon(dc, &self.def, self.fonts.icon, &gfx::rc(s(14), s(8), s(38), s(40)), s(20), t.accent);
        let mut right = w - s(14);
        self.heads.clear();
        let mut buttons = vec![];
        if self.def.pinnable {
            if self.pinned {
                buttons.push((Head::Close, g::CLOSE));
            }
            buttons.push((Head::Pin, if self.pinned { g::UNPIN } else { g::PIN }));
        }
        if self.has_settings() {
            buttons.push((Head::Settings, g::SETTINGS));
        }
        if !buttons.is_empty() {
            right = w - s(8);
            for (h, gl) in buttons {
                let r = gfx::rc(right - s(32), s(8), right, s(40));
                if self.hot == Some(h) {
                    gfx::round_fill(dc, &r, s(5), t.hover);
                }
                gfx::glyph(dc, self.fonts.icon_sm, gl, &r, t.text);
                self.heads.push((r, h));
                right = r.left;
            }
            right -= s(6);
        }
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
                self.float.bind(hwnd);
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
            // a pinned one leaves the focus where it is
            WM_MOUSEACTIVATE if self.pinned => Some(MA_NOACTIVATE),
            floating::WM_FRAME => {
                if self.float.frame() {
                    self.keep_place();
                    self.moved();
                    floating::show(hwnd, true);
                }
                Some(0)
            }
            WM_DISPLAYCHANGE => {
                self.moved();
                None
            }
            WM_ACTIVATE => {
                if loword(wp) == 0 && self.shown && !self.in_menu && !self.pinned && !self.float.dragging() {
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
                    T_METER if !self.view.busy() && !self.in_menu && !self.float.moving() && self.wants_apps() && unsafe { IsWindowVisible(hwnd) } != 0 => {
                        if self.apps.update_meters() {
                            invalidate(hwnd);
                        }
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_SETCURSOR if self.def.resizable && self.sizing.is_none() => {
                let mut p = cursor_pos();
                unsafe { ScreenToClient(hwnd, &mut p) };
                self.corner(p.x, p.y).map(|c| {
                    c.show_cursor();
                    1
                })
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                if self.sizing.is_some() {
                    self.resize();
                    return Some(0);
                }
                let mut begins = false;
                if self.float.mouse(|| begins = true) {
                    if begins {
                        crate::tooltip::hide();
                        // dragged away: it is to stay there
                        self.set_pinned(true);
                    }
                    return Some(0);
                }
                let hot = self.head_at(x_of(lp), y_of(lp));
                let mut news = hot != self.hot || !self.inside && self.widget();
                self.inside = true;
                self.hot = hot;
                news |= self.view.mouse(x_of(lp), y_of(lp), &mut self.apps);
                if news {
                    self.show_tip();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = None;
                self.inside = false;
                if std::mem::take(&mut self.tip) {
                    crate::tooltip::hide();
                }
                if !self.view.busy() {
                    self.view.leave();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                self.pressed = self.head_at(x_of(lp), y_of(lp));
                if self.pressed.is_some() {
                    return Some(0);
                }
                if let (Some(c), Some(k)) = (self.corner(x_of(lp), y_of(lp)), self.view.scale()) {
                    crate::tooltip::hide();
                    self.sizing = Some((Sizing::new(hwnd, c), k, k));
                    unsafe { SetCapture(hwnd) };
                    return Some(0);
                }
                if self.def.pinnable && self.shown && (y_of(lp) < self.header() || self.view.grabs(x_of(lp), y_of(lp))) {
                    self.float.press();
                    unsafe { SetCapture(hwnd) };
                    return Some(0);
                }
                if self.view.down(x_of(lp), y_of(lp), msg == WM_LBUTTONDBLCLK, &mut self.apps) {
                    unsafe { SetCapture(hwnd) };
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                if let Some(h) = self.pressed.take() {
                    if self.head_at(x_of(lp), y_of(lp)) == Some(h) {
                        match h {
                            Head::Pin => self.set_pinned(!self.pinned),
                            Head::Settings => crate::cpanel::open_plugin_settings(&self.def.key.plugin),
                            Head::Menu => self.menu(self.view.context(), cursor_pos(), true),
                            Head::Close => unsafe {
                                PostMessageW(hwnd, WM_BY_USER, 0, 0);
                            },
                        }
                    }
                    return Some(0);
                }
                if self.float.dragging() || self.sizing.is_some() {
                    self.let_go();
                    unsafe { ReleaseCapture() };
                    return Some(0);
                }
                self.let_go();
                let act = self.view.up(x_of(lp), y_of(lp), &mut self.apps);
                unsafe { ReleaseCapture() };
                if let Act::Menu(ask) = act {
                    let mut p = POINT { x: ask.at.left, y: ask.at.bottom + self.s(2) };
                    unsafe { ClientToScreen(hwnd, &mut p) };
                    self.menu(ask, p, false);
                    if !self.pinned && unsafe { GetForegroundWindow() } != hwnd {
                        // the click that ended the menu was somewhere else
                        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_RBUTTONUP if self.pinned && self.sizing.is_none() && !self.view.busy() && !self.float.moving() => {
                self.menu(self.view.context(), cursor_pos(), true);
                invalidate(hwnd);
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd {
                    self.let_go();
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
            WM_KEYDOWN if wp as u32 == VK_ESCAPE && !self.pinned => {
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
                // (the taskbar may be at another edge, or larger)
                if self.spot.is_some() && self.shown {
                    self.fit();
                }
                invalidate(hwnd);
                Some(0)
            }
            m if m == crate::plugins::WM_APP_PLUGINS => {
                // turned off, or its panel is somewhere else now
                if wp & crate::plugins::what::PANELS != 0 {
                    match panels::at(self.def.place).into_iter().find(|d| d.key == self.def.key) {
                        Some(d) => {
                            // (it may have another icon)
                            self.def = d;
                            invalidate(hwnd);
                        }
                        None => {
                            // its plugin runs, and took it off its list: its place isn't needed again
                            if self.widget() && panels::list().iter().any(|d| d.key.plugin == self.def.key.plugin) {
                                save_pin(&self.def.key, None);
                            }
                            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                        }
                    }
                }
                Some(0)
            }
            WM_BY_USER if self.widget() => {
                let key = self.def.key.clone();
                save_pin(&key, None);
                GONE.with(|g| g.borrow_mut().push(key.clone()));
                panels::dismissed(&key);
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_BY_USER => {
                if let Some(spot) = self.spot.clone().filter(|_| self.pinned) {
                    save_pin(&self.def.key, Some(Pin { open: false, top: self.top, spot }));
                }
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_CLOSE => {
                if !list().iter().any(|p| p.hwnd == hwnd) {
                    return Some(0); // already closing
                }
                if self.in_menu && MENU.get().is_some() {
                    // its menu is still running inside of a handler of this window: close after it
                    MENU.set(Some(true));
                    return Some(0);
                }
                OPEN.with(|o| o.borrow_mut().retain(|p| p.hwnd != hwnd));
                if !self.pinned {
                    CLOSED.with(|c| *c.borrow_mut() = Some((self.def.key.clone(), Instant::now())));
                }
                self.float.finish();
                floating::forget(hwnd);
                if std::mem::take(&mut self.tip) {
                    crate::tooltip::hide();
                }
                panels::close(&self.def.key, hwnd);
                crate::app::unregister(hwnd);
                if self.shown && self.spot.is_none() {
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
