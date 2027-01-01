//! Taskbar flyouts and notifications: toast popups, the notification center,
//! the clock's watch and calendar, and the hidden tray icons panel. The volume icon
//! opens Quick Settings (src/quick/).
//! All of these live on the shell thread.
//!
//! The calendar and the notifications can be pinned too (`Pinned`): a window of its own, beside the panel of the button,
//! that stays where the user puts it. The calendar shows the month, or the month and under it the events of the chosen day.
use crate::config;
use crate::floating::{self, Corner, Float, Sizing, Spot};
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::notify::{self, Action, Notification};
use crate::sys::*;
use crate::taskbar;
use crate::toastcard::{self, Part};
use crate::tray;
use crate::util::*;
use crate::wpn;
use std::cell::{Cell, RefCell};
use std::time::Instant;

const T_TOAST: usize = 1;
const TOAST_SECS: u64 = 7;
const MAX_KEEP: usize = 100;

thread_local! {
    static FLYOUT: Cell<HWND> = const { Cell::new(0) };
    /// Kind::id of the last one opened.
    static LAST: Cell<u8> = const { Cell::new(0) };
    static FLYOUT_CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    /// The pinned ones, by `What`.
    static PINNED: Cell<[HWND; 2]> = const { Cell::new([0; 2]) };
    static TOASTS: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    /// What arrived while the list was on the screen: lit up there for a moment, instead of a pop-up.
    static FRESH: RefCell<Vec<(Instant, Notification)>> = const { RefCell::new(Vec::new()) };
}

pub fn is_open() -> bool {
    FLYOUT.with(|f| f.get() != 0)
}

fn just_closed() -> bool {
    FLYOUT_CLOSED_AT.with(|c| c.get().is_some_and(|t| t.elapsed().as_millis() < 250))
}

fn theme_bg(t: &Theme) -> u32 {
    if t.dark {
        gfx::rgb(36, 36, 36)
    } else {
        gfx::rgb(249, 249, 249)
    }
}

// ------------------------------------------------------------------ notifications

pub fn notify(n: Notification) {
    add(n, false);
}
/// `heard`: Windows plays its sound.
fn add(mut n: Notification, heard: bool) {
    // the sender's settings (Settings > Notifications)
    let set = if n.id.is_empty() { None } else {
        match notify::sender(&n.id) {
            Some(s) => Some(s),
            None => return debug!("notification of {} not shown: turned off", n.id),
        }
    };
    let keep = set.as_ref().is_none_or(|s| s.center);
    let app = if let Action::App(a) = &n.action { Some(a.clone()) } else { None };
    let toast = set.as_ref().is_none_or(|s| s.banner) && (app.as_ref().is_some_and(|a| a.urgent) || !crate::quiet::blocks(&n.id));
    n.rank = set.as_ref().map_or(0, |s| s.rank);
    if !keep && !toast {
        return;
    }
    let center_open = pinned(What::Bell) != 0 || FLYOUT.with(|f| f.get() != 0 && unsafe { GetPropW(f.get(), wz("BS_CENTER").as_ptr()) } != 0);
    let place = taskbar::with(|s| {
        if !keep {
            return None;
        }
        // (the same one again, with something else in it)
        let was = app.as_ref().and_then(|a| s.notifications.iter().position(|x| app_id(x) == Some(a.id)));
        if let Some(a) = &app {
            s.notifications.retain(|x| app_id(x) != Some(a.id));
        }
        // by priority, then the newest first
        let at = s.notifications.iter().position(|x| x.rank <= n.rank).unwrap_or(s.notifications.len());
        s.notifications.insert(at, n.clone());
        s.notifications.truncate(MAX_KEEP);
        if !center_open {
            s.unread += 1;
        }
        Some((at, was)).filter(|_| at < s.notifications.len())
    })
    .flatten();
    // the list is on the screen: it shows it there
    let lists = if place.is_some() { lists_seen() } else { vec![] };
    if let Some((at, was)) = place.filter(|_| !lists.is_empty()) {
        FRESH.with(|f| {
            let mut f = f.borrow_mut();
            f.retain(|x| key(&x.1) != key(&n));
            f.push((Instant::now(), n.clone()));
        });
        for &h in &lists {
            unsafe { PostMessageW(h, WM_NEW_CARD, at, was.map_or(0, |w| w as LPARAM + 1)) };
        }
    }
    // (one that waits for an answer, a call or an alarm, would be gone with the panel; and one that has its pop-up
    // on the screen already changes there too)
    let stays = app.as_ref().is_some_and(|a| a.stays);
    let popup = lists.is_empty() || stays || app_id(&n).and_then(popup_of).is_some();
    taskbar::repaint_all();
    repaint_lists();
    if let Action::Tray { hwnd, uid, cbmsg, version } = n.action {
        tray::balloon_event(hwnd, uid, cbmsg, version, tray::NIN_BALLOONSHOW);
    }
    if !toast {
        return;
    }
    if let Some(s) = set.filter(|s| s.sound && !n.silent && !heard) {
        // the sound chosen for the sender, or the one the app asks for
        let own = app.map(|a| a.sound.clone()).unwrap_or_default();
        notify::play_sound(if s.file.is_empty() { own } else { s.file });
    }
    if popup {
        show_toast(n, false);
    }
}

/// The lists of notifications that can be seen: the bell's panel, and the pinned one when nothing is over it.
fn lists_seen() -> Vec<HWND> {
    let mut v = vec![];
    let h = FLYOUT.with(|f| f.get());
    if h != 0 && unsafe { GetPropW(h, wz("BS_CENTER").as_ptr()) } != 0 {
        v.push(h);
    }
    let h = pinned(What::Bell);
    if h != 0 && unsafe { IsWindowVisible(h) } != 0 {
        let r = window_rect(h);
        let middle = POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
        if unsafe { GetAncestor(WindowFromPoint(middle), GA_ROOT) } == h {
            v.push(h);
        }
    }
    v
}
/// To a list: a notification arrived at place wParam; lParam: the place it had before and 1, or 0.
const WM_NEW_CARD: u32 = WM_APP + 84;
const T_GLOW: usize = 83;
/// How long a new one is lit up, and then takes to look like the others (ms).
const GLOW_MS: u32 = 3000;
const FADE_MS: u32 = 1000;

/// What tells one notification from another.
fn key(n: &Notification) -> (Option<i64>, u64) {
    let id = app_id(n);
    (id, if id.is_some() { 0 } else { n.time })
}
fn glow_after(ms: u32) -> f32 {
    ((GLOW_MS + FADE_MS).saturating_sub(ms) as f32 / FADE_MS as f32).min(1.0)
}
/// How much a card is lit up, 0 to 1.
fn glow(n: &Notification) -> f32 {
    FRESH.with(|f| f.borrow().iter().find(|x| key(&x.1) == key(n)).map_or(0.0, |x| glow_after(x.0.elapsed().as_millis() as u32)))
}
/// Forget the ones that were lit up long enough, or all. Returns when to draw the others again (ms).
fn fade(all: bool) -> Option<u32> {
    let (over, next) = FRESH.with(|f| {
        let (over, still): (Vec<_>, Vec<_>) = f.take().into_iter().partition(|x| all || glow_after(x.0.elapsed().as_millis() as u32) <= 0.0);
        let next = still.iter().map(|x| GLOW_MS.saturating_sub(x.0.elapsed().as_millis() as u32).max(40)).min();
        f.replace(still);
        (over, next)
    });
    // the program hears that its time is over, as when a pop-up goes
    for (_, n) in over {
        if taskbar::with(|s| s.notifications.iter().any(|x| key(x) == key(&n))).unwrap_or(false) {
            dismiss_tray(&n);
        }
    }
    next
}

/// The list changed: what shows it.
fn repaint_lists() {
    for h in [FLYOUT.with(|f| f.get()), pinned(What::Bell)] {
        if h != 0 {
            invalidate(h);
        }
    }
}

/// The number of an app's notification (wpn.rs).
fn app_id(n: &Notification) -> Option<i64> {
    if let Action::App(a) = &n.action { Some(a.id) } else { None }
}
/// What changed in Windows' list of notifications and badges.
pub fn windows_news(news: wpn::News) {
    let toasts = TOASTS.with(|t| t.borrow().clone());
    let shown = |id: i64| toasts.iter().copied().find(|&h| unsafe { GetPropW(h, wz(TOAST_ID).as_ptr()) } as i64 == id);
    for &id in &news.gone {
        taskbar::with(|s| s.notifications.retain(|n| app_id(n) != Some(id)));
        if let Some(h) = shown(id) {
            unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
        }
    }
    for n in news.old {
        if !notify::keeps(&n.id) {
            continue;
        }
        taskbar::with(|s| {
            let at = s.notifications.iter().position(|x| x.rank <= n.rank && x.time <= n.time).unwrap_or(s.notifications.len());
            s.notifications.insert(at, n);
            s.notifications.truncate(MAX_KEEP);
        });
    }
    for n in news.changed {
        let Some(id) = app_id(&n) else { continue };
        taskbar::with(|s| {
            if let Some(old) = s.notifications.iter_mut().find(|x| app_id(x) == Some(id)) {
                *old = n.clone();
            }
        });
        if let Some(h) = shown(id) {
            post_box(h, WM_TOAST_CHANGED, 0, n);
        }
    }
    let heard = !news.new.is_empty() && wpn::windows_plays();
    for n in news.new {
        add(n, heard);
    }
    taskbar::repaint_all();
    repaint_lists();
}
/// An app's notification was answered or cleared: it doesn't come back.
fn forget(a: &std::sync::Arc<wpn::Toast>) {
    taskbar::with(|s| s.notifications.retain(|n| app_id(n) != Some(a.id)));
    taskbar::repaint_all();
    repaint_lists();
    wpn::dismiss(vec![a.clone()]);
}
/// A button of an app's notification; `answers`: what is in its fields.
fn press(n: &Notification, button: usize, answers: Vec<(String, String)>) {
    let Action::App(a) = &n.action else { return };
    let Some(b) = a.buttons.get(button) else { return };
    if b.how == wpn::How::Shell && b.args.eq_ignore_ascii_case("snooze") {
        let (n, minutes) = (n.clone(), wpn::snooze_minutes(a, button, &answers));
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(minutes * 60));
            post_box(crate::app::shell_hwnd(), notify::WM_APP_NOTIFY, 0, n);
        });
    }
    wpn::activate(a, Some(button), answers);
    forget(a);
}

pub fn perform(n: &Notification) {
    match &n.action {
        Action::OpenPath(p) => {
            if let Some(l) = crate::vfs::Loc::parse(p) {
                match l {
                    crate::vfs::Loc::Local(ref f) if path_exists(f) && !is_dir(f) => {
                        crate::fileops::open_file(0, f);
                    }
                    l => crate::fm::open_window(l, None),
                }
            }
        }
        Action::Snip(p) => crate::capture::editor::launch(p),
        Action::Eject(p) => crate::eject::eject(p),
        Action::Tray { hwnd, uid, cbmsg, version } => tray::balloon_event(*hwnd, *uid, *cbmsg, *version, tray::NIN_BALLOONUSERCLICK),
        Action::Choose(a) => crate::autoplay::ask(a),
        Action::App(a) => {
            wpn::activate(a, None, vec![]);
            forget(a);
        }
        Action::None => {}
    }
}

fn dismiss_tray(n: &Notification) {
    if let Action::Tray { hwnd, uid, cbmsg, version } = n.action {
        tray::balloon_event(hwnd, uid, cbmsg, version, tray::NIN_BALLOONTIMEOUT);
    }
}

// ------------------------------------------------------------------ toasts

/// An app's notification has other contents now (lParam: a boxed Notification).
const WM_TOAST_CHANGED: u32 = WM_APP + 82;
/// Enter (lParam 1) or Esc (2) in field wParam.
const WM_TOAST_KEY: u32 = WM_APP + 83;
/// Property of a pop-up: the number of the app's notification in it.
const TOAST_ID: &str = "BS_TOAST";

unsafe extern "system" fn field_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, parent: usize) -> LRESULT {
    match msg {
        WM_KEYDOWN if wp as u32 == VK_RETURN || wp as u32 == VK_ESCAPE => {
            PostMessageW(parent as HWND, WM_TOAST_KEY, id, if wp as u32 == VK_RETURN { 1 } else { 2 });
            return 0;
        }
        WM_CHAR if wp == 13 || wp == 27 => return 0,
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

struct Toast {
    n: Notification,
    /// It stays until it is answered.
    hold: bool,
    /// Its fields: the control (0: one to choose from) and what is chosen.
    fields: Vec<(HWND, String)>,
    parts: Vec<(RECT, Part)>,
    hot: Option<Part>,
    brush: HBRUSH,
    /// A menu of ours is open: closing has to wait.
    busy: bool,
    close: bool,
    born: Instant,
    hover: bool,
    hover_close: bool,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    clicked: bool,
}

fn toast_size(dpi: u32) -> (i32, i32) {
    (sc(364, dpi), sc(112, dpi))
}

/// The height of a card. `full`: as a pop-up.
fn card_height(n: &Notification, w: i32, fonts: &Fonts, dpi: u32, full: bool) -> i32 {
    match &n.action {
        Action::App(a) => toastcard::height(n, a, w, fonts, dpi, full).max(sc(84, dpi)),
        _ => sc(if full { 112 } else { 108 }, dpi),
    }
}

/// The pop-up on the screen with this notification of an app.
fn popup_of(id: i64) -> Option<HWND> {
    TOASTS.with(|t| t.borrow().iter().copied().find(|&h| unsafe { GetPropW(h, wz(TOAST_ID).as_ptr()) } as i64 == id))
}
fn show_toast(n: Notification, hold: bool) {
    // one that is on the screen is replaced
    if let Some(h) = app_id(&n).and_then(popup_of) {
        post_box(h, WM_TOAST_CHANGED, 0, n);
        return;
    }
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Toast>("BS_Toast", 0, IDC_HAND));
    let dpi = taskbar::monitor_dpi(taskbar::primary_monitor());
    let fonts = Fonts::new(dpi);
    let w = toast_size(dpi).0;
    let h = card_height(&n, w, &fonts, dpi, true);
    let id = app_id(&n);
    let hold = hold || matches!(&n.action, Action::App(a) if a.stays);
    let t = Toast {
        n,
        hold,
        fields: vec![],
        parts: vec![],
        hot: None,
        brush: 0,
        busy: false,
        close: false,
        born: Instant::now(),
        hover: false,
        hover_close: false,
        dpi,
        fonts,
        bb: Default::default(),
        clicked: false,
    };
    let hwnd = create_window(t, "BS_Toast", tr!("Notification"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, w, h, 0);
    if hwnd == 0 {
        return;
    }
    if let Some(id) = id {
        unsafe { SetPropW(hwnd, wz(TOAST_ID).as_ptr(), id as HANDLE) };
        let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Toast;
        if !p.is_null() {
            unsafe { (*p).make_fields(hwnd) };
        }
    }
    TOASTS.with(|t| {
        let mut v = t.borrow_mut();
        v.insert(0, hwnd);
        // Keep at most three on screen.
        while v.len() > 3 {
            let old = v.pop().unwrap();
            unsafe { PostMessageW(old, WM_CLOSE, 0, 0) };
        }
    });
    unsafe {
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, dpi), sc(16, dpi));
        SetWindowRgn(hwnd, rgn, 0);
        SetTimer(hwnd, T_TOAST, 200, std::ptr::null());
    }
    layout_toasts();
    unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
}

/// The live notifications take more or less room than before.
pub fn make_room() {
    if TOASTS.with(|t| !t.borrow().is_empty()) {
        layout_toasts();
    }
}
fn layout_toasts() {
    let m = taskbar::primary_monitor();
    let dpi = taskbar::monitor_dpi(m);
    let w = toast_size(dpi).0;
    let wa = taskbar::usable_area(m);
    let top = taskbar::edge() == config::EDGE_TOP;
    let list = TOASTS.with(|t| t.borrow().clone());
    // each has the height of what is in it
    // (live notifications may be there already)
    let edge = sc(12, dpi) + crate::live::room_taken(top);
    let mut at = if top { wa.top + edge } else { wa.bottom - edge };
    for hw in list {
        let h = gfx::height(&window_rect(hw));
        let y = if top { at } else { at - h };
        unsafe { SetWindowPos(hw, HWND_TOPMOST, wa.right - w - sc(12, dpi), y, w, h, SWP_NOACTIVATE) };
        at = if top { y + h + sc(8, dpi) } else { y - sc(8, dpi) };
    }
}

impl Toast {
    fn close_rect(&self) -> RECT {
        let (w, _) = toast_size(self.dpi);
        gfx::rcw(w - sc(36, self.dpi), sc(8, self.dpi), sc(28, self.dpi), sc(28, self.dpi))
    }
    fn app(&self) -> Option<std::sync::Arc<wpn::Toast>> {
        if let Action::App(a) = &self.n.action { Some(a.clone()) } else { None }
    }
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        gfx::fill(dc, r, theme_bg(&t));
        gfx::round_frame(dc, &gfx::rc(0, 0, r.right, r.bottom), sc(8, self.dpi), t.border);
        let Some(a) = self.app() else {
            draw_card(dc, r, &self.n, &self.fonts, &t, self.dpi, self.hover_close, self.hover);
            return;
        };
        let values: Vec<String> = self.fields.iter().map(|f| f.1.clone()).collect();
        self.parts = toastcard::draw(dc, r, &self.n, &a, &self.fonts, &t, self.dpi, true, self.hot, &values);
        if self.hover {
            draw_close(dc, &self.close_rect(), &self.fonts, &t, self.dpi, self.hover_close);
        }
    }
    /// Put the controls for writing where the card has their boxes.
    fn place_fields(&mut self) {
        let Some(a) = self.app() else { return };
        self.parts = toastcard::places(&self.n, &a, toast_size(self.dpi).0, &self.fonts, self.dpi);
        let s = |v| sc(v, self.dpi);
        for (r, p) in &self.parts {
            let Part::Field(i) = p else { continue };
            if let Some(e) = self.fields.get(*i).map(|f| f.0).filter(|&e| e != 0) {
                unsafe { SetWindowPos(e, 0, r.left + s(8), r.top + s(2), gfx::width(r) - s(16), gfx::height(r) - s(4), SWP_NOZORDER | SWP_NOACTIVATE) };
                gfx::center_edit(e);
            }
        }
    }
    fn make_fields(&mut self, hwnd: HWND) {
        let Some(a) = self.app().filter(|a| !a.fields.is_empty()) else { return };
        unsafe { self.brush = CreateSolidBrush(gfx::theme().input) };
        for (i, f) in a.fields.iter().enumerate() {
            let mut e = 0;
            if f.choices.is_empty() {
                unsafe {
                    e = CreateWindowExW(0, wz("EDIT").as_ptr(), wz(&f.value).as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, i as isize + 1, hinst(), std::ptr::null_mut());
                    SetWindowSubclass(e, field_proc, i, hwnd as usize);
                    SendMessageW(e, WM_SETFONT, self.fonts.ui as usize, 0);
                    SendMessageW(e, EM_SETCUEBANNER, 1, wz(&f.hint).as_ptr() as isize);
                }
            }
            self.fields.push((e, f.value.clone()));
        }
        self.place_fields();
    }
    fn answers(&self) -> Vec<(String, String)> {
        let Some(a) = self.app() else { return vec![] };
        a.fields.iter().zip(&self.fields).map(|(f, (e, v))| (f.id.clone(), if *e != 0 { get_text(*e) } else { v.clone() })).collect()
    }
    fn part_at(&self, x: i32, y: i32) -> Option<Part> {
        self.parts.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|p| p.1)
    }
    /// A field with things to choose from was clicked.
    fn choose(&mut self, hwnd: HWND, i: usize) {
        let Some(a) = self.app() else { return };
        let Some(f) = a.fields.get(i).filter(|f| !f.choices.is_empty()) else { return };
        let Some(r) = self.parts.iter().find(|p| p.1 == Part::Field(i)).map(|p| p.0) else { return };
        let m = Menu::new();
        for (k, (id, text)) in f.choices.iter().enumerate() {
            m.check(k + 1, &text.replace('&', "&&"), self.fields.get(i).is_some_and(|v| v.1 == *id));
        }
        let w = window_rect(hwnd);
        self.busy = true;
        force_foreground(hwnd);
        let k = m.show(hwnd, w.left + r.left, w.top + r.bottom);
        self.busy = false;
        if let (Some(c), Some(v)) = (k.checked_sub(1).and_then(|k| f.choices.get(k)), self.fields.get_mut(i)) {
            v.1 = c.0.clone();
        }
        self.born = Instant::now();
        invalidate(hwnd);
        if self.close {
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
    }
}
fn draw_close(dc: HDC, r: &RECT, fonts: &Fonts, t: &Theme, dpi: u32, hot: bool) {
    if hot {
        gfx::round_fill(dc, r, sc(4, dpi), t.hover);
    }
    gfx::glyph(dc, fonts.icon_sm, g::CLOSE, r, t.dim);
}

/// What a notification is about. Never the "i" in a circle: in a reddish accent color it looks
/// like an error.
fn own_glyph(n: &Notification) -> char {
    match n.id.strip_prefix("RustyExplorer.") {
        Some("File transfers" | "Focus") => g::CHECK,
        Some("Screen capture") if [tr!("Screen recording saved"), tr!("Screen recording failed")].contains(&n.title.as_str()) => g::VIDEO,
        Some("Screen capture") => g::PICTURES,
        Some("Calendar") => g::CALENDAR,
        Some("Network") => g::MAP_DRIVE,
        _ => g::BELL,
    }
}
pub fn draw_card(dc: HDC, r: &RECT, n: &Notification, fonts: &Fonts, t: &Theme, dpi: u32, close_hot: bool, show_close: bool) {
    let s = |v| sc(v, dpi);
    let icon = match n.level {
        1 => (g::WARNING, t.warn),
        2 => (g::ERROR, t.danger),
        _ => (own_glyph(n), t.accent),
    };
    gfx::glyph(dc, fonts.icon, icon.0, &gfx::rcw(r.left + s(12), r.top + s(10), s(20), s(20)), icon.1);
    let src = if n.source.is_empty() { "Rusty Explorer".to_string() } else { n.source.clone() };
    let st = filetime_to_local(n.time);
    let when = fmt_clock_st(&st, false);
    gfx::label(dc, &format!("{src}  ·  {when}"), &gfx::rc(r.left + s(40), r.top + s(10), r.right - s(44), r.top + s(30)), t.dim, fonts.small);
    if show_close {
        let cr = gfx::rcw(r.right - s(36), r.top + s(6), s(28), s(28));
        if close_hot {
            gfx::round_fill(dc, &cr, s(4), t.hover);
        }
        gfx::glyph(dc, fonts.icon_sm, g::CLOSE, &cr, t.dim);
    }
    gfx::label(dc, &n.title, &gfx::rc(r.left + s(14), r.top + s(34), r.right - s(14), r.top + s(54)), t.text, fonts.bold);
    let retry = matches!(&n.action, Action::Eject(_));
    let br = gfx::rc(r.left + s(14), r.top + s(56), r.right - s(if retry { 108 } else { 14 }), r.bottom - s(8));
    gfx::text(dc, &n.body, &br, t.dim, fonts.ui, DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL | DT_NOPREFIX);
    if retry {
        let button = gfx::rc(r.right - s(100), r.bottom - s(38), r.right - s(12), r.bottom - s(10));
        gfx::round_fill(dc, &button, s(8), t.hover);
        gfx::text(dc, tr!("Try again"), &button, t.text, fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    }
}

impl Wnd for Toast {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    self.draw(dc, &r);
                    self.bb.present(wdc, &ps.rcPaint);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_MOUSEACTIVATE => {
                // only writing in it takes the keyboard from the program in front
                let mut p = cursor_pos();
                unsafe { ScreenToClient(hwnd, &mut p) };
                if matches!(self.part_at(p.x, p.y), Some(Part::Field(i)) if self.fields.get(i).is_some_and(|f| f.0 != 0)) {
                    force_foreground(hwnd);
                }
                Some(MA_NOACTIVATE)
            }
            WM_CTLCOLOREDIT => {
                let t = gfx::theme();
                unsafe {
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                }
                Some(self.brush)
            }
            WM_TOAST_KEY => {
                let button = self.app().and_then(|a| {
                    let field = &a.fields.get(wp)?.id;
                    a.buttons.iter().position(|b| b.field == *field).or(if a.buttons.is_empty() { None } else { Some(0) })
                });
                if let (1, Some(b)) = (lp, button) {
                    press(&self.n, b, self.answers());
                }
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                Some(0)
            }
            WM_TOAST_CHANGED => {
                let n = unsafe { take_box::<Notification>(lp) };
                // (what is being written stays when the fields are the same ones)
                let ids = |n: &Notification| if let Action::App(a) = &n.action { a.fields.iter().map(|f| f.id.clone()).collect() } else { vec![] };
                let same = ids(&n) == ids(&self.n);
                self.n = *n;
                self.born = Instant::now();
                if !same {
                    for (e, _) in self.fields.drain(..) {
                        unsafe { DestroyWindow(e) };
                    }
                    self.make_fields(hwnd);
                }
                let (w, _) = toast_size(self.dpi);
                let h = card_height(&self.n, w, &self.fonts, self.dpi, true);
                if h != client_rect(hwnd).bottom {
                    unsafe {
                        SetWindowPos(hwnd, 0, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
                        SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, self.dpi), sc(16, self.dpi)), 1);
                    }
                    self.place_fields();
                    layout_toasts();
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let hc = gfx::hit(&self.close_rect(), x_of(lp), y_of(lp));
                let part = self.part_at(x_of(lp), y_of(lp));
                if !self.hover || hc != self.hover_close || part != self.hot {
                    self.hover = true;
                    self.hover_close = hc;
                    self.hot = part;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hover = false;
                self.hover_close = false;
                self.hot = None;
                self.born = Instant::now() - std::time::Duration::from_secs(TOAST_SECS - 3);
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONUP => {
                let part = self.part_at(x_of(lp), y_of(lp));
                if gfx::hit(&self.close_rect(), x_of(lp), y_of(lp)) {
                    dismiss_tray(&self.n);
                } else if let Some(Part::Field(i)) = part {
                    self.choose(hwnd, i);
                    return Some(0);
                } else if let Some(Part::Button(b)) = part {
                    press(&self.n, b, self.answers());
                } else {
                    self.clicked = true;
                    perform(&self.n);
                }
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_RBUTTONUP => {
                dismiss_tray(&self.n);
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_TIMER => {
                let secs = if matches!(&self.n.action, Action::App(a) if a.long) { 25 } else { TOAST_SECS };
                let writing = !self.fields.is_empty() && unsafe { GetForegroundWindow() } == hwnd;
                if !self.hover && !self.hold && !self.busy && !writing && self.born.elapsed().as_secs() >= secs {
                    dismiss_tray(&self.n);
                    unsafe { DestroyWindow(hwnd) };
                }
                Some(0)
            }
            WM_CLOSE => {
                self.close = true;
                if !self.busy {
                    unsafe { DestroyWindow(hwnd) };
                }
                Some(0)
            }
            WM_DESTROY => {
                if self.brush != 0 {
                    unsafe { DeleteObject(self.brush) };
                    self.brush = 0;
                }
                TOASTS.with(|t| t.borrow_mut().retain(|&x| x != hwnd));
                layout_toasts();
                Some(0)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ flyout window

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hot {
    None,
    ClearAll,
    Dnd,
    /// The gear of the calendar: the Date & time page.
    ClockSettings,
    /// Next to it: the Calendar window.
    CalendarWindow,
    /// Pin the calendar or the notifications, or close the ones that are pinned.
    Pin,
    /// Pinned: with the events of the day, or without.
    CalList,
    Card(usize),
    CardClose(usize),
    /// A button in the card of an app's notification.
    CardPart(usize, Part),
    /// Calendar: previous / next month, year or decade.
    CalPrev,
    CalNext,
    /// Calendar header ("December 2026"): zooms out to the year / decade view.
    CalHeader,
    /// A keyboard layout, and the link to their settings.
    Input(usize),
    InputSettings,
    /// The long date at the top: back to today's month.
    CalToday,
    /// A day cell of the month grid (hover only).
    CalDay(i32),
    /// A month (1..=12) in the year view or a year in the decade view.
    CalCell(i32),
    /// The open day's panel: add an event, close the panel, an event.
    DayAdd,
    DayClose,
    DayEvent(usize),
    Tray(usize),
}

enum Kind {
    /// The notifications (the bell).
    Center { scroll: gfx::VScroll },
    /// The watch and the calendar (the clock).
    Calendar {
        face: u8,
        month: (i32, i32),
        view: CalView,
        /// The day whose events are shown (clicked in the month grid).
        day: Option<(i32, i32, i32)>,
        day_scroll: gfx::VScroll,
    },
    /// Hidden notification area icons (the list lives in taskbar::Shared).
    Overflow,
    /// The keyboard layouts; `sel` is the one in use, or the one Win+Space is at.
    Inputs { list: Vec<crate::inputlang::Input>, sel: usize },
}

impl Kind {
    /// Which button of the taskbar it belongs to.
    fn id(&self) -> u8 {
        match self {
            Kind::Center { .. } => 1,
            Kind::Calendar { .. } => 2,
            Kind::Overflow => 3,
            Kind::Inputs { .. } => 4,
        }
    }
}

/// The parts of the calendar's panel, in pixels.
#[derive(Debug, PartialEq)]
struct CalSizes {
    head: i32,
    watch: i32,
    clocks: i32,
    /// The events of the open day.
    day: i32,
    grid: i32,
}
impl CalSizes {
    fn total(&self) -> i32 {
        self.head + self.watch + self.clocks + self.day + self.grid
    }
}
/// `room`: the height there is. When everything doesn't fit, an open day takes the watch's place.
fn cal_sizes(face: u8, clocks: usize, day: bool, room: i32, dpi: u32) -> CalSizes {
    let s = |v| sc(v, dpi);
    let mut z = CalSizes { head: s(52), watch: s(crate::watch::height(face)), clocks: s(clocks_height(clocks)), day: if day { s(230) } else { 0 }, grid: s(298) };
    if z.total() > room {
        z.watch = 0;
    }
    if day {
        z.day = (z.day - (z.total() - room).max(0)).max(s(100));
    }
    z
}
/// The pinned calendar has no watch, and all the days on top: it isn't at a side of the taskbar.
fn pinned_sizes(list: Option<i32>, room: i32, dpi: u32) -> CalSizes {
    let s = |v| sc(v, dpi);
    let (head, grid) = (s(52), s(298));
    CalSizes { head, watch: 0, clocks: 0, day: list.map_or(0, |h| s(h).min(room - head - grid).max(s(LIST_LEAST))), grid }
}
const CAL_W: i32 = 380;
/// The height of the events of a day under the pinned calendar, until the user changes it.
const LIST_H: i32 = 230;
const LIST_LEAST: i32 = 100;
const LIST_MOST: i32 = 1200;
/// How large the pinned calendar can be.
const CAL_ZOOMS: (f32, f32) = (0.7, 2.5);

/// How large the pinned notifications can be, and are the first time.
const BELL_W: (i32, i32) = (320, 1600);
const BELL_H: (i32, i32) = (140, 2400);
const BELL_FIRST: i32 = 320;

/// What can be pinned.
#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    Calendar,
    Bell,
}
fn pinned(w: What) -> HWND {
    PINNED.get()[w as usize]
}
fn set_pinned(w: What, h: HWND) {
    let mut all = PINNED.get();
    all[w as usize] = h;
    PINNED.set(all);
}

/// What is kept of a pinned one. In the config: "open list top place zoom height width", the first three 0 or 1.
#[derive(Clone)]
struct Kept {
    what: What,
    open: bool,
    /// With the events of a day under it.
    list: bool,
    top: bool,
    spot: Spot,
    /// 1 is the size of the panel of the clock.
    zoom: f32,
    /// The height of the events, before the zoom; of the notifications, all of it.
    tall: i32,
    /// The width of the notifications.
    wide: i32,
}
impl Kept {
    /// At a place, for the first time.
    fn new(what: What, spot: Spot) -> Kept {
        Kept { what, open: true, list: false, top: true, spot, zoom: 1.0, tall: if what == What::Bell { BELL_FIRST } else { LIST_H }, wide: CAL_W }
    }
    fn read(what: What) -> Option<Kept> {
        let c = if what == What::Bell { config::get().bell_pin.clone() } else { config::get().cal_pin.clone() };
        let mut p = c.splitn(4, ' ');
        let mut on = || p.next().map(|x| x == "1");
        let (open, list, top) = (on()?, on()?, on()?);
        // (the place is three words)
        let rest = p.next()?;
        let mut more = rest.split_whitespace().skip(3).map(|n| n.parse::<i32>().ok());
        let zoom = more.next().flatten().map_or(1.0, |n| n as f32 / 100.0).clamp(CAL_ZOOMS.0, CAL_ZOOMS.1);
        let new = Kept::new(what, Spot::parse(rest)?);
        let (least, most) = if what == What::Bell { BELL_H } else { (LIST_LEAST, LIST_MOST) };
        let tall = more.next().flatten().unwrap_or(new.tall).clamp(least, most);
        let wide = more.next().flatten().unwrap_or(new.wide).clamp(BELL_W.0, BELL_W.1);
        Some(Kept { open, list, top, zoom, tall, wide, ..new })
    }
    fn write(&self) {
        let text = format!("{} {} {} {} {} {} {}", self.open as u8, self.list as u8, self.top as u8, self.spot.text(), (self.zoom * 100.0).round() as i32, self.tall, self.wide);
        config::update(|c| match self.what {
            What::Bell => c.bell_pin = text,
            What::Calendar => c.cal_pin = text,
        });
    }
    fn dpi(&self) -> u32 {
        (taskbar::monitor_dpi(self.spot.monitor()) as f32 * self.zoom).round() as u32
    }
    fn events(&self) -> Option<i32> {
        self.list.then_some(self.tall)
    }
}
/// A calendar, or the notifications, pinned to the screen.
struct Pinned {
    float: Float,
    kept: Kept,
    /// A corner is being dragged; what it was before.
    sizing: Option<(Sizing, Kept)>,
    /// The day the clock says, to go on to the next one with it.
    today: (i32, i32, i32),
}
impl Pinned {
    fn new(kept: Kept) -> Pinned {
        Pinned { float: Float::default(), kept, sizing: None, today: today() }
    }
}
fn today() -> (i32, i32, i32) {
    let n = taskbar::local_time();
    (n.wYear as i32, n.wMonth as i32, n.wDay as i32)
}
/// They were pinned when the shell ended.
pub fn restore_pinned() {
    for what in [What::Calendar, What::Bell] {
        if Kept::read(what).is_some_and(|p| p.open) {
            pin(what, &RECT::default());
        }
    }
}
/// Pin it where it was the last time, or here.
fn pin(what: What, here: &RECT) {
    if pinned(what) != 0 {
        return;
    }
    let kept = Kept::read(what).unwrap_or_else(|| Kept::new(what, Spot::of(here)));
    register();
    let (dpi, list, top) = (kept.dpi(), kept.list, kept.top);
    let (kind, title) = if what == What::Bell { (center(), tr!("Notifications")) } else { (calendar(0), tr!("Calendar")) };
    let mut f = new_flyout(kind, RECT::default(), 0, dpi);
    f.pin = Some(Pinned::new(kept));
    f.set_list(list);
    let r = f.place();
    let (w, h) = (gfx::width(&r), gfx::height(&r));
    let hwnd = create_window(f, "BS_Flyout", title, WS_POPUP, WS_EX_TOOLWINDOW | if top { WS_EX_TOPMOST } else { 0 }, r.left, r.top, w, h, 0);
    if hwnd == 0 {
        return;
    }
    set_pinned(what, hwnd);
    unsafe { SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, dpi), sc(16, dpi)), 0) };
    floating::show(hwnd, true);
}
/// The user pinned it: it is open the next time too.
fn write_open_pin(what: What) {
    let h = pinned(what);
    if h != 0 {
        let spot = Spot::of(&window_rect(h));
        let kept = Kept::read(what).unwrap_or_else(|| Kept::new(what, spot.clone()));
        Kept { open: true, spot, ..kept }.write();
    }
}
fn unpin(what: What) {
    let h = pinned(what);
    set_pinned(what, 0);
    if h != 0 {
        if let Some(kept) = Kept::read(what) {
            Kept { open: false, ..kept }.write();
        }
        // (after the click that may have asked for it)
        unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
    }
}
fn register() {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Flyout>("BS_Flyout", CS_DBLCLKS, IDC_ARROW));
}
/// The height a panel at this place of the taskbar can have.
fn room(anchor: &RECT, dpi: u32) -> i32 {
    let m = unsafe { MonitorFromPoint(POINT { x: (anchor.left + anchor.right) / 2, y: (anchor.top + anchor.bottom) / 2 }, MONITOR_DEFAULTTOPRIMARY) };
    gfx::height(&taskbar::usable_area(m)) - 2 * sc(12, dpi)
}

const T_SECOND: usize = 82;
/// To the keyboard layouts: move the choice by wparam (as i32), or use it (lparam 1).
const WM_INPUT_CYCLE: u32 = WM_APP + 81;
const T_INPUT_CLOSE: usize = 81;
const INPUT_ROW: i32 = 58;

struct Flyout {
    kind: Kind,
    /// The button it belongs to, and the height there is (pixels).
    anchor: RECT,
    room: i32,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    hot: Hot,
    /// What the keyboard is at (of the days and months: any of them, see `mark`).
    keys: Hot,
    /// The day the arrows are at.
    mark: Option<(i32, i32, i32)>,
    /// Where the mouse was last: Windows also says it moved when it didn't.
    mouse: Option<POINT>,
    rects: Vec<(RECT, Hot)>,
    list_rect: RECT,
    /// The month, year or decade (mouse wheel changes the month there).
    cal_rect: RECT,
    /// It is a pinned one.
    pin: Option<Pinned>,
}

fn close_flyout() {
    let h = FLYOUT.with(|f| f.replace(0));
    if h != 0 {
        FLYOUT_CLOSED_AT.with(|c| c.set(Some(Instant::now())));
        crate::traydrag::clear_overflow(h);
        crate::slide::close(h);
        unsafe { DestroyWindow(h) };
        taskbar::repaint_all();
    }
}

/// Close whichever flyout is open (Quick Settings opening).
pub fn close_any() {
    close_flyout();
}

fn open_flyout(kind: Kind, anchor: RECT, w: i32, h: i32, center: bool) {
    crate::quick::close();
    let was_open = is_open();
    close_flyout();
    if (was_open || just_closed()) && LAST.with(|l| l.get()) == kind.id() {
        // Clicking the same button again closes it.
        return;
    }
    create_flyout(kind, anchor, w, h, center, true);
}

fn new_flyout(kind: Kind, anchor: RECT, room: i32, dpi: u32) -> Flyout {
    let mark = match &kind {
        Kind::Calendar { month, .. } => {
            let now = today();
            Some(if (now.0, now.1) == *month { now } else { (month.0, month.1, 1) })
        }
        _ => None,
    };
    Flyout { kind, anchor, room, dpi, fonts: Fonts::new(dpi), bb: Default::default(), hot: Hot::None, keys: Hot::None, mark, mouse: None, rects: vec![], list_rect: RECT::default(), cal_rect: RECT::default(), pin: None }
}

fn create_flyout(kind: Kind, anchor: RECT, w: i32, h: i32, center: bool, activate: bool) {
    register();
    let m = unsafe { MonitorFromPoint(POINT { x: (anchor.left + anchor.right) / 2, y: (anchor.top + anchor.bottom) / 2 }, MONITOR_DEFAULTTOPRIMARY) };
    let dpi = taskbar::monitor_dpi(m);
    LAST.with(|l| l.set(kind.id()));
    let room = room(&anchor, dpi);
    let fl = new_flyout(kind, anchor, room, dpi);
    let (w, h) = (sc(w, dpi), fl.height().unwrap_or(sc(h, dpi)));
    let (x, y) = taskbar::popup_origin(&anchor, w, h, sc(12, dpi));
    let hwnd = create_window(fl, "BS_Flyout", "", WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, x, y, w, h, 0);
    if hwnd == 0 {
        return;
    }
    unsafe {
        if center {
            SetPropW(hwnd, wz("BS_CENTER").as_ptr(), 1);
        }
        if FLYOUT_KIND_OVERFLOW.with(|k| k.get()) {
            SetPropW(hwnd, wz("BS_OVERFLOW").as_ptr(), 1);
        }
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, dpi), sc(16, dpi));
        SetWindowRgn(hwnd, rgn, 0);
        crate::slide::open(hwnd);
        if activate {
            ShowWindow(hwnd, SW_SHOW);
            force_foreground(hwnd);
        } else {
            ShowWindow(hwnd, SW_SHOWNA);
        }
    }
    if matches!(FLYOUT_KIND_OVERFLOW.with(|k| k.get()), true) {
        OVF_ANCHOR.with(|a| a.set(anchor));
    }
    FLYOUT.with(|f| f.set(hwnd));
    taskbar::repaint_all();
}

/// Room for the clocks of other time zones above the calendar (96-dpi units).
fn clocks_height(n: usize) -> i32 {
    if n == 0 { 0 } else { n as i32 * 24 + 12 }
}
/// The bell: the notifications.
pub fn show_notifications(anchor: RECT) {
    taskbar::with(|s| s.unread = 0);
    let n = taskbar::with(|s| s.notifications.len()).unwrap_or(0);
    open_flyout(center(), anchor, 380, center_height(n), true);
    taskbar::repaint_all();
}
fn center() -> Kind {
    Kind::Center { scroll: Default::default() }
}
fn center_height(n: usize) -> i32 {
    if n == 0 { 180 } else { (58 + n.min(20) as i32 * 114).min(640) }
}
/// The clock: a watch and the calendar.
pub fn show_calendar(anchor: RECT) {
    // (not inside of the call: the settings would stay locked while it opens)
    let face = config::get().clock_face;
    open_flyout(calendar(face), anchor, 380, 0, false);
    // events of calendar plugins: fresh when the flyout opens
    crate::calendar::sync_soon();
}
fn calendar(face: u8) -> Kind {
    let st = taskbar::local_time();
    Kind::Calendar { face, month: (st.wYear as i32, st.wMonth as i32), view: CalView::Days, day: None, day_scroll: Default::default() }
}
/// `--quick-shot`: the clock's panel with each watch and with a day open, and the bell's.
pub fn screenshot_clock(dir: &str) {
    let dpi = unsafe { GetDpiForSystem() };
    let now = taskbar::local_time();
    for (name, face, open) in [("clock_analog", 0, false), ("clock_digital", 1, false), ("clock_both", 2, false), ("clock_day", 2, true)] {
        let mut f = new_flyout(calendar(face), RECT::default(), sc(1000, dpi), dpi);
        if let Kind::Calendar { day, .. } = &mut f.kind {
            *day = open.then_some((now.wYear as i32, now.wMonth as i32, now.wDay as i32));
        }
        let h = f.height().unwrap_or(0);
        gfx::draw_to_png(&format!("{dir}\\{name}.png"), sc(380, dpi), h, |dc, rc| f.draw(dc, &rc));
    }
    for (name, list) in [("calendar_pinned", false), ("calendar_pinned_events", true)] {
        let mut f = new_flyout(calendar(0), RECT::default(), 0, dpi);
        f.pin = Some(Pinned::new(Kept { list, ..Kept::new(What::Calendar, Spot::of(&RECT::default())) }));
        f.set_list(list);
        gfx::draw_to_png(&format!("{dir}\\{name}.png"), sc(380, dpi), f.height().unwrap_or(0), |dc, rc| f.draw(dc, &rc));
    }
    let (fonts, t, (w, h)) = (Fonts::new(dpi), gfx::theme(), toast_size(dpi));
    let cards = [(tr!("Copy complete"), "File transfers", 0), (tr!("Copy finished with errors"), "File transfers", 1), (tr!("Screenshot saved"), "Screen capture", 0), (tr!("Screen recording saved"), "Screen capture", 0), (tr!("Dentist"), "Calendar", 0), (tr!("Network drive connected"), "Network", 0), (tr!("Something else"), "Some program", 0)];
    gfx::draw_to_png(&format!("{dir}\\cards.png"), w, h * cards.len() as i32, |dc, rc| {
        gfx::fill(dc, &rc, t.bg);
        for (i, (title, source, level)) in cards.into_iter().enumerate() {
            let n = Notification { level, ..notify::make(title, tr!("What it says"), source, notify::Action::None) };
            draw_card(dc, &gfx::rcw(0, i as i32 * h, w, h), &n, &fonts, &t, dpi, false, true);
        }
    });
    let mut f = new_flyout(center(), RECT::default(), 0, dpi);
    gfx::draw_to_png(&format!("{dir}\\bell.png"), sc(380, dpi), sc(center_height(0), dpi), |dc, rc| f.draw(dc, &rc));
    f.pin = Some(Pinned::new(Kept::new(What::Bell, Spot::of(&RECT::default()))));
    gfx::draw_to_png(&format!("{dir}\\bell_pinned.png"), sc(BELL_W.0, dpi), sc(BELL_FIRST, dpi), |dc, rc| f.draw(dc, &rc));
}
thread_local! {
    static FLYOUT_KIND_OVERFLOW: Cell<bool> = const { Cell::new(false) };
    static OVF_ANCHOR: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
}

/// Size (in 96-dpi units) of the hidden-icons grid for `n` icons.
fn overflow_size(n: usize) -> (i32, i32) {
    let cols = 5.min(n.max(1)) as i32;
    let rows = n.div_ceil(5).max(1) as i32;
    (cols * 40 + 16, rows * 40 + 16)
}
fn overflow_count() -> usize {
    let n = taskbar::with(|s| s.overflow_icons.len()).unwrap_or(0);
    // room for the icon being dragged in
    n + crate::traydrag::is_active() as usize
}

fn inputs() -> (Kind, i32) {
    crate::inputlang::refresh(true);
    let list = crate::inputlang::all();
    let h = 52 + list.len() as i32 * INPUT_ROW + 52;
    (Kind::Inputs { sel: crate::inputlang::now(), list }, h)
}
/// `--quick-shot`: the keyboard layouts of this PC as a picture.
pub fn screenshot_inputs(file: &str) {
    let (kind, h) = inputs();
    let dpi = unsafe { GetDpiForSystem() };
    let mut f = new_flyout(kind, RECT::default(), 0, dpi);
    gfx::draw_to_png(file, sc(360, dpi), sc(h, dpi), |dc, rc| f.draw(dc, &rc));
}
/// The language button: the keyboard layouts to choose from.
pub fn show_inputs(anchor: RECT) {
    let (kind, h) = inputs();
    open_flyout(kind, anchor, 360, h, false);
}
/// Win+Space (`by` 1, with Shift -1): the next layout in the list, which shows without taking
/// the focus from where the user types.
pub fn cycle_input(by: i32) {
    let shown = || FLYOUT.with(|f| f.get()).max(0);
    let is_inputs = |h: HWND| h != 0 && unsafe { GetPropW(h, wz("BS_INPUTS").as_ptr()) } != 0;
    if !is_inputs(shown()) {
        let (kind, h) = inputs();
        if crate::inputlang::count() < 2 {
            return;
        }
        crate::quick::close();
        close_flyout();
        create_flyout(kind, taskbar::end_anchor(), 360, h, false, false);
        let h = shown();
        if h == 0 {
            return;
        }
        unsafe { SetPropW(h, wz("BS_INPUTS").as_ptr(), 1) };
    }
    unsafe { SendMessageW(shown(), WM_INPUT_CYCLE, by as WPARAM, 0) };
}
/// Win was let go: type with the chosen one.
pub fn cycle_done() {
    let h = FLYOUT.with(|f| f.get());
    if h != 0 && unsafe { GetPropW(h, wz("BS_INPUTS").as_ptr()) } != 0 {
        unsafe { SendMessageW(h, WM_INPUT_CYCLE, 0, 1) };
    }
}

pub fn show_overflow(anchor: RECT) {
    let (w, h) = overflow_size(overflow_count());
    FLYOUT_KIND_OVERFLOW.with(|k| k.set(true));
    open_flyout(Kind::Overflow, anchor, w, h, false);
    FLYOUT_KIND_OVERFLOW.with(|k| k.set(false));
}
/// Is the hidden-icons flyout open?
pub fn overflow_open() -> bool {
    let h = FLYOUT.with(|f| f.get());
    h != 0 && unsafe { GetPropW(h, wz("BS_OVERFLOW").as_ptr()) } != 0
}
/// Open the hidden icons while an icon is dragged over the chevron (no
/// activation: the drag keeps the mouse capture).
pub fn open_overflow_for_drag(anchor: RECT) {
    close_flyout();
    let (w, h) = overflow_size(overflow_count());
    FLYOUT_KIND_OVERFLOW.with(|k| k.set(true));
    create_flyout(Kind::Overflow, anchor, w, h, false, false);
    FLYOUT_KIND_OVERFLOW.with(|k| k.set(false));
}
/// The hidden icons changed: resize the open flyout to fit them.
pub fn overflow_refresh() {
    if !overflow_open() {
        return;
    }
    let h = FLYOUT.with(|f| f.get());
    let anchor = OVF_ANCHOR.with(|a| a.get());
    let m = unsafe { MonitorFromPoint(POINT { x: (anchor.left + anchor.right) / 2, y: (anchor.top + anchor.bottom) / 2 }, MONITOR_DEFAULTTOPRIMARY) };
    let dpi = taskbar::monitor_dpi(m);
    let (w, hh) = overflow_size(overflow_count());
    let (w, hh) = (sc(w, dpi), sc(hh, dpi));
    let (x, y) = taskbar::popup_origin(&anchor, w, hh, sc(12, dpi));
    unsafe {
        let rgn = CreateRoundRectRgn(0, 0, w + 1, hh + 1, sc(16, dpi), sc(16, dpi));
        crate::slide::set_shape(h, rgn);
        SetWindowPos(h, 0, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    invalidate(h);
}
/// Called from the taskbar's layout (inside painting): refresh afterwards.
pub fn overflow_refresh_later() {
    let h = FLYOUT.with(|f| f.get());
    if h != 0 {
        unsafe { PostMessageW(h, WM_APP + 80, 0, 0) };
    }
}
/// After a drop, let the flyout take activation so a click elsewhere closes it.
pub fn overflow_activate() {
    if overflow_open() {
        force_foreground(FLYOUT.with(|f| f.get()));
    }
}

fn days_in_month(y: i32, m: i32) -> i32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}
/// 0 = Sunday
fn weekday(y: i32, m: i32, d: i32) -> i32 {
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    (y + y / 4 - y / 100 + y / 400 + t[(m - 1) as usize] + d).rem_euclid(7)
}
/// Locale's first day of the week, 0 = Sunday.
pub(crate) fn first_weekday() -> i32 {
    let mut buf = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), 0x100C /*LOCALE_IFIRSTDAYOFWEEK*/, buf.as_mut_ptr(), 4) };
    if n > 0 {
        // 0 = Monday ... 6 = Sunday
        let v = (buf[0] as i32 - '0' as i32).clamp(0, 6);
        (v + 1) % 7
    } else {
        1
    }
}
pub(crate) fn month_name(y: i32, m: i32) -> String {
    let st = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: 1, wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
    let mut buf = [0u16; 64];
    let n = unsafe { GetDateFormatEx(std::ptr::null(), DATE_YEARMONTH, &st, std::ptr::null(), buf.as_mut_ptr(), 64, std::ptr::null()) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        format!("{y}-{m:02}")
    }
}
/// Abbreviated month name of the user's locale ("Jan").
pub(crate) fn month_abbrev(m: i32) -> String {
    // LOCALE_SABBREVMONTHNAME1 = 0x44 ... LOCALE_SABBREVMONTHNAME12 = 0x4F
    let mut buf = [0u16; 32];
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), 0x44 + (m - 1).clamp(0, 11) as u32, buf.as_mut_ptr(), 32) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        [tr!("Jan"), tr!("Feb"), tr!("Mar"), tr!("Apr"), tr!("May"), tr!("Jun"), tr!("Jul"), tr!("Aug"), tr!("Sep"), tr!("Oct"), tr!("Nov"), tr!("Dec")][(m - 1).clamp(0, 11) as usize].into()
    }
}

// ------------------------------------------------------------------ calendar model (pure)

/// What the notification center calendar shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CalView {
    /// A month as a 7 x 6 grid of days.
    Days,
    /// A year as a 4 x 3 grid of months.
    Months,
    /// A decade as a 4 x 3 grid of years (the decade plus one greyed year on each side).
    Years,
}

/// Number of cells taken by the previous month before day 1 (`fw` = first weekday, 0 = Sunday).
pub(crate) fn lead_days(y: i32, m: i32, fw: i32) -> i32 {
    (weekday(y, m, 1) - fw).rem_euclid(7)
}

/// The date in cell `cell` (0..42) of the month grid: (year, month, day, inside the month).
pub(crate) fn day_cell(y: i32, m: i32, fw: i32, cell: i32) -> (i32, i32, i32, bool) {
    let lead = lead_days(y, m, fw);
    let dim = days_in_month(y, m);
    if cell < lead {
        let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
        (py, pm, days_in_month(py, pm) - lead + cell + 1, false)
    } else if cell - lead < dim {
        (y, m, cell - lead + 1, true)
    } else {
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        (ny, nm, cell - lead - dim + 1, false)
    }
}

/// First year of the decade containing `y` (2026 -> 2020).
pub(crate) fn decade_start(y: i32) -> i32 {
    y - y.rem_euclid(10)
}

/// The 12 years of the decade view: (year, inside the decade).
pub(crate) fn decade_cells(y: i32) -> [(i32, bool); 12] {
    let s = decade_start(y);
    std::array::from_fn(|i| {
        let yy = s - 1 + i as i32;
        (yy, (s..s + 10).contains(&yy))
    })
}

/// Move one unit of the current view (month, year or decade); `dir` is -1 or +1.
pub(crate) fn cal_step(view: CalView, (y, m): (i32, i32), dir: i32) -> (i32, i32) {
    match view {
        CalView::Days => {
            let t = y * 12 + (m - 1) + dir;
            (t.div_euclid(12), t.rem_euclid(12) + 1)
        }
        CalView::Months => (y + dir, m),
        CalView::Years => (y + 10 * dir, m),
    }
}

/// Clicking the header zooms out one level.
pub(crate) fn cal_zoom_out(view: CalView) -> CalView {
    match view {
        CalView::Days => CalView::Months,
        _ => CalView::Years,
    }
}

/// Clicking a cell of the year (month 1..=12) or decade (a year) view zooms in.
pub(crate) fn cal_pick(view: CalView, (y, m): (i32, i32), value: i32) -> (CalView, (i32, i32)) {
    match view {
        CalView::Months => (CalView::Days, (y, value.clamp(1, 12))),
        CalView::Years => (CalView::Months, (value, m)),
        CalView::Days => (CalView::Days, (y, m)),
    }
}

/// Header text of the view (the month name comes from the locale).
fn cal_header(view: CalView, (y, m): (i32, i32)) -> String {
    match view {
        CalView::Days => month_name(y, m),
        CalView::Months => y.to_string(),
        CalView::Years => {
            let s = decade_start(y);
            format!("{s} \u{2013} {}", s + 9)
        }
    }
}

pub(crate) fn day_abbrev(dow: i32) -> String {
    // LOCALE_SABBREVDAYNAME1 (Monday) = 0x31 ... 7 (Sunday) = 0x37
    let lc = 0x31 + ((dow + 6) % 7) as u32;
    let mut buf = [0u16; 16];
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), lc, buf.as_mut_ptr(), 16) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize - 1]).chars().take(2).collect()
    } else {
        [tr!("Su"), tr!("Mo"), tr!("Tu"), tr!("We"), tr!("Th"), "Fr", tr!("Sa")][dow as usize].into()
    }
}

impl Flyout {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    /// The calendar's height depends on what it shows; the others keep the one they open with.
    fn height(&self) -> Option<i32> {
        if let Some(p) = &self.pin {
            if p.kept.what == What::Bell {
                return Some(self.s(p.kept.tall).min(self.pin_room()));
            }
            return Some(pinned_sizes(p.kept.events(), self.pin_room(), self.dpi).total());
        }
        match &self.kind {
            Kind::Calendar { face, day, .. } => Some(cal_sizes(*face, crate::clocks::extra().len(), day.is_some(), self.room, self.dpi).total()),
            Kind::Center { .. } => {
                let n = taskbar::with(|s| s.notifications.len()).unwrap_or(0);
                let w = self.s(380 - 24);
                let sum: i32 = taskbar::with(|s| s.notifications.iter().take(20).map(|n| card_height(n, w, &self.fonts, self.dpi, false) + sc(6, self.dpi)).sum::<i32>()).unwrap_or(0);
                Some(if n == 0 { self.s(180) } else { (self.s(58) + sum).min(self.s(640)) }.min(self.room))
            }
            _ => None,
        }
    }
    /// The height there is where it is pinned.
    fn pin_room(&self) -> i32 {
        self.pin.as_ref().map_or(self.room, |p| {
            let m = p.kept.spot.monitor();
            gfx::height(&taskbar::usable_area(m)) - 2 * sc(floating::MARGIN, taskbar::monitor_dpi(m))
        })
    }
    fn pin_width(&self) -> i32 {
        let Some(p) = self.pin.as_ref().filter(|p| p.kept.what == What::Bell) else { return self.s(CAL_W) };
        self.s(p.kept.wide).min(gfx::width(&taskbar::usable_area(p.kept.spot.monitor())))
    }
    /// The place of the pinned one.
    fn place(&self) -> RECT {
        self.pin.as_ref().map_or(RECT::default(), |p| p.kept.spot.rect(self.pin_width(), self.height().unwrap_or(0)))
    }
    fn what(&self) -> What {
        if matches!(self.kind, Kind::Center { .. }) { What::Bell } else { What::Calendar }
    }
    fn save_pin(&self) {
        if let Some(p) = &self.pin {
            Kept { open: true, ..p.kept.clone() }.write();
        }
    }
    /// Pinned: show the events of the day under the month, or not.
    fn set_list(&mut self, on: bool) {
        let Some(p) = &mut self.pin else { return };
        p.kept.list = on;
        if let Kind::Calendar { day, day_scroll, .. } = &mut self.kind {
            *day = on.then_some(p.today);
            day_scroll.pos = 0;
        }
    }
    /// Pinned: the display may have another scale now.
    fn moved(&mut self, hwnd: HWND) {
        self.rescale();
        self.fit(hwnd);
        invalidate(hwnd);
    }
    /// Pinned: draw it for its zoom and its display.
    fn rescale(&mut self) {
        let Some(p) = &self.pin else { return };
        let dpi = p.kept.dpi();
        if dpi != self.dpi {
            self.dpi = dpi;
            self.fonts = Fonts::new(dpi);
        }
    }
    /// The corner of the pinned one at this place. (Its buttons are not at the corners.)
    fn corner(&self, x: i32, y: i32) -> Option<Corner> {
        let p = self.pin.as_ref().filter(|p| !p.float.moving())?;
        let r = client_rect(pinned(p.kept.what));
        Corner::at((r.right, r.bottom), x, y, taskbar::monitor_dpi(p.kept.spot.monitor()))
    }
    /// The hand moves a corner. Of the calendar, the width is how large everything is; with the events under the month,
    /// the rest of the height is theirs. The notifications only get more room.
    fn resize(&mut self, hwnd: HWND) {
        let room = self.pin_room();
        let Some(p) = &mut self.pin else { return };
        let Some((z, _)) = &p.sizing else { return };
        let bell = p.kept.what == What::Bell;
        let (w, h) = z.size(!p.kept.list && !bell);
        let full = taskbar::monitor_dpi(p.kept.spot.monitor()) as f32 / 96.0;
        if bell {
            p.kept.wide = ((w / full).round() as i32).clamp(BELL_W.0, BELL_W.1);
            p.kept.tall = ((h.min(room as f32) / full).round() as i32).clamp(BELL_H.0, BELL_H.1);
        } else {
            let month = (52 + 298) as f32;
            // (all of it has to fit)
            let least = month + if p.kept.list { LIST_LEAST as f32 } else { 0.0 };
            let zoom = (w / CAL_W as f32 / full).min(room as f32 / least / full).clamp(CAL_ZOOMS.0, CAL_ZOOMS.1);
            p.kept.zoom = (zoom * 100.0).round() / 100.0;
            if p.kept.list {
                p.kept.tall = ((h.min(room as f32) / full / p.kept.zoom - month).round() as i32).clamp(LIST_LEAST, LIST_MOST);
            }
        }
        self.rescale();
        let (w, h, round) = (self.pin_width(), self.height().unwrap_or(0), self.s(16));
        let now = client_rect(hwnd);
        if (now.right, now.bottom) != (w, h) {
            if let Some((z, _)) = self.pin.as_ref().and_then(|p| p.sizing.as_ref()) {
                z.put(w, h, round);
            }
        }
    }
    /// The corner was let go. True: there was one.
    fn resized(&mut self, hwnd: HWND) -> bool {
        let Some(p) = &mut self.pin else { return false };
        let Some((_, was)) = p.sizing.take() else { return false };
        if (was.zoom, was.tall, was.wide) != (p.kept.zoom, p.kept.tall, p.kept.wide) {
            p.kept.spot = Spot::of(&window_rect(hwnd));
            self.save_pin();
            self.moved(hwnd);
        }
        true
    }
    /// What was clicked opens something else, so the panel closes; a pinned one stays.
    fn done(&self) {
        if self.pin.is_none() {
            close_flyout();
        }
    }
    /// The menu of a pinned one.
    fn pin_menu(&mut self, hwnd: HWND) {
        let Some((list, top)) = self.pin.as_ref().map(|p| (p.kept.list, p.kept.top)) else { return };
        let menu = Menu::new();
        let bell = self.what() == What::Bell;
        if !bell {
            menu.check(1, tr!("Only the calendar"), !list);
            menu.check(2, tr!("The calendar and the events of the day"), list);
            menu.sep();
        }
        menu.check(3, tr!("Always on top"), top);
        if !bell {
            menu.item(4, tr!("Open the Calendar window"));
            menu.item(5, tr!("Calendar settings..."));
        }
        menu.sep();
        menu.item(6, tr!("Close"));
        let p = cursor_pos();
        match menu.show(hwnd, p.x, p.y) {
            n @ (1 | 2) => {
                self.set_list(n == 2);
                self.save_pin();
                self.fit(hwnd);
            }
            3 => {
                if let Some(p) = &mut self.pin {
                    p.kept.top = !top;
                }
                unsafe { SetWindowPos(hwnd, if top { HWND_NOTOPMOST } else { HWND_TOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
                self.save_pin();
            }
            4 => crate::calwin::open(),
            5 => _ = crate::cpanel::open_uri("ms-settings:dateandtime"),
            6 => unpin(self.what()),
            _ => {}
        }
        invalidate(hwnd);
    }
    /// A notification arrived while the list is open: make room for it, and bring it into view.
    fn new_card(&mut self, hwnd: HWND, at: usize, was: Option<usize>) {
        if !matches!(self.kind, Kind::Center { .. }) {
            return;
        }
        // the keyboard stays at the card it was at
        let moved = |i: usize| {
            if was == Some(i) {
                return at;
            }
            let i = i - was.is_some_and(|w| w < i) as usize;
            i + (i >= at) as usize
        };
        self.keys = match self.keys {
            Hot::Card(i) => Hot::Card(moved(i)),
            Hot::CardClose(i) => Hot::CardClose(moved(i)),
            Hot::CardPart(i, p) => Hot::CardPart(moved(i), p),
            k => k,
        };
        self.hot = Hot::None;
        if self.pin.is_none() {
            if let Some(h) = self.height().filter(|h| *h > client_rect(hwnd).bottom) {
                self.set_height(hwnd, h);
            }
        }
        let r = client_rect(hwnd);
        let (w, view) = (r.right - self.s(24), r.bottom - self.s(58));
        let items = taskbar::with(|s| s.notifications.clone()).unwrap_or_default();
        let heights: Vec<i32> = items.iter().map(|n| card_height(n, w, &self.fonts, self.dpi, false) + self.s(6)).collect();
        if let (Kind::Center { scroll }, Some(h)) = (&mut self.kind, heights.get(at)) {
            let top: i32 = heights[..at].iter().sum();
            scroll.set(heights.iter().sum(), view);
            scroll.ensure_visible(top, top + h);
        }
        self.fading(hwnd);
    }
    /// Draw the new ones again when they change.
    fn fading(&self, hwnd: HWND) {
        match fade(false) {
            Some(ms) => _ = unsafe { SetTimer(hwnd, T_GLOW, ms, std::ptr::null()) },
            None => _ = unsafe { KillTimer(hwnd, T_GLOW) },
        }
        repaint_lists();
    }
    /// A day was opened or closed: the window grows or shrinks away from the taskbar.
    fn fit(&mut self, hwnd: HWND) {
        if self.pin.is_none() && !matches!(self.kind, Kind::Calendar { .. }) {
            return;
        }
        let Some(h) = self.height() else { return };
        let r = client_rect(hwnd);
        if let Some(p) = &self.pin {
            let (to, now) = (self.place(), window_rect(hwnd));
            // (it is fitted when it arrives)
            if p.float.moving() || p.sizing.is_some() || (to.left, to.top, to.right, to.bottom) == (now.left, now.top, now.right, now.bottom) {
                return;
            }
            let (w, h) = (gfx::width(&to), gfx::height(&to));
            unsafe {
                crate::slide::set_shape(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, self.s(16), self.s(16)));
                SetWindowPos(hwnd, 0, to.left, to.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            return;
        }
        if r.bottom != h {
            self.set_height(hwnd, h);
        }
    }
    /// The panel of a button: another height, from the taskbar.
    fn set_height(&self, hwnd: HWND, h: i32) {
        let r = client_rect(hwnd);
        let (x, y) = taskbar::popup_origin(&self.anchor, r.right, h, self.s(12));
        unsafe {
            SetWindowPos(hwnd, 0, x, y, r.right, h, SWP_NOZORDER | SWP_NOACTIVATE);
            crate::slide::set_shape(hwnd, CreateRoundRectRgn(0, 0, r.right + 1, h + 1, self.s(16), self.s(16)));
        }
    }
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        gfx::fill(dc, r, theme_bg(&t));
        gfx::round_frame(dc, &gfx::rc(0, 0, r.right, r.bottom), self.s(8), t.border);
        self.rects.clear();
        let s = |v| sc(v, self.dpi);
        let hot = self.hot;
        let (room, pin) = (self.pin_room(), self.pin.as_ref().map(|p| (p.kept.list, p.kept.events())));
        let hot_fill = |dc, rr: &RECT, h: Hot| {
            if hot == h {
                gfx::round_fill(dc, rr, s(4), t.hover);
            }
        };
        match &mut self.kind {
            Kind::Center { scroll } => {
                let dnd = crate::quiet::on();
                // header
                // (the pinned one has the button that closes it there)
                let pr = gfx::rc(r.right - s(48), s(10), r.right - s(14), s(44));
                let on = pin.is_none() && pinned(What::Bell) != 0;
                if on {
                    gfx::round_fill(dc, &pr, s(4), t.sel);
                }
                hot_fill(dc, &pr, Hot::Pin);
                gfx::glyph(dc, self.fonts.icon, if pin.is_some() { g::CLOSE } else if on { g::UNPIN } else { g::PIN }, &pr, if on { t.accent } else { t.text });
                self.rects.push((pr, Hot::Pin));
                gfx::label(dc, tr!("Notifications"), &gfx::rc(s(16), s(10), r.right - s(186), s(44)), t.text, self.fonts.title);
                let cr = gfx::rc(r.right - s(138), s(12), r.right - s(52), s(40));
                hot_fill(dc, &cr, Hot::ClearAll);
                gfx::text(dc, tr!("Clear all"), &cr, t.accent, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                self.rects.push((cr, Hot::ClearAll));
                let dr = gfx::rc(r.right - s(178), s(12), r.right - s(142), s(40));
                if dnd {
                    gfx::round_fill(dc, &dr, s(4), t.sel);
                } else {
                    hot_fill(dc, &dr, Hot::Dnd);
                }
                gfx::glyph(dc, self.fonts.icon, if dnd { g::BELL_OFF } else { g::BELL }, &dr, if dnd { t.accent } else { t.text });
                self.rects.push((dr, Hot::Dnd));
                // list
                let list = gfx::rc(s(8), s(50), r.right - s(8), r.bottom - s(8));
                self.list_rect = list;
                let items = taskbar::with(|sh| sh.notifications.clone()).unwrap_or_default();
                let heights: Vec<i32> = items.iter().map(|n| card_height(n, gfx::width(&list) - s(8), &self.fonts, self.dpi, false)).collect();
                scroll.set(heights.iter().map(|h| h + s(6)).sum::<i32>(), gfx::height(&list));
                unsafe {
                    let sv = SaveDC(dc);
                    IntersectClipRect(dc, list.left, list.top, list.right, list.bottom);
                    if items.is_empty() {
                        gfx::text(dc, tr!("No new notifications"), &list, t.dim, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                    }
                    let mut next = list.top - scroll.pos;
                    for (i, n) in items.iter().enumerate() {
                        let (y, card_h) = (next, heights[i]);
                        next += card_h + s(6);
                        let cr = gfx::rc(list.left, y, list.right - s(8), y + card_h);
                        if cr.bottom < list.top || cr.top > list.bottom {
                            continue;
                        }
                        let over = hot == Hot::Card(i) || hot == Hot::CardClose(i) || matches!(hot, Hot::CardPart(k, _) if k == i);
                        let card_bg = if over { t.hover } else if t.dark { gfx::rgb(44, 44, 44) } else { gfx::rgb(255, 255, 255) };
                        let lit = glow(n);
                        gfx::round_fill(dc, &cr, s(6), gfx::blend(t.accent, card_bg, 0.2 * lit));
                        if lit > 0.0 {
                            gfx::round_frame(dc, &cr, s(6), gfx::blend(t.accent, card_bg, lit));
                        }
                        let close = gfx::rcw(cr.right - s(36), cr.top + s(6), s(28), s(28));
                        self.rects.push((close, Hot::CardClose(i)));
                        if let Action::App(a) = &n.action {
                            let part = if let Hot::CardPart(k, p) = hot { Some(p).filter(|_| k == i) } else { None };
                            let parts = toastcard::draw(dc, &cr, n, a, &self.fonts, &t, self.dpi, false, part, &[]);
                            self.rects.extend(parts.into_iter().map(|(r, p)| (r, Hot::CardPart(i, p))));
                            if over {
                                draw_close(dc, &close, &self.fonts, &t, self.dpi, hot == Hot::CardClose(i));
                            }
                        } else {
                            draw_card(dc, &cr, n, &self.fonts, &t, self.dpi, hot == Hot::CardClose(i), over);
                        }
                        self.rects.push((cr, Hot::Card(i)));
                    }
                    let track = gfx::rc(list.right - s(8), list.top, list.right, list.bottom);
                    scroll.draw(dc, &track, &t, self.dpi);
                    RestoreDC(dc, sv);
                }
            }
            Kind::Calendar { face, month, view, day, day_scroll } => {
                let clocks = if pin.is_some() { vec![] } else { crate::clocks::extra() };
                let z = match pin {
                    Some((_, events)) => pinned_sizes(events, room, self.dpi),
                    None => cal_sizes(*face, clocks.len(), day.is_some(), room, self.dpi),
                };
                let now = taskbar::local_time();
                let today = (now.wYear as i32, now.wMonth as i32, now.wDay as i32);
                // the date, and the buttons, from the right
                let buttons = match pin {
                    Some((list, _)) => [(Hot::Pin, g::CLOSE, false), (Hot::CalendarWindow, g::CALENDAR, false), (Hot::CalList, g::LIST, list)],
                    None => {
                        let pinned = pinned(What::Calendar) != 0;
                        [(Hot::ClockSettings, g::SETTINGS, false), (Hot::CalendarWindow, g::CALENDAR, false), (Hot::Pin, if pinned { g::UNPIN } else { g::PIN }, pinned)]
                    }
                };
                let mut right = r.right - s(14);
                for (h, gl, on) in buttons {
                    let b = gfx::rc(right - s(34), s(10), right, s(44));
                    if on {
                        gfx::round_fill(dc, &b, s(4), t.sel);
                    }
                    hot_fill(dc, &b, h);
                    gfx::glyph(dc, self.fonts.icon, gl, &b, if on { t.accent } else { t.text });
                    self.rects.push((b, h));
                    right = b.left - s(2);
                }
                let ds = taskbar::fmt_long_date(&now);
                let dw = gfx::measure(dc, self.fonts.title, &ds);
                let tr = gfx::rc(s(10), s(10), (s(10) + dw + s(12)).min(right - s(2)), s(44));
                hot_fill(dc, &tr, Hot::CalToday);
                gfx::label(dc, &ds, &gfx::rc(tr.left + s(6), tr.top, tr.right, tr.bottom), t.text, self.fonts.title);
                self.rects.push((tr, Hot::CalToday));
                // the watch, then the clocks of other time zones
                let mut top = z.head;
                if z.watch > 0 {
                    crate::watch::draw(dc, &gfx::rc(0, top, r.right, top + z.watch), *face, &now, &t, self.dpi);
                    top += z.watch;
                }
                for (i, (name, time)) in clocks.iter().enumerate() {
                    let y = top + s(4) + i as i32 * s(24);
                    let w = gfx::measure(dc, self.fonts.bold, time);
                    gfx::label(dc, name, &gfx::rc(s(16), y, r.right - s(28) - w, y + s(24)), t.dim, self.fonts.ui);
                    gfx::label(dc, time, &gfx::rc(r.right - s(18) - w, y, r.right - s(16), y + s(24)), t.text, self.fonts.bold);
                }
                top += z.clocks;
                // the open day's events: on the side the window grows to, so the days stay in place
                let day_top = if pin.is_some() || config::get().tb_edge == config::EDGE_TOP { top + z.grid } else { top };
                if day_top == top {
                    top += z.day;
                }
                self.list_rect = RECT::default();
                if let Some((dy, dm, dd)) = *day {
                    let pr = gfx::rc(0, day_top, r.right, day_top + z.day);
                    self.list_rect = pr;
                    gfx::hline(dc, 0, r.right, pr.top, t.border);
                    let st = SYSTEMTIME { wYear: dy as u16, wMonth: dm as u16, wDayOfWeek: crate::flyouts::weekday(dy, dm, dd) as u16, wDay: dd as u16, wHour: 0, wMinute: 0, wSecond: 0, wMilliseconds: 0 };
                    let head = taskbar::fmt_long_date(&st);
                    gfx::label(dc, &head, &gfx::rc(s(16), pr.top + s(6), r.right - s(90), pr.top + s(38)), t.text, self.fonts.bold);
                    let add = if pin.is_some() { gfx::rc(r.right - s(46), pr.top + s(6), r.right - s(12), pr.top + s(38)) } else { gfx::rc(r.right - s(84), pr.top + s(6), r.right - s(50), pr.top + s(38)) };
                    let cls = gfx::rc(r.right - s(46), pr.top + s(6), r.right - s(12), pr.top + s(38));
                    hot_fill(dc, &add, Hot::DayAdd);
                    gfx::glyph(dc, self.fonts.icon_sm, g::ADD, &add, t.accent);
                    self.rects.push((add, Hot::DayAdd));
                    if pin.is_none() {
                        hot_fill(dc, &cls, Hot::DayClose);
                        gfx::glyph(dc, self.fonts.icon_sm, '\u{E711}', &cls, t.dim);
                        self.rects.push((cls, Hot::DayClose));
                    }
                    let el = gfx::rc(s(8), pr.top + s(42), r.right - s(8), pr.bottom - s(6));
                    let evs = crate::calendar::events_on(dy as i64, dm as i64, dd as i64);
                    let row_h = s(46);
                    day_scroll.set(evs.len() as i32 * (row_h + s(4)), gfx::height(&el));
                    unsafe {
                        let sv = SaveDC(dc);
                        IntersectClipRect(dc, el.left, el.top, el.right, el.bottom);
                        if evs.is_empty() {
                            gfx::text(dc, tr!("No events. Add one with +"), &el, t.dim, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                        }
                        for (i, e) in evs.iter().enumerate() {
                            let y0 = el.top + i as i32 * (row_h + s(4)) - day_scroll.pos;
                            let rr = gfx::rc(el.left, y0, el.right - s(8), y0 + row_h);
                            if rr.bottom < el.top || rr.top > el.bottom {
                                continue;
                            }
                            gfx::round_fill(dc, &rr, s(6), if hot == Hot::DayEvent(i) { t.hover } else if t.dark { gfx::rgb(44, 44, 44) } else { gfx::rgb(255, 255, 255) });
                            let col = crate::calendar::event_color(e).unwrap_or(t.accent);
                            gfx::round_fill(dc, &gfx::rc(rr.left + s(6), rr.top + s(8), rr.left + s(10), rr.bottom - s(8)), s(2), col);
                            let when = crate::calendar::when_text(e, dy as i64, dm as i64, dd as i64);
                            gfx::label(dc, if e.title.is_empty() { tr!("(No title)") } else { &e.title }, &gfx::rc(rr.left + s(18), rr.top + s(4), rr.right - s(8), rr.top + s(24)), t.text, self.fonts.bold);
                            let mut sub = if e.location.is_empty() { when } else { format!("{when} \u{00b7} {}", e.location) };
                            if let Some(from) = crate::calendar::source(e) {
                                sub.push_str(&format!(" \u{00b7} {from}"));
                            }
                            gfx::label(dc, &sub, &gfx::rc(rr.left + s(18), rr.top + s(24), rr.right - s(8), rr.bottom - s(4)), t.dim, self.fonts.small);
                            self.rects.push((rr, Hot::DayEvent(i)));
                        }
                        let track = gfx::rc(el.right - s(6), el.top, el.right, el.bottom);
                        day_scroll.draw(dc, &track, &t, self.dpi);
                        RestoreDC(dc, sv);
                    }
                }
                gfx::hline(dc, 0, r.right, top, t.border);
                let top = top - s(32);
                let (y, m) = *month;
                let view = *view;
                let head = cal_header(view, (y, m));
                let hw = gfx::measure(dc, self.fonts.bold, &head);
                // Like Windows, the header is a button only while there is a level to zoom out to.
                let mr = gfx::rc(s(10), top + s(40), (s(10) + hw + s(16)).min(r.right - s(92)), top + s(70));
                if view != CalView::Years {
                    hot_fill(dc, &mr, Hot::CalHeader);
                    self.rects.push((mr, Hot::CalHeader));
                }
                gfx::label(dc, &head, &gfx::rc(mr.left + s(6), mr.top, mr.right, mr.bottom), t.text, self.fonts.bold);
                let pr = gfx::rc(r.right - s(84), top + s(40), r.right - s(52), top + s(70));
                let nr = gfx::rc(r.right - s(48), top + s(40), r.right - s(16), top + s(70));
                hot_fill(dc, &pr, Hot::CalPrev);
                hot_fill(dc, &nr, Hot::CalNext);
                gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_UP, &pr, t.text);
                gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_DOWN, &nr, t.text);
                self.rects.push((pr, Hot::CalPrev));
                self.rects.push((nr, Hot::CalNext));
                let gx = s(16);
                let gy = top + s(76);
                let gw = r.right - s(32);
                let ch = s(34);
                self.cal_rect = gfx::rc(0, top + s(32), r.right, top + s(32) + z.grid);
                match view {
                    CalView::Days => {
                        let fw = first_weekday();
                        let cw = gw / 7;
                        // days with events get a dot (the month and its neighbours shown in the grid)
                        let mut busy: std::collections::HashMap<(i32, i32), std::collections::HashSet<i64>> = Default::default();
                        let open_day = *day;
                        for c in 0..7 {
                            let dow = (fw + c) % 7;
                            gfx::text(dc, &day_abbrev(dow), &gfx::rcw(gx + c * cw, gy, cw, s(26)), t.dim, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                        }
                        for cell in 0..42 {
                            let (row, col) = (cell / 7, cell % 7);
                            let (cy, cm, d, inside) = day_cell(y, m, fw, cell);
                            let cr = gfx::rcw(gx + col * cw, gy + s(28) + row * ch, cw, ch);
                            let cc = gfx::rcw((cr.left + cr.right) / 2 - s(15), (cr.top + cr.bottom) / 2 - s(15), s(30), s(30));
                            let is_today = (cy, cm, d) == today;
                            let has = busy.entry((cy, cm)).or_insert_with(|| crate::calendar::days_with_events(cy as i64, cm as i64)).contains(&(d as i64));
                            if open_day == Some((cy, cm, d)) && !is_today {
                                gfx::round_frame(dc, &cc, s(15), t.accent);
                            }
                            if is_today {
                                gfx::round_fill(dc, &cc, s(15), if hot == Hot::CalDay(cell) { gfx::blend(t.accent, t.text, 0.85) } else { t.accent });
                            } else if hot == Hot::CalDay(cell) {
                                gfx::round_fill(dc, &cc, s(15), t.hover);
                            }
                            let col_ = if is_today {
                                t.accent_text
                            } else if inside {
                                t.text
                            } else {
                                t.dim
                            };
                            gfx::text(dc, &d.to_string(), &cr, col_, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                            if has {
                                let dot = gfx::rcw((cr.left + cr.right) / 2 - s(2), cc.bottom - s(6), s(4), s(4));
                                gfx::round_fill(dc, &dot, s(4), if is_today { t.accent_text } else { t.accent });
                            }
                            self.rects.push((cr, Hot::CalDay(cell)));
                        }
                    }
                    CalView::Months | CalView::Years => {
                        // 4 x 3 grid over the same area as the day grid.
                        let cw = gw / 4;
                        let rh = (s(28) + 6 * ch) / 3;
                        let cells: Vec<(i32, String, bool, bool)> = if view == CalView::Months {
                            (1..=12).map(|mm| (mm, month_abbrev(mm), true, (y, mm) == (today.0, today.1))).collect()
                        } else {
                            decade_cells(y).iter().map(|&(yy, inside)| (yy, yy.to_string(), inside, yy == today.0)).collect()
                        };
                        for (i, (value, text, inside, current)) in cells.into_iter().enumerate() {
                            let (row, col) = (i as i32 / 4, i as i32 % 4);
                            let cr = gfx::rcw(gx + col * cw, gy + row * rh, cw, rh);
                            let cc = gfx::rcw((cr.left + cr.right) / 2 - s(28), (cr.top + cr.bottom) / 2 - s(28), s(56), s(56));
                            let hov = hot == Hot::CalCell(value);
                            if current {
                                gfx::round_fill(dc, &cc, s(28), if hov { gfx::blend(t.accent, t.text, 0.85) } else { t.accent });
                            } else if hov {
                                gfx::round_fill(dc, &cc, s(28), t.hover);
                            }
                            let fg = if current {
                                t.accent_text
                            } else if inside {
                                t.text
                            } else {
                                t.dim
                            };
                            gfx::text(dc, &text, &cr, fg, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                            self.rects.push((cr, Hot::CalCell(value)));
                        }
                    }
                }
            }
            Kind::Inputs { list, sel } => {
                gfx::label(dc, tr!("Keyboard layout"), &gfx::rc(s(16), s(10), r.right, s(42)), t.text, self.fonts.bold);
                let w = gfx::measure(dc, self.fonts.bold, tr!("Keyboard layout"));
                gfx::label(dc, "Win + Space", &gfx::rc(s(30) + w, s(10), r.right, s(42)), t.dim, self.fonts.small);
                for (i, x) in list.iter().enumerate() {
                    let y = s(48) + i as i32 * s(INPUT_ROW);
                    let rr = gfx::rc(s(6), y, r.right - s(6), y + s(INPUT_ROW) - s(4));
                    if i == *sel {
                        gfx::round_fill(dc, &rr, s(4), t.press);
                        gfx::round_fill(dc, &gfx::rcw(rr.left, (rr.top + rr.bottom) / 2 - s(9), s(3), s(18)), s(1), t.accent);
                    } else {
                        hot_fill(dc, &rr, Hot::Input(i));
                    }
                    gfx::label(dc, &x.code, &gfx::rc(rr.left + s(12), rr.top + s(6), rr.left + s(56), rr.top + s(28)), t.text, self.fonts.ui);
                    gfx::label(dc, &x.language, &gfx::rc(rr.left + s(58), rr.top + s(6), rr.right - s(8), rr.top + s(28)), t.text, self.fonts.ui);
                    gfx::label(dc, &x.layout, &gfx::rc(rr.left + s(58), rr.top + s(28), rr.right - s(8), rr.bottom - s(6)), t.dim, self.fonts.small);
                    self.rects.push((rr, Hot::Input(i)));
                }
                let y = s(48) + list.len() as i32 * s(INPUT_ROW) + s(2);
                gfx::fill(dc, &gfx::rc(1, y, r.right - 1, y + 1), t.border);
                let rr = gfx::rc(s(6), y + s(7), r.right - s(6), y + s(43));
                hot_fill(dc, &rr, Hot::InputSettings);
                gfx::label(dc, tr!("More keyboard settings"), &gfx::rc(rr.left + s(12), rr.top, rr.right, rr.bottom), t.text, self.fonts.ui);
                self.rects.push((rr, Hot::InputSettings));
            }
            Kind::Overflow => {
                let (list, spill) = taskbar::with(|sh| (sh.overflow_icons.clone(), sh.overflow_spill)).unwrap_or_default();
                let dragged = crate::traydrag::dragging_key();
                let target = crate::traydrag::target();
                let cell = |k: usize| gfx::rcw(s(8) + (k as i32 % 5) * s(40), s(8) + (k as i32 / 5) * s(40), s(40), s(40));
                // Display order with the dragged icon taken out and a gap
                // where it would land.
                let shown: Vec<(usize, String, HICON)> = list
                    .iter()
                    .filter_map(|&i| taskbar::with(|sh| sh.tray.icons.get(i).map(|x| (i, x.key.clone(), x.icon))).flatten())
                    .filter(|(_, k, _)| dragged.as_deref() != Some(k.as_str()))
                    .collect();
                let gap = match target {
                    Some((true, k)) => Some((k + spill).min(shown.len())),
                    _ => None,
                };
                let mut slots = vec![];
                let mut pos = 0;
                for (n, (i, _, ic)) in shown.iter().enumerate() {
                    if gap == Some(n) {
                        let g = cell(pos);
                        gfx::round_frame(dc, &gfx::inflate(&g, -s(4), -s(4)), s(4), t.accent);
                        pos += 1;
                    }
                    let cr = cell(pos);
                    pos += 1;
                    hot_fill(dc, &cr, Hot::Tray(*i));
                    if *ic != 0 {
                        let ip = s(16);
                        crate::thumbs::draw_hicon(dc, *ic, (cr.left + cr.right - ip) / 2, (cr.top + cr.bottom - ip) / 2, ip);
                    }
                    self.rects.push((cr, Hot::Tray(*i)));
                    slots.push(cr);
                }
                if gap == Some(shown.len()) {
                    let g = cell(pos);
                    gfx::round_frame(dc, &gfx::inflate(&g, -s(4), -s(4)), s(4), t.accent);
                }
                // Publish the slots without the gap (screen coordinates).
                let hwnd = FLYOUT.with(|f| f.get());
                let mut org = POINT { x: 0, y: 0 };
                unsafe { ClientToScreen(hwnd, &mut org) };
                let scr: Vec<RECT> = (0..shown.len()).map(|k| {
                    let c = cell(k);
                    gfx::rc(c.left + org.x, c.top + org.y, c.right + org.x, c.bottom + org.y)
                }).collect();
                crate::traydrag::publish_overflow(hwnd, scr, spill);
            }
        }
        if self.keys != Hot::None {
            let focus = match (&self.kind, self.keys) {
                (Kind::Calendar { month, view: CalView::Days, .. }, Hot::CalDay(_)) => {
                    let target = self.mark.unwrap_or((month.0, month.1, 1));
                    self.rects.iter().find_map(|(r, h)| {
                        if let Hot::CalDay(i) = h {
                            let (y, m, d, _) = day_cell(month.0, month.1, first_weekday(), *i);
                            if (y, m, d) == target { return Some(*r); }
                        }
                        None
                    })
                }
                (_, h) => self.rects.iter().find_map(|(r, x)| if *x == h { Some(*r) } else { None }),
            };
            if let Some(mut rr) = focus {
                if matches!(self.keys, Hot::Card(_) | Hot::CardClose(_) | Hot::CardPart(_, _) | Hot::DayEvent(_)) {
                    rr.top = rr.top.max(self.list_rect.top);
                    rr.bottom = rr.bottom.min(self.list_rect.bottom);
                }
                if gfx::width(&rr) > 6 && gfx::height(&rr) > 6 {
                    gfx::round_frame(dc, &gfx::inflate(&rr, -1, -1), s(5), t.accent);
                    gfx::round_frame(dc, &gfx::inflate(&rr, -3, -3), s(4), t.accent);
                }
            }
        }
    }
    fn hit(&self, x: i32, y: i32) -> Hot {
        self.rects.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| *h).unwrap_or(Hot::None)
    }
    /// Where Tab goes, in the order they are read; the days or months are one stop.
    fn stops(&self) -> Vec<Hot> {
        let mut places: Vec<(RECT, Hot)> = self.rects.iter().copied().filter(|(_, h)| !matches!(h, Hot::None | Hot::Tray(_) | Hot::CalDay(_) | Hot::CalCell(_) | Hot::Card(_) | Hot::CardClose(_) | Hot::DayEvent(_))).collect();
        match &self.kind {
            Kind::Center { scroll } => {
                let items = taskbar::with(|s| s.notifications.clone()).unwrap_or_default();
                let mut y = self.list_rect.top - scroll.pos;
                for (i, n) in items.iter().enumerate() {
                    let h = card_height(n, gfx::width(&self.list_rect) - self.s(8), &self.fonts, self.dpi, false);
                    places.push((gfx::rc(self.list_rect.left, y, self.list_rect.right, y + h), Hot::Card(i)));
                    places.push((gfx::rc(self.list_rect.right - self.s(44), y, self.list_rect.right, y + self.s(34)), Hot::CardClose(i)));
                    y += h + self.s(6);
                }
            }
            Kind::Calendar { month, view, day, day_scroll, .. } => {
                match view {
                    CalView::Days => {
                        if let Some((r, _)) = self.rects.iter().find(|(_, h)| matches!(h, Hot::CalDay(_))) {
                            places.push((*r, Hot::CalDay(0)));
                        }
                    }
                    CalView::Months | CalView::Years => {
                        if let Some((r, _)) = self.rects.iter().find(|(_, h)| matches!(h, Hot::CalCell(_))) {
                            let value = if *view == CalView::Months { month.1 } else { month.0 };
                            places.push((*r, Hot::CalCell(value)));
                        }
                    }
                }
                if let Some((y, m, d)) = day {
                    let count = crate::calendar::events_on(*y as i64, *m as i64, *d as i64).len();
                    let top = self.list_rect.top + self.s(42) - day_scroll.pos;
                    for i in 0..count {
                        let row = top + i as i32 * self.s(50);
                        places.push((gfx::rc(self.s(8), row, self.list_rect.right - self.s(8), row + self.s(46)), Hot::DayEvent(i)));
                    }
                }
            }
            _ => {}
        }
        places.sort_by_key(|(r, _)| (r.top / self.s(16).max(1), r.left, r.top));
        let mut out = Vec::new();
        for (_, h) in places {
            let same = |a: Hot, b: Hot| a == b || matches!((a, b), (Hot::CalDay(_), Hot::CalDay(_)) | (Hot::CalCell(_), Hot::CalCell(_)));
            if !out.iter().any(|&old| same(old, h)) {
                out.push(h);
            }
        }
        out
    }
    /// Scrolls to what the keyboard is at.
    fn show_key(&mut self) {
        let dpi = self.dpi;
        let changed = match (&mut self.kind, self.keys) {
            (Kind::Center { scroll }, Hot::Card(i) | Hot::CardClose(i) | Hot::CardPart(i, _)) => {
                let items = taskbar::with(|s| s.notifications.clone()).unwrap_or_default();
                let mut top = 0;
                for n in items.iter().take(i) {
                    top += card_height(n, gfx::width(&self.list_rect) - sc(8, dpi), &self.fonts, dpi, false) + sc(6, dpi);
                }
                let h = items.get(i).map(|n| card_height(n, gfx::width(&self.list_rect) - sc(8, dpi), &self.fonts, dpi, false)).unwrap_or(0);
                scroll.ensure_visible(top, top + h)
            }
            (Kind::Calendar { day_scroll, .. }, Hot::DayEvent(i)) => {
                let top = i as i32 * sc(50, dpi);
                day_scroll.ensure_visible(top, top + sc(46, dpi))
            }
            _ => false,
        };
        if changed {
            self.hot = Hot::None;
        }
    }
    fn key(&mut self, hwnd: HWND, vk: u32) -> bool {
        if !matches!(self.kind, Kind::Center { .. } | Kind::Calendar { .. }) {
            return false;
        }
        if matches!(vk, VK_ESCAPE | VK_BACK) {
            if let Kind::Calendar { day, .. } = &mut self.kind {
                if day.is_some() {
                    if self.pin.is_some() {
                        self.set_list(false);
                        self.save_pin();
                        self.fit(hwnd);
                        self.keys = Hot::CalDay(0);
                        invalidate(hwnd);
                    } else {
                        self.keys = Hot::CalDay(0);
                        self.click(hwnd, Hot::DayClose);
                    }
                    return true;
                }
            }
            if vk == VK_ESCAPE {
                if self.pin.is_none() {
                    close_flyout();
                }
                return true;
            }
            return false;
        }
        if vk == VK_TAB || matches!(self.kind, Kind::Center { .. }) && matches!(vk, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
            let stops = self.stops();
            if stops.is_empty() {
                return true;
            }
            let back = if vk == VK_TAB { key_down(VK_SHIFT) } else { matches!(vk, VK_LEFT | VK_UP) };
            let at = stops.iter().position(|&h| h == self.keys || matches!((h, self.keys), (Hot::CalDay(_), Hot::CalDay(_)) | (Hot::CalCell(_), Hot::CalCell(_))));
            let next = match at {
                Some(i) if back => (i + stops.len() - 1) % stops.len(),
                Some(i) => (i + 1) % stops.len(),
                None if back => stops.len() - 1,
                None => 0,
            };
            self.keys = stops[next];
            self.show_key();
            invalidate(hwnd);
            return true;
        }
        if vk == VK_DELETE {
            if let Kind::Center { .. } = self.kind {
                if let Hot::Card(i) | Hot::CardClose(i) | Hot::CardPart(i, _) = self.keys {
                    let count = taskbar::with(|s| s.notifications.len()).unwrap_or(0);
                    self.keys = if count > 1 { Hot::Card(i.min(count - 2)) } else { Hot::ClearAll };
                    self.click(hwnd, Hot::CardClose(i));
                    self.show_key();
                    invalidate(hwnd);
                    return true;
                }
            }
        }
        if let Kind::Calendar { month, view, .. } = &mut self.kind {
            if matches!(vk, VK_HOME | VK_PRIOR | VK_NEXT) {
                let current = self.mark.unwrap_or((month.0, month.1, 1));
                let date = if vk == VK_HOME {
                    today()
                } else {
                    let dir = if vk == VK_PRIOR { -1 } else { 1 };
                    let by = if key_down(VK_CONTROL) { 12 } else { 1 };
                    let (y, m) = cal_step(CalView::Days, *month, dir * by);
                    (y, m, current.2.min(days_in_month(y, m)))
                };
                *month = (date.0, date.1);
                *view = CalView::Days;
                self.mark = Some(date);
                self.keys = Hot::CalDay(0);
                invalidate(hwnd);
                return true;
            }
            if matches!(vk, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) {
                let by = match vk { VK_LEFT => -1, VK_RIGHT => 1, VK_UP => if *view == CalView::Days { -7 } else { -4 }, _ => if *view == CalView::Days { 7 } else { 4 } };
                if *view == CalView::Days && matches!(self.keys, Hot::None | Hot::CalDay(_)) {
                    let (y, m, d) = self.mark.unwrap_or((month.0, month.1, 1));
                    let n = crate::calendar::days_from_civil(y as i64, m as i64, d as i64) + by as i64;
                    let (y, m, d) = crate::calendar::civil_from_days(n);
                    if (1..=9999).contains(&y) {
                        self.mark = Some((y as i32, m as i32, d as i32));
                        *month = (y as i32, m as i32);
                    }
                    self.keys = Hot::CalDay(0);
                    invalidate(hwnd);
                    return true;
                }
                if *view != CalView::Days && matches!(self.keys, Hot::None | Hot::CalCell(_)) {
                    let first = if *view == CalView::Months { 1 } else { decade_start(month.0) - 1 };
                    let value = match self.keys { Hot::CalCell(v) => v, _ => if *view == CalView::Months { month.1 } else { month.0 } };
                    self.keys = Hot::CalCell(first + (value - first + by).clamp(0, 11));
                    invalidate(hwnd);
                    return true;
                }
            }
        }
        if matches!(vk, VK_RETURN | VK_SPACE) {
            let hot = match (&self.kind, self.keys) {
                (Kind::Calendar { month, view: CalView::Days, .. }, Hot::CalDay(_)) => {
                    let target = self.mark.unwrap_or((month.0, month.1, 1));
                    self.rects.iter().find_map(|(_, h)| {
                        if let Hot::CalDay(i) = h {
                            let (y, m, d, _) = day_cell(month.0, month.1, first_weekday(), *i);
                            if (y, m, d) == target { return Some(*h); }
                        }
                        None
                    }).unwrap_or(Hot::None)
                }
                (_, h @ Hot::CalCell(_)) => self.rects.iter().find_map(|(_, x)| if *x == h { Some(*x) } else { None }).unwrap_or(Hot::None),
                (_, h) => h,
            };
            if hot != Hot::None {
                self.click(hwnd, hot);
            }
            return true;
        }
        false
    }
    fn click(&mut self, hwnd: HWND, h: Hot) {
        match h {
            Hot::ClearAll => {
                let all = taskbar::with(|s| std::mem::take(&mut s.notifications)).unwrap_or_default();
                for n in &all {
                    dismiss_tray(n);
                }
                wpn::dismiss(all.iter().filter_map(|n| if let Action::App(a) = &n.action { Some(a.clone()) } else { None }).collect());
            }
            Hot::Input(i) => {
                crate::inputlang::choose(i);
                close_flyout();
                return;
            }
            Hot::InputSettings => {
                close_flyout();
                crate::cpanel::open_uri("ms-settings:regionlanguage");
                return;
            }
            Hot::ClockSettings => {
                self.done();
                crate::cpanel::open_uri("ms-settings:dateandtime");
                return;
            }
            Hot::CalendarWindow => {
                self.done();
                crate::calwin::open();
                return;
            }
            Hot::Pin if pinned(self.what()) != 0 => unpin(self.what()),
            Hot::Pin => {
                let (what, here) = (self.what(), window_rect(hwnd));
                close_flyout();
                pin(what, &here);
                write_open_pin(what);
                return;
            }
            Hot::CalList => {
                let on = self.pin.as_ref().is_some_and(|p| !p.kept.list);
                self.set_list(on);
                self.save_pin();
                self.fit(hwnd);
            }
            Hot::Dnd => crate::quiet::toggle(),
            Hot::CardClose(i) => {
                if let Some(n) = taskbar::with(|s| if i < s.notifications.len() { Some(s.notifications.remove(i)) } else { None }).flatten() {
                    dismiss_tray(&n);
                    if let Action::App(a) = &n.action {
                        wpn::dismiss(vec![a.clone()]);
                    }
                }
            }
            Hot::CardPart(i, p) => {
                let Some(n) = taskbar::with(|s| s.notifications.get(i).cloned()).flatten() else { return };
                self.done();
                match p {
                    Part::Button(b) => press(&n, b, vec![]),
                    _ => show_toast(n, true),
                }
                return;
            }
            Hot::Card(i) => {
                let n = taskbar::with(|s| if i < s.notifications.len() { Some(s.notifications.remove(i)) } else { None }).flatten();
                if let Some(n) = n {
                    self.done();
                    // (a pinned one shows the same list)
                    repaint_lists();
                    perform(&n);
                    return;
                }
            }
            Hot::CalPrev | Hot::CalNext | Hot::CalToday | Hot::CalHeader | Hot::CalCell(_) => {
                if let Kind::Calendar { month, view, day, day_scroll, .. } = &mut self.kind {
                    match h {
                        Hot::CalPrev => *month = cal_step(*view, *month, -1),
                        Hot::CalNext => *month = cal_step(*view, *month, 1),
                        Hot::CalHeader => *view = cal_zoom_out(*view),
                        Hot::CalCell(v) => (*view, *month) = cal_pick(*view, *month, v),
                        _ => {
                            let st = taskbar::local_time();
                            *month = (st.wYear as i32, st.wMonth as i32);
                            *view = CalView::Days;
                            if self.pin.as_ref().is_some_and(|p| p.kept.list) {
                                *day = Some((st.wYear as i32, st.wMonth as i32, st.wDay as i32));
                                day_scroll.pos = 0;
                            }
                        }
                    }
                }
                // The grid under the cursor changed: re-hit-test after the repaint.
                self.hot = Hot::None;
            }
            Hot::CalDay(cell) => {
                let pin = self.pin.as_ref().map(|p| p.kept.list);
                if let Kind::Calendar { month, day, day_scroll, .. } = &mut self.kind {
                    let (cy, cm, d, _) = day_cell(month.0, month.1, first_weekday(), cell);
                    if pin == Some(false) {
                        // no place here for its events
                        crate::calwin::open_at(cy, cm, d);
                        return;
                    }
                    *day = if pin.is_none() && *day == Some((cy, cm, d)) { None } else { Some((cy, cm, d)) };
                    day_scroll.pos = 0;
                }
                self.fit(hwnd);
                self.hot = Hot::None;
            }
            Hot::DayClose => {
                if let Kind::Calendar { day, .. } = &mut self.kind {
                    *day = None;
                }
                self.fit(hwnd);
            }
            Hot::DayAdd => {
                let Kind::Calendar { day: Some((y, m, d)), .. } = self.kind else { return };
                // the form takes activation, which closes the flyout: close it first
                self.done();
                crate::calendar::edit_dialog(0, crate::calendar::blank(y as i64, m as i64, d as i64), crate::calendar::Which::One);
                return;
            }
            Hot::DayEvent(i) => {
                let Kind::Calendar { day: Some((y, m, d)), .. } = self.kind else { return };
                let Some(e) = crate::calendar::events_on(y as i64, m as i64, d as i64).into_iter().nth(i) else { return };
                let readonly = crate::calendar::calendars().iter().any(|c| c.key == e.cal && c.readonly);
                let menu = Menu::new();
                crate::calendar::link_menu(&menu, &e);
                crate::calendar::menu(&menu, &e, readonly);
                menu.sep();
                menu.item(3, &tf!("Hide the calendar “{0}”", crate::calendar::calendar_name(&e.cal).replace('&', "&&")));
                menu.item(4, tr!("Calendar settings..."));
                let p = cursor_pos();
                let n = menu.show(hwnd, p.x, p.y);
                if crate::calendar::follow(0, &e, n) {
                    self.done();
                    return;
                }
                match crate::calendar::chosen(n) {
                    Some((true, which)) => {
                        self.done();
                        crate::calendar::edit_dialog(0, e, which);
                        return;
                    }
                    Some((false, which)) => crate::calendar::delete(&e, which),
                    None => {}
                }
                match n {
                    3 => crate::calendar::show(&e.cal, false),
                    4 => {
                        self.done();
                        crate::cpanel::open_uri("ms-settings:dateandtime");
                        return;
                    }
                    _ => {}
                }
            }
            Hot::Tray(i) => {
                close_flyout();
                let p = cursor_pos();
                taskbar::with(|s| {
                    if let Some(it) = s.tray.icons.get(i) {
                        tray::send_mouse(it, WM_LBUTTONDOWN, p.x, p.y);
                        tray::send_mouse(it, WM_LBUTTONUP, p.x, p.y);
                    }
                });
                return;
            }
            Hot::None => {}
        }
        invalidate(hwnd);
        repaint_lists();
        taskbar::repaint_all();
    }
}

/// Wake up right after the next second starts.
fn next_second(hwnd: HWND) {
    let ms = taskbar::local_time().wMilliseconds as u32;
    unsafe { SetTimer(hwnd, T_SECOND, 1010 - ms.min(999), std::ptr::null()) };
}

impl Wnd for Flyout {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    self.draw(dc, &r);
                    self.bb.present(wdc, &ps.rcPaint);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_ACTIVATE => {
                if loword(wp) == 0 && self.pin.is_none() && !crate::traydrag::is_active() {
                    // Lost activation: close (deferred, we're inside activation processing).
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
                None
            }
            WM_MOUSEACTIVATE if self.pin.is_some() => Some(MA_NOACTIVATE),
            floating::WM_FRAME => {
                if let Some(p) = self.pin.as_mut().filter(|p| p.float.moving()) {
                    if p.float.frame() {
                        p.kept.spot = Spot::of(&window_rect(hwnd));
                        self.save_pin();
                        self.moved(hwnd);
                        floating::show(hwnd, true);
                    }
                }
                Some(0)
            }
            WM_DISPLAYCHANGE => {
                self.moved(hwnd);
                None
            }
            WM_SETCURSOR if self.pin.as_ref().is_some_and(|p| p.sizing.is_none()) => {
                let mut p = cursor_pos();
                unsafe { ScreenToClient(hwnd, &mut p) };
                self.corner(p.x, p.y).map(|c| {
                    c.show_cursor();
                    1
                })
            }
            WM_MOUSEMOVE => {
                if crate::traydrag::on_move(cursor_pos()) {
                    return Some(0);
                }
                if self.pin.as_ref().is_some_and(|p| p.sizing.is_some()) {
                    self.resize(hwnd);
                    return Some(0);
                }
                if self.pin.as_mut().is_some_and(|p| p.float.mouse(|| {})) {
                    self.hot = Hot::None;
                    return Some(0);
                }
                track_leave(hwnd);
                let (x, y) = (x_of(lp), y_of(lp));
                let moved = self.mouse != Some(POINT { x, y });
                self.mouse = Some(POINT { x, y });
                if moved {
                    self.keys = Hot::None;
                }
                let h = self.hit(x, y);
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                if let Hot::Tray(i) = h {
                    let p = cursor_pos();
                    taskbar::with(|s| {
                        if let Some(it) = s.tray.icons.get(i) {
                            tray::send_mouse(it, WM_MOUSEMOVE, p.x, p.y);
                        }
                    });
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = Hot::None;
                invalidate(hwnd);
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd {
                    if let Some(p) = &mut self.pin {
                        p.float.release();
                    }
                    self.resized(hwnd);
                }
                if lp as HWND != hwnd && crate::traydrag::is_active() {
                    crate::traydrag::cancel();
                }
                None
            }
            crate::slide::WM_PICTURE => {
                self.draw(wp as HDC, &client_rect(hwnd));
                Some(0)
            }
            crate::slide::WM_ARRIVED => {
                crate::slide::arrived(hwnd);
                Some(0)
            }
            WM_INPUT_CYCLE => {
                if let Kind::Inputs { list, sel } = &mut self.kind {
                    if lp == 1 {
                        crate::inputlang::choose(*sel);
                        taskbar::repaint_all();
                        // long enough to see which one it is
                        unsafe { SetTimer(hwnd, T_INPUT_CLOSE, 600, std::ptr::null()) };
                    } else {
                        *sel = (*sel as i32 + wp as i32).rem_euclid(list.len().max(1) as i32) as usize;
                        unsafe { KillTimer(hwnd, T_INPUT_CLOSE) };
                        invalidate(hwnd);
                    }
                }
                Some(0)
            }
            WM_TIMER if wp == T_SECOND => {
                if let Some(p) = &mut self.pin {
                    let (was, now) = (p.today, today());
                    p.today = now;
                    if let Kind::Calendar { month, day, .. } = &mut self.kind {
                        // a new day: go on with it, unless the user is somewhere else
                        if was != now && *month == (was.0, was.1) {
                            *month = (now.0, now.1);
                        }
                        if *day == Some(was) {
                            *day = Some(now);
                        }
                    }
                } else {
                    next_second(hwnd);
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_NEW_CARD => {
                self.new_card(hwnd, wp, (lp as usize).checked_sub(1));
                Some(0)
            }
            WM_TIMER if wp == T_GLOW => {
                self.fading(hwnd);
                Some(0)
            }
            WM_TIMER if wp == T_INPUT_CLOSE => {
                unsafe { KillTimer(hwnd, T_INPUT_CLOSE) };
                close_flyout();
                Some(0)
            }
            m if m == WM_APP + 80 => {
                overflow_refresh();
                Some(0)
            }
            WM_LBUTTONDOWN => {
                self.keys = Hot::None;
                let h = self.hit(x_of(lp), y_of(lp));
                let corner = self.corner(x_of(lp), y_of(lp));
                if let Some(p) = &mut self.pin {
                    if let Some(c) = corner {
                        p.sizing = Some((Sizing::new(hwnd, c), p.kept.clone()));
                        self.hot = Hot::None;
                        unsafe { SetCapture(hwnd) };
                        return Some(0);
                    }
                    // from anywhere: it is a click only if the hand doesn't move
                    p.float.press();
                    unsafe { SetCapture(hwnd) };
                    return Some(0);
                }
                if let Hot::Tray(i) = h {
                    if let Some((key, icon)) = taskbar::with(|s| s.tray.icons.get(i).map(|t| (t.key.clone(), t.icon))).flatten() {
                        crate::traydrag::press(hwnd, &key, icon, cursor_pos());
                    }
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                self.keys = Hot::None;
                if crate::traydrag::on_up(cursor_pos()) {
                    self.hot = Hot::None;
                    invalidate(hwnd);
                    return Some(0);
                }
                let dragged = self.resized(hwnd) || self.pin.as_mut().is_some_and(|p| p.float.release());
                if self.pin.is_some() {
                    unsafe { ReleaseCapture() };
                }
                if dragged {
                    return Some(0);
                }
                let h = self.hit(x_of(lp), y_of(lp));
                self.click(hwnd, h);
                Some(0)
            }
            WM_RBUTTONUP if self.pin.is_some() => {
                self.keys = Hot::None;
                match self.hit(x_of(lp), y_of(lp)) {
                    h @ Hot::DayEvent(_) => self.click(hwnd, h),
                    _ => self.pin_menu(hwnd),
                }
                Some(0)
            }
            WM_RBUTTONUP => {
                self.keys = Hot::None;
                if let Hot::Tray(i) = self.hit(x_of(lp), y_of(lp)) {
                    close_flyout();
                    let p = cursor_pos();
                    taskbar::with(|s| {
                        if let Some(it) = s.tray.icons.get(i) {
                            tray::send_mouse(it, WM_RBUTTONDOWN, p.x, p.y);
                            tray::send_mouse(it, WM_RBUTTONUP, p.x, p.y);
                        }
                    });
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                match &mut self.kind {
                    Kind::Center { scroll } => {
                        scroll.by(-d * sc(80, self.dpi) / 120);
                    }
                    Kind::Calendar { month, view, day_scroll, .. } => {
                        let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                        unsafe { ScreenToClient(hwnd, &mut p) };
                        if gfx::hit(&self.list_rect, p.x, p.y) {
                            day_scroll.by(-d * sc(60, self.dpi) / 120);
                        } else if gfx::hit(&self.cal_rect, p.x, p.y) && d != 0 {
                            // Wheel up = earlier, like the up arrow.
                            *month = cal_step(*view, *month, if d > 0 { -1 } else { 1 });
                            self.hot = Hot::None;
                        }
                    }
                    _ => {}
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_KEYDOWN if self.key(hwnd, wp as u32) => Some(0),
            WM_KEYDOWN if wp as u32 == VK_ESCAPE && self.pin.is_none() => {
                close_flyout();
                Some(0)
            }
            WM_CLOSE => {
                if FLYOUT.with(|f| f.get()) == hwnd {
                    close_flyout();
                } else {
                    unsafe { DestroyWindow(hwnd) };
                }
                Some(0)
            }
            crate::app::WM_APP_CONFIG => {
                if let Kind::Calendar { face, .. } = &mut self.kind {
                    *face = config::get().clock_face;
                }
                self.fit(hwnd);
                invalidate(hwnd);
                Some(0)
            }
            // calendar events changed (sync, another window)
            m if m == crate::plugins::WM_APP_PLUGINS => {
                invalidate(hwnd);
                Some(0)
            }
            WM_CREATE => {
                crate::app::register(hwnd);
                if let Some(p) = &mut self.pin {
                    p.float.bind(hwnd);
                    unsafe { SetTimer(hwnd, T_SECOND, 30_000, std::ptr::null()) };
                } else if matches!(self.kind, Kind::Calendar { .. }) {
                    next_second(hwnd);
                }
                None
            }
            WM_DESTROY => {
                if let Some(p) = &mut self.pin {
                    p.float.finish();
                    floating::forget(hwnd);
                    if pinned(p.kept.what) == hwnd {
                        set_pinned(p.kept.what, 0);
                    }
                }
                // nobody sees the new ones any more
                if matches!(self.kind, Kind::Center { .. }) && lists_seen().is_empty() {
                    fade(true);
                    repaint_lists();
                }
                crate::app::unregister(hwnd);
                None
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The real panels, on a desktop of their own that nobody sees.
    #[test]
    fn clock_and_bell_have_a_panel_each() {
        #[link(name = "user32", kind = "raw-dylib")]
        extern "system" {
            fn CreateDesktopW(name: *const u16, dev: *const u16, mode: *const std::ffi::c_void, flags: u32, access: u32, sa: *const std::ffi::c_void) -> isize;
            fn SetThreadDesktop(d: isize) -> BOOL;
        }
        fn pump(ms: u128) {
            let t0 = Instant::now();
            while t0.elapsed().as_millis() < ms {
                unsafe {
                    let mut m: MSG = zeroed();
                    while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                        DispatchMessageW(&m);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        std::thread::spawn(|| unsafe {
            let d = CreateDesktopW(wz("RustyClockTest").as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null());
            assert!(d != 0 && SetThreadDesktop(d) != 0);
            let open = || FLYOUT.with(|f| f.get());
            let wa = monitor_info_at(POINT { x: 0, y: 0 }).rcMonitor;
            let anchor = gfx::rc(wa.right - 100, wa.bottom - 40, wa.right - 50, wa.bottom);
            show_calendar(anchor);
            let clock = open();
            assert!(clock != 0);
            // through a few seconds of the watch
            pump(1300);
            assert_eq!(open(), clock);
            let before = window_rect(clock);
            // a day in the middle of the month: the last rows of the panel
            let dpi = GetDpiForWindow(clock).max(96);
            let r = client_rect(clock);
            let at = (r.right / 2) as isize | ((r.bottom - sc(110, dpi)) as isize) << 16;
            SendMessageW(clock, WM_LBUTTONUP, 0, at);
            let day = window_rect(clock);
            assert!(gfx::height(&day) > gfx::height(&before), "{before:?} {day:?}");
            if config::get().tb_edge == config::EDGE_BOTTOM {
                assert_eq!(day.bottom, before.bottom);
            }
            // the other button replaces it, the same one closes it
            show_notifications(anchor);
            let bell = open();
            assert!(bell != 0 && IsWindow(clock) == 0);
            show_notifications(anchor);
            assert_eq!(open(), 0);
            pump(250);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn an_open_day_fits_on_small_screens() {
        let z = cal_sizes(crate::watch::BOTH, 2, true, 1000, 96);
        assert!(z.watch > 0 && z.day == 230 && z.total() <= 1000);
        // 1920 x 1080 at 150 %
        let z = cal_sizes(crate::watch::BOTH, 0, false, 996, 144);
        assert!(z.watch > 0 && z.day == 0 && z.total() <= 996);
        let z = cal_sizes(crate::watch::BOTH, 2, true, 996, 144);
        assert!(z.watch == 0 && z.day >= 150 && z.total() <= 996, "{z:?}");
    }

    #[test]
    fn month_grid_respects_first_weekday() {
        // 1 December 2026 is a Tuesday.
        assert_eq!(weekday(2026, 12, 1), 2);
        // Week starting Sunday: two cells of November (29, 30) come first.
        assert_eq!(lead_days(2026, 12, 0), 2);
        assert_eq!(day_cell(2026, 12, 0, 0), (2026, 11, 29, false));
        assert_eq!(day_cell(2026, 12, 0, 2), (2026, 12, 1, true));
        // Week starting Monday: one leading cell.
        assert_eq!(lead_days(2026, 12, 1), 1);
        assert_eq!(day_cell(2026, 12, 1, 0), (2026, 11, 30, false));
        // Trailing cells roll into the next year.
        assert_eq!(day_cell(2026, 12, 1, 41), (2027, 1, 10, false));
        // A month starting on the first weekday has no leading cells.
        assert_eq!(lead_days(2026, 6, 1), 0); // 1 June 2026 is a Monday
        assert_eq!(day_cell(2026, 6, 1, 0), (2026, 6, 1, true));
        // Leap years.
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2000, 2), 29);
    }

    #[test]
    fn decade_ranges() {
        assert_eq!(decade_start(2026), 2020);
        assert_eq!(decade_start(2020), 2020);
        assert_eq!(decade_start(2029), 2020);
        assert_eq!(decade_start(2030), 2030);
        let c = decade_cells(2026);
        assert_eq!(c[0], (2019, false));
        assert_eq!(c[1], (2020, true));
        assert_eq!(c[10], (2029, true));
        assert_eq!(c[11], (2030, false));
        assert_eq!(c.iter().filter(|x| x.1).count(), 10);
        assert_eq!(cal_header(CalView::Years, (2026, 12)), "2020 \u{2013} 2029");
        assert_eq!(cal_header(CalView::Months, (2026, 12)), "2026");
    }

    #[test]
    fn navigation() {
        assert_eq!(cal_step(CalView::Days, (2026, 12), 1), (2027, 1));
        assert_eq!(cal_step(CalView::Days, (2026, 1), -1), (2025, 12));
        assert_eq!(cal_step(CalView::Days, (2026, 5), 1), (2026, 6));
        assert_eq!(cal_step(CalView::Months, (2026, 5), -1), (2025, 5));
        assert_eq!(cal_step(CalView::Years, (2026, 5), 1), (2036, 5));
        assert_eq!(decade_start(cal_step(CalView::Years, (2026, 5), -1).0), 2010);
        assert_eq!(cal_zoom_out(CalView::Days), CalView::Months);
        assert_eq!(cal_zoom_out(CalView::Months), CalView::Years);
        assert_eq!(cal_zoom_out(CalView::Years), CalView::Years);
        assert_eq!(cal_pick(CalView::Years, (2026, 12), 2031), (CalView::Months, (2031, 12)));
        assert_eq!(cal_pick(CalView::Months, (2031, 12), 3), (CalView::Days, (2031, 3)));
    }
}
