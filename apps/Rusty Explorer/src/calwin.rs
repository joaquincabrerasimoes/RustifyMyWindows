//! The Calendar window: a month with its events written in the days (calendar.rs has the events),
//! a small month to move around and the calendars to show. Opened from the clock's panel or with
//! `--calendar`. One window, with a thread of its own.
use crate::calendar::{self, civil_from_days, days_from_civil, Calendar, Event, Which};
use crate::dialogs::{self, Field};
use crate::flyouts::{day_abbrev, day_cell, first_weekday, lead_days, month_abbrev, month_name};
use crate::gfx::{self, g, sc, Fonts};
use crate::plugins::{self as engine, accounts, manifest::SettingType, store, Plugin};
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicI64, AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;

pub const CLASS: &str = "BS_Calendar";
const T_DAY: usize = 1;
/// A calendar was made in an account, or why not.
const WM_CREATED: u32 = WM_APP + 945;
/// The colors to choose for a new calendar.
const COLORS: [(&str, &str); 9] = [("Blue", "#3B78FF"), ("Green", "#13A10E"), ("Orange", "#F7630C"), ("Yellow", "#EAA300"), ("Teal", "#00B7C3"), ("Pink", "#E3008C"), ("Brown", "#8E562E"), ("Red", "#D13438"), ("Gray", "#7A7574")];
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// The day to show in the window, from another thread (`NO_DAY`: none).
static GO_TO: AtomicI64 = AtomicI64::new(NO_DAY);
const NO_DAY: i64 = i64::MIN;
const WM_GO_TO: u32 = WM_APP + 946;
/// An account was signed in, or why not.
const WM_SIGNED_IN: u32 = WM_APP + 947;
/// In the menu of the button "Add a calendar or account", after the accounts.
const ADD_TO: usize = 1000;
const AGAIN: usize = 2000;

/// The accounts that are being signed in: the browser is open.
static SIGNING_IN: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The number of the last sign-in that was started.
static LAST_SIGN_IN: AtomicU32 = AtomicU32::new(0);

/// The plugins that bring calendars of an account and are on: also each account of them.
fn calendar_plugins() -> Vec<Plugin> {
    let signs_in = |p: &Plugin| p.m.settings.iter().any(|s| s.key == "sign_in" && s.ty == SettingType::Button);
    engine::plugins().into_iter().filter(|p| p.m.may_provide("calendar") && signs_in(p) && engine::will_run(p)).collect()
}
/// Open the browser to sign in. `added`: the account is new, and goes again if nobody signs in.
fn sign_in(hwnd: HWND, id: String, added: bool) {
    SIGNING_IN.lock().unwrap().push(id.clone());
    let n = LAST_SIGN_IN.fetch_add(1, Ordering::SeqCst) + 1;
    // keeps the process until it is done
    crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    std::thread::spawn(move || {
        com_init();
        let r = engine::action(&id, "sign_in").map(|_| ());
        engine::rescan();
        if r.is_ok() {
            calendar::sync_soon();
        } else if added && store::value(&id, "account").is_empty() {
            accounts::remove(&id);
        }
        let mut all = SIGNING_IN.lock().unwrap();
        if let Some(i) = all.iter().position(|x| *x == id) {
            all.remove(i);
        }
        drop(all);
        // (one that was left in the browser ends minutes later: nothing to say if there was another since)
        if r.is_ok() || LAST_SIGN_IN.load(Ordering::SeqCst) == n {
            post_box(hwnd, WM_SIGNED_IN, 0, r);
        }
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    });
}

/// The window at a day.
pub fn open_at(y: i32, m: i32, d: i32) {
    GO_TO.store(days_from_civil(y as i64, m as i64, d as i64), Ordering::SeqCst);
    open();
}
pub fn open() {
    let h = WINDOW.load(Ordering::SeqCst) as HWND;
    if h != 0 && unsafe { IsWindow(h) } != 0 {
        if unsafe { IsIconic(h) } != 0 {
            unsafe { ShowWindow(h, SW_RESTORE) };
        }
        force_foreground(h);
        unsafe { PostMessageW(h, WM_GO_TO, 0, 0) };
        return;
    }
    start(None);
}
/// Open the window again where it was when Rusty Explorer restarted (comeback.rs).
pub fn come_back(frame: crate::comeback::Frame) {
    start(Some(frame));
}
fn start(frame: Option<crate::comeback::Frame>) {
    crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    let r = std::thread::Builder::new().name("calendar".into()).spawn(move || {
        com_init();
        static REG: std::sync::Once = std::sync::Once::new();
        REG.call_once(|| register_class::<Cal>(CLASS, CS_DBLCLKS, IDC_ARROW));
        let wa = monitor_info_at(cursor_pos()).rcWork;
        let dpi = unsafe { GetDpiForSystem() };
        let w = sc(1240, dpi).min(wa.right - wa.left - 40);
        let h = sc(800, dpi).min(wa.bottom - wa.top - 40);
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2);
        let mut cal = Cal::new(dpi);
        cal.go_to();
        let hwnd = create_window(cal, CLASS, tr!("Calendar"), WS_OVERLAPPEDWINDOW, 0, x, y, w, h, 0);
        if hwnd != 0 {
            WINDOW.store(hwnd as isize, Ordering::SeqCst);
            match &frame {
                Some(f) => f.show(hwnd),
                None => unsafe {
                    ShowWindow(hwnd, SW_SHOWNORMAL);
                    SetForegroundWindow(hwnd);
                },
            }
            calendar::sync_soon();
            message_loop();
            WINDOW.store(0, Ordering::SeqCst);
        }
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    });
    if r.is_err() {
        crate::app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Development: the window as a picture.
pub fn screenshot(dir: &str) {
    let dpi = unsafe { GetDpiForSystem() };
    let mut c = Cal::new(dpi);
    gfx::draw_to_png(&format!("{dir}\\calendar.png"), sc(1240, dpi), sc(780, dpi), |dc, rc| c.draw(dc, &rc));
    if let Some(i) = c.items.iter().find(|i| !i.e.html.is_empty()) {
        crate::evwin::screenshot(&format!("{dir}\\event.png"), i.e.clone());
    }
    for (n, i) in c.items.iter().filter(|i| i.e.repeats()).take(3).enumerate() {
        crate::evwin::screenshot(&format!("{dir}\\event-repeats-{n}.png"), i.e.clone());
    }
    if let Some((b, ..)) = c.cals.iter().find(|c| c.0.birthdays) {
        let (y, m, d) = civil_from_days(c.today);
        crate::evwin::screenshot(&format!("{dir}\\birthday.png"), Event { cal: b.key.clone(), ..calendar::blank(y, m, d) });
    }
}

/// Days since 1970-01-01.
type Day = i64;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hot {
    None,
    Today,
    Prev,
    Next,
    New,
    Settings,
    Add,
    SidePrev,
    SideNext,
    SideDay(Day),
    /// A calendar of the list: show or hide it.
    Show(usize),
    /// Make a calendar in the account that starts at this calendar of the list.
    NewCalendar(usize),
    Cell(Day),
    Event(usize),
    More(Day),
}

/// An event and the days it's drawn on.
struct Item {
    e: Event,
    from: Day,
    to: Day,
    /// Drawn as a bar over its days, not in one day with its time.
    bar: bool,
}

struct Cal {
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    /// The month shown, and the one of the small calendar.
    month: (i32, i32),
    side_month: (i32, i32),
    sel: Day,
    today: Day,
    items: Vec<Item>,
    /// Calendars, the account each is of, and if it's shown.
    cals: Vec<(Calendar, calendar::Owner, bool)>,
    side: gfx::VScroll,
    r_side: RECT,
    hot: Hot,
    rects: Vec<(RECT, Hot)>,
    wheel: i32,
}

fn today() -> Day {
    let n = crate::taskbar::local_time();
    days_from_civil(n.wYear as i64, n.wMonth as i64, n.wDay as i64)
}
fn date(d: Day) -> (i32, i32, i32) {
    let (y, m, d) = civil_from_days(d);
    (y as i32, m as i32, d as i32)
}
fn day_of((y, m, d): (i32, i32, i32)) -> Day {
    days_from_civil(y as i64, m as i64, d as i64)
}
fn add_months((y, m): (i32, i32), n: i32) -> (i32, i32) {
    let k = (y * 12 + m - 1 + n).clamp(1601 * 12, 9999 * 12);
    (k.div_euclid(12), k.rem_euclid(12) + 1)
}
/// "Monday" in the user's language, 0 = Sunday.
fn day_name(dow: i32) -> String {
    let mut buf = [0u16; 80];
    // LOCALE_SDAYNAME1 (Monday) = 0x2A ... 7 (Sunday) = 0x30
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), 0x2A + ((dow + 6) % 7) as u32, buf.as_mut_ptr(), 80) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        day_abbrev(dow)
    }
}
fn title_of(e: &Event) -> &str {
    if e.title.is_empty() {
        tr!("(No title)")
    } else {
        &e.title
    }
}

impl Cal {
    fn new(dpi: u32) -> Cal {
        let t = today();
        let (y, m, _) = date(t);
        let mut c = Cal { dpi, fonts: Fonts::new(dpi), bb: Default::default(), month: (y, m), side_month: (y, m), sel: t, today: t, items: vec![], cals: vec![], side: Default::default(), r_side: RECT::default(), hot: Hot::None, rects: vec![], wheel: 0 };
        c.load();
        c
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    /// The first day of the grid and its weeks (4 to 6).
    fn grid(&self) -> (Day, i32) {
        let (y, m) = self.month;
        let lead = lead_days(y, m, first_weekday());
        let first = day_of((y, m, 1));
        let next = add_months((y, m), 1);
        let days = (day_of((next.0, next.1, 1)) - first) as i32;
        (first - lead as i64, (lead + days + 6) / 7)
    }
    /// Read the events of the days on screen, and the calendars.
    fn load(&mut self) {
        let (first, weeks) = self.grid();
        let last = first + weeks as i64 * 7 - 1;
        self.items = calendar::events_between(first, last)
            .into_iter()
            .map(|e| {
                let (from, to) = e.days();
                let bar = e.all_day || e.end - e.start >= 86400;
                Item { from, to: if bar { to } else { from }, bar, e }
            })
            .collect();
        // bars first, the longest on top; then by time
        self.items.sort_by(|a, b| (!a.bar, a.from, a.from - a.to, a.e.start).cmp(&(!b.bar, b.from, b.from - b.to, b.e.start)).then_with(|| a.e.title.cmp(&b.e.title)));
        let hide = crate::config::get().cal_hidden.clone();
        self.cals = calendar::calendars()
            .into_iter()
            .map(|c| {
                let from = calendar::owner(&c.key);
                let shown = !hide.contains(&c.key);
                (c, from, shown)
            })
            .collect();
    }
    fn go(&mut self, month: (i32, i32)) {
        self.month = month;
        self.side_month = month;
        self.load();
    }
    /// The day another window asked for.
    fn go_to(&mut self) {
        let d = GO_TO.swap(NO_DAY, Ordering::SeqCst);
        if d != NO_DAY {
            self.select(d);
        }
    }
    /// Select a day and show it.
    fn select(&mut self, d: Day) {
        self.sel = d;
        let (y, m, _) = date(d);
        if (y, m) != self.month {
            self.go((y, m));
        }
    }
    fn color(&self, e: &Event, t: &gfx::Theme) -> COLORREF {
        calendar::event_color(e).unwrap_or(t.accent)
    }

    // ------------------------------------------------------------------ drawing
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        self.rects.clear();
        gfx::fill(dc, r, t.bg);
        let side = self.s(236);
        self.draw_side(dc, &gfx::rc(0, 0, side, r.bottom), &t);
        self.draw_month(dc, &gfx::rc(side, 0, r.right, r.bottom), &t);
    }
    fn button(&mut self, dc: HDC, r: RECT, hot: Hot, t: &gfx::Theme) {
        if self.hot == hot {
            gfx::round_fill(dc, &r, self.s(4), t.hover);
        }
        self.rects.push((r, hot));
    }
    fn draw_side(&mut self, dc: HDC, r: &RECT, t: &gfx::Theme) {
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        gfx::fill(dc, r, t.sidebar);
        gfx::vline(dc, r.right - 1, r.top, r.bottom, t.border);
        // the small month
        let (y, m) = self.side_month;
        gfx::label(dc, &month_name(y, m), &gfx::rc(s(18), s(12), r.right - s(80), s(42)), t.text, self.fonts.bold);
        for (i, (hot, ch)) in [(Hot::SidePrev, g::CHEVRON_UP), (Hot::SideNext, g::CHEVRON_DOWN)].into_iter().enumerate() {
            let b = gfx::rcw(r.right - s(74) + i as i32 * s(32), s(13), s(28), s(28));
            self.button(dc, b, hot, t);
            gfx::glyph(dc, self.fonts.icon_sm, ch, &b, t.text);
        }
        let (fw, cw, ch) = (first_weekday(), (r.right - s(24)) / 7, s(28));
        for c in 0..7 {
            gfx::text(dc, &day_abbrev((fw + c) % 7), &gfx::rcw(s(12) + c * cw, s(46), cw, s(22)), t.dim, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        }
        for cell in 0..42 {
            let (cy, cm, d, inside) = day_cell(y, m, fw, cell);
            let day = day_of((cy, cm, d));
            let cr = gfx::rcw(s(12) + cell % 7 * cw, s(70) + cell / 7 * ch, cw, ch);
            let b = gfx::rcw((cr.left + cr.right) / 2 - s(13), (cr.top + cr.bottom) / 2 - s(13), s(26), s(26));
            if day == self.today {
                gfx::round_fill(dc, &b, s(13), t.accent);
            } else if self.hot == Hot::SideDay(day) {
                gfx::round_fill(dc, &b, s(13), t.hover);
            }
            if day == self.sel && day != self.today {
                gfx::round_frame(dc, &b, s(13), t.accent);
            }
            let col = if day == self.today { t.accent_text } else if inside { t.text } else { t.dim };
            gfx::text(dc, &d.to_string(), &cr, col, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            self.rects.push((cr, Hot::SideDay(day)));
        }
        let top = s(70) + 6 * ch + s(10);
        gfx::hline(dc, s(14), r.right - s(14), top, t.border);
        // the calendars
        let foot = r.bottom - s(84);
        let area = gfx::rc(0, top + s(6), r.right - 1, foot.max(top + s(6)));
        self.r_side = area;
        let row = s(32);
        // an account: who it is, and the service under it
        let head = |o: &calendar::Owner| if o.account.is_empty() { s(34) } else { s(50) };
        let heads: i32 = self.cals.iter().enumerate().filter(|(i, c)| *i == 0 || self.cals[i - 1].1 != c.1).map(|(_, c)| head(&c.1)).sum();
        self.side.set(self.cals.len() as i32 * row + heads, gfx::height(&area));
        let saved = unsafe { SaveDC(dc) };
        unsafe { IntersectClipRect(dc, area.left, area.top, area.right, area.bottom) };
        let mut y = area.top - self.side.pos;
        for i in 0..self.cals.len() {
            let (c, from, shown) = self.cals[i].clone();
            if i == 0 || self.cals[i - 1].1 != from {
                let first = if from.account.is_empty() { &from.service } else { &from.account };
                gfx::label(dc, first, &gfx::rc(s(18), y + s(8), r.right - s(if c.more { 44 } else { 16 }), y + s(32)), t.dim, self.fonts.bold);
                if !from.account.is_empty() {
                    gfx::label(dc, &from.service, &gfx::rc(s(18), y + s(28), r.right - s(16), y + s(46)), t.dim, self.fonts.small);
                }
                if c.more {
                    let b = gfx::rcw(r.right - s(42), y + s(8), s(28), s(26));
                    if b.top >= area.top && b.bottom <= area.bottom {
                        self.button(dc, b, Hot::NewCalendar(i), t);
                    }
                    gfx::glyph(dc, self.fonts.icon_sm, g::ADD, &b, t.accent);
                }
                y += head(&from);
            }
            let b = gfx::rc(s(10), y, r.right - s(10), y + row);
            if self.hot == Hot::Show(i) {
                gfx::round_fill(dc, &b, s(4), t.hover);
            }
            let col = calendar_color(&c, t);
            let k = gfx::rcw(b.left + s(10), y + s(8), s(16), s(16));
            if shown {
                gfx::round_fill(dc, &k, s(3), col);
                gfx::glyph(dc, self.fonts.icon_sm, g::CHECK, &k, on(col));
            } else {
                gfx::round_frame(dc, &k, s(3), col);
            }
            gfx::label(dc, &c.name, &gfx::rc(k.right + s(10), y, b.right - s(6), y + row), if shown { t.text } else { t.dim }, self.fonts.ui);
            // what is scrolled away can't be clicked
            let seen = gfx::rc(b.left, b.top.max(area.top), b.right, b.bottom.min(area.bottom));
            if seen.bottom > seen.top {
                self.rects.push((seen, Hot::Show(i)));
            }
            y += row;
        }
        self.side.draw(dc, &gfx::rc(r.right - s(8), area.top, r.right - s(2), area.bottom), t, dpi);
        unsafe { RestoreDC(dc, saved) };
        gfx::hline(dc, s(14), r.right - s(14), foot, t.border);
        for (i, (hot, ch, name)) in [(Hot::Add, g::ADD, tr!("Add a calendar or account")), (Hot::Settings, g::SETTINGS, tr!("Calendar settings"))].into_iter().enumerate() {
            let b = gfx::rcw(s(10), foot + s(8) + i as i32 * s(35), r.right - s(20), s(33));
            self.button(dc, b, hot, t);
            gfx::glyph(dc, self.fonts.icon_sm, ch, &gfx::rcw(b.left + s(8), b.top, s(20), s(33)), t.accent);
            gfx::label(dc, name, &gfx::rc(b.left + s(36), b.top, b.right, b.bottom), t.text, self.fonts.ui);
        }
    }
    fn draw_month(&mut self, dc: HDC, r: &RECT, t: &gfx::Theme) {
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        // Today, the arrows, the month, New event
        let mut x = r.left + s(14);
        let w = gfx::measure(dc, self.fonts.ui, tr!("Today")) + s(28);
        let b = gfx::rcw(x, s(11), w, s(32));
        self.button(dc, b, Hot::Today, t);
        gfx::round_frame(dc, &b, s(4), t.border);
        gfx::text(dc, tr!("Today"), &b, t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        x += w + s(8);
        for (hot, ch) in [(Hot::Prev, g::CHEVRON_UP), (Hot::Next, g::CHEVRON_DOWN)] {
            let b = gfx::rcw(x, s(11), s(32), s(32));
            self.button(dc, b, hot, t);
            gfx::glyph(dc, self.fonts.icon_sm, ch, &b, t.text);
            x += s(34);
        }
        let w = gfx::measure(dc, self.fonts.bold, tr!("New event")) + s(50);
        let b = gfx::rcw(r.right - s(16) - w, s(11), w, s(32));
        gfx::round_fill(dc, &b, s(4), if self.hot == Hot::New { gfx::blend(t.accent, t.text, 0.88) } else { t.accent });
        gfx::glyph(dc, self.fonts.icon_sm, g::ADD, &gfx::rcw(b.left + s(10), b.top, s(20), s(32)), t.accent_text);
        gfx::label(dc, tr!("New event"), &gfx::rc(b.left + s(36), b.top, b.right, b.bottom), t.accent_text, self.fonts.bold);
        self.rects.push((b, Hot::New));
        let (y, m) = self.month;
        gfx::label(dc, &month_name(y, m), &gfx::rc(x + s(10), s(8), b.left - s(10), s(46)), t.text, self.fonts.title);

        // the names of the days
        let (first, weeks) = self.grid();
        let (gx, gy) = (r.left, s(54));
        let gw = r.right - gx;
        let col = |c: i32| gx + gw * c / 7;
        let head = s(28);
        gfx::hline(dc, gx, r.right, gy, t.border);
        let fw = first_weekday();
        for c in 0..7 {
            gfx::label(dc, &day_name((fw + c) % 7), &gfx::rc(col(c) + s(8), gy, col(c + 1) - s(4), gy + head), t.dim, self.fonts.small);
        }
        // the days
        let top = gy + head;
        let gh = (r.bottom - top).max(0);
        let line = |w: i32| top + gh * w / weeks;
        let (num_h, ev_h) = (s(30), s(22));
        for w in 0..weeks {
            let monday = first + w as i64 * 7;
            let (wt, wb) = (line(w), line(w + 1));
            for c in 0..7 {
                let day = monday + c as i64;
                let (dy, dm, dd) = date(day);
                let inside = (dy, dm) == self.month;
                let cr = gfx::rc(col(c), wt, col(c + 1), wb);
                let bg = if inside { t.surface } else { t.bg };
                gfx::fill(dc, &cr, if self.hot == Hot::Cell(day) { gfx::blend(t.text, bg, 0.04) } else { bg });
                gfx::hline(dc, cr.left, cr.right, cr.top, t.border);
                if c > 0 {
                    gfx::vline(dc, cr.left, cr.top, cr.bottom, t.border);
                }
                self.rects.push((cr, Hot::Cell(day)));
                let name = if dd == 1 || (w == 0 && c == 0) { format!("{} {dd}", month_abbrev(dm)) } else { dd.to_string() };
                if day == self.today {
                    let nw = (gfx::measure(dc, self.fonts.bold, &name) + s(12)).max(s(24));
                    let b = gfx::rcw(cr.left + s(4), cr.top + s(4), nw, s(24));
                    gfx::round_fill(dc, &b, s(12), t.accent);
                    gfx::text(dc, &name, &b, t.accent_text, self.fonts.bold, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                } else {
                    gfx::label(dc, &name, &gfx::rc(cr.left + s(8), cr.top + s(4), cr.right - s(4), cr.top + s(28)), if inside { t.text } else { t.dim }, self.fonts.ui);
                }
            }
            // the events: each takes the first line free on all of its days
            let mut lanes: Vec<[bool; 7]> = vec![];
            let mut placed: Vec<(usize, i32, i32, usize)> = vec![];
            for (i, it) in self.items.iter().enumerate() {
                if it.to < monday || it.from > monday + 6 {
                    continue;
                }
                let (a, b) = ((it.from - monday).max(0) as usize, (it.to - monday).min(6) as usize);
                let l = lanes.iter().position(|l| !l[a..=b].contains(&true)).unwrap_or_else(|| {
                    lanes.push([false; 7]);
                    lanes.len() - 1
                });
                lanes[l][a..=b].fill(true);
                placed.push((i, a as i32, b as i32, l));
            }
            let room = ((wb - wt - num_h) / ev_h).max(0) as usize;
            let fit = if lanes.len() > room { room.saturating_sub(1) } else { room };
            let mut hidden = [0; 7];
            for (i, a, b, l) in placed {
                if l >= fit {
                    (a..=b).for_each(|c| hidden[c as usize] += 1);
                    continue;
                }
                let it = &self.items[i];
                let y = wt + num_h + l as i32 * ev_h;
                // a bar that goes on in another week reaches the edge
                let left = if it.from < monday { col(a) + 1 } else { col(a) + s(4) };
                let right = if it.to > monday + 6 { col(b + 1) } else { col(b + 1) - s(6) };
                let er = gfx::rc(left, y, right, y + ev_h - s(2));
                let c = self.color(&it.e, t);
                let hot = self.hot == Hot::Event(i);
                gfx::round_fill(dc, &er, s(3), gfx::blend(c, t.surface, if hot { 0.55 } else if t.dark { 0.4 } else { 0.25 }));
                if it.from >= monday {
                    gfx::fill(dc, &gfx::rc(er.left, er.top + s(2), er.left + s(4), er.bottom - s(2)), c);
                }
                let mut x = er.left + s(9);
                if !it.bar {
                    let time = calendar::fmt_clock(it.e.start);
                    let w = gfx::measure(dc, self.fonts.small, &time);
                    gfx::label(dc, &time, &gfx::rc(x, er.top, er.right - s(2), er.bottom), gfx::blend(t.text, c, 0.75), self.fonts.small);
                    x += w + s(6);
                }
                if x < er.right - s(4) {
                    gfx::label(dc, title_of(&it.e), &gfx::rc(x, er.top, er.right - s(4), er.bottom), t.text, self.fonts.small);
                }
                self.rects.push((er, Hot::Event(i)));
            }
            if room > 0 {
                for (c, n) in hidden.into_iter().enumerate().filter(|x| x.1 > 0) {
                    let day = monday + c as i64;
                    let y = wt + num_h + fit as i32 * ev_h;
                    let b = gfx::rc(col(c as i32) + s(4), y, col(c as i32 + 1) - s(6), y + ev_h - s(2));
                    self.button(dc, b, Hot::More(day), t);
                    gfx::label(dc, &tf!("+{0} more", n), &gfx::rc(b.left + s(9), b.top, b.right, b.bottom), t.dim, self.fonts.small);
                }
            }
            // the frame goes over the events' bars
            if (monday..monday + 7).contains(&self.sel) {
                let c = (self.sel - monday) as i32;
                gfx::frame(dc, &gfx::rc(col(c), wt, col(c + 1) + 1, wb), t.accent);
            }
        }
    }

    // ------------------------------------------------------------------ input
    fn at(&self, x: i32, y: i32) -> Hot {
        self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x, y)).map_or(Hot::None, |x| x.1)
    }
    /// Has the account of this plugin given any calendar?
    fn has_calendars(&self, plugin: &str) -> bool {
        self.cals.iter().any(|c| calendar::plugin_of(&c.0.key) == plugin)
    }
    /// Sign in to another account of this service: in the plugin itself while it has none, else in a new copy.
    fn add_account(&self, hwnd: HWND, service: &Plugin) {
        let busy = SIGNING_IN.lock().unwrap().clone();
        let free = calendar_plugins().into_iter().find(|p| p.base() == service.m.id && store::value(&p.m.id, "account").is_empty() && !self.has_calendars(&p.m.id) && !busy.contains(&p.m.id));
        match free {
            Some(p) => sign_in(hwnd, p.m.id, false),
            None => match accounts::add(&service.m.id) {
                Some(id) => sign_in(hwnd, id, true),
                // a plugin that takes one account
                None => crate::cpanel::open_own("Plugins"),
            },
        }
    }
    /// Ask for a name and a color, and make the calendar in that account.
    fn new_calendar(&self, hwnd: HWND, plugin: &str, who: &calendar::Owner) {
        let (mut name, mut color) = (String::new(), 0);
        loop {
            let fields = vec![Field::text(tr!("Name"), &name), Field::choice(tr!("Color"), COLORS.iter().map(|c| c.0.to_string()).collect(), color)];
            let Some(v) = dialogs::form(hwnd, tr!("New calendar"), &format!("In {}", who.title()), fields, tr!("Create")) else { return };
            (name, color) = (v[0].text().trim().to_string(), v[1].index());
            if name.is_empty() {
                dialogs::error(hwnd, tr!("Write a name for the calendar."));
            } else if self.cals.iter().any(|c| c.1 == *who && c.0.name.eq_ignore_ascii_case(&name)) {
                dialogs::error(hwnd, tr!("This account already has a calendar with that name."));
            } else {
                break;
            }
        }
        let (plugin, color) = (plugin.to_string(), COLORS[color.min(COLORS.len() - 1)].1);
        std::thread::spawn(move || {
            com_init();
            post_box(hwnd, WM_CREATED, 0, calendar::create_calendar(&plugin, &name, color));
        });
    }
    fn new_event(&mut self, hwnd: HWND, d: Day) {
        let (y, m, d) = civil_from_days(d);
        calendar::edit_dialog(hwnd, calendar::blank(y, m, d), Which::One);
    }
    /// The event's window; of one that repeats it asks first which.
    fn open(&self, hwnd: HWND, e: Event) {
        if let Some(which) = calendar::ask_which(hwnd, &e, self.readonly(&e)) {
            calendar::edit_dialog(hwnd, e, which);
        }
    }
    fn readonly(&self, e: &Event) -> bool {
        self.cals.iter().any(|c| c.0.key == e.cal && c.0.readonly)
    }
    fn click(&mut self, hwnd: HWND, hot: Hot) {
        match hot {
            Hot::None => return,
            Hot::Today => {
                self.sel = self.today;
                let (y, m, _) = date(self.today);
                self.go((y, m));
            }
            Hot::Prev => self.go(add_months(self.month, -1)),
            Hot::Next => self.go(add_months(self.month, 1)),
            Hot::SidePrev => self.side_month = add_months(self.side_month, -1),
            Hot::SideNext => self.side_month = add_months(self.side_month, 1),
            Hot::SideDay(d) => self.select(d),
            // a day of the next month is only selected: the grid must not move under a double click
            Hot::Cell(d) => self.sel = d,
            Hot::New => self.new_event(hwnd, self.sel),
            Hot::Settings => {
                crate::cpanel::open_uri("ms-settings:dateandtime");
            }
            Hot::Add => {
                let v = calendar::accounts_to_create();
                let menu = Menu::new();
                for (i, (_, who)) in v.iter().enumerate() {
                    menu.item(i + 1, &tf!("New calendar in {0}...", who.title().replace('&', "&&")));
                }
                if !v.is_empty() {
                    menu.sep();
                }
                let plugins = calendar_plugins();
                let services: Vec<&Plugin> = plugins.iter().filter(|p| p.base() == p.m.id).collect();
                // signed in, but nothing comes from it: a permission that wasn't given, or a sign-in that expired
                let silent: Vec<&Plugin> = plugins.iter().filter(|p| !p.account.is_empty() && !self.has_calendars(&p.m.id)).collect();
                if services.is_empty() {
                    menu.item(ADD_TO, tr!("Add an account..."));
                } else {
                    let sub = Menu::new();
                    for (i, p) in services.iter().enumerate() {
                        sub.item(ADD_TO + i, &format!("{}...", p.service.replace('&', "&&")));
                    }
                    menu.sub(tr!("Add an account"), sub);
                }
                for (i, p) in silent.iter().enumerate() {
                    menu.item(AGAIN + i, &tf!("Sign in again: {0}...", p.title().replace('&', "&&")));
                }
                let p = cursor_pos();
                match menu.show(hwnd, p.x, p.y) {
                    0 => {}
                    n if n >= AGAIN => sign_in(hwnd, silent[n - AGAIN].m.id.clone(), false),
                    n if n >= ADD_TO => match services.get(n - ADD_TO) {
                        Some(s) => self.add_account(hwnd, s),
                        None => crate::cpanel::open_own("Plugins"),
                    },
                    n => self.new_calendar(hwnd, &v[n - 1].0, &v[n - 1].1),
                }
            }
            Hot::NewCalendar(i) => {
                let Some((c, who, _)) = self.cals.get(i).cloned() else { return };
                self.new_calendar(hwnd, c.key.split('/').next().unwrap_or(""), &who);
            }
            Hot::Show(i) => {
                let Some((c, _, shown)) = self.cals.get(i) else { return };
                calendar::show(&c.key, !shown);
                self.load();
            }
            Hot::Event(i) => {
                let Some(it) = self.items.get(i) else { return };
                let (e, from) = (it.e.clone(), it.from);
                self.sel = from;
                invalidate(hwnd);
                self.open(hwnd, e);
            }
            Hot::More(d) => {
                self.sel = d;
                invalidate(hwnd);
                let list: Vec<Event> = self.items.iter().filter(|i| i.from <= d && d <= i.to).map(|i| i.e.clone()).collect();
                let (y, m, day) = civil_from_days(d);
                let menu = Menu::new();
                for (i, e) in list.iter().enumerate() {
                    menu.item(i + 1, &format!("{}\t{}", title_of(e).replace('&', "&&").replace('\t', " "), calendar::when_text(e, y, m, day)));
                }
                let p = cursor_pos();
                let n = menu.show(hwnd, p.x, p.y);
                if let Some(e) = n.checked_sub(1).and_then(|i| list.get(i)) {
                    self.open(hwnd, e.clone());
                }
            }
        }
        invalidate(hwnd);
    }
    fn menu(&mut self, hwnd: HWND, hot: Hot) {
        let p = cursor_pos();
        match hot {
            Hot::Event(i) => {
                let Some(e) = self.items.get(i).map(|i| i.e.clone()) else { return };
                let ro = self.readonly(&e);
                let menu = Menu::new();
                calendar::link_menu(&menu, &e);
                calendar::menu(&menu, &e, ro);
                menu.sep();
                menu.item(3, &tf!("Hide the calendar “{0}”", calendar::calendar_name(&e.cal).replace('&', "&&")));
                let n = menu.show(hwnd, p.x, p.y);
                if calendar::follow(hwnd, &e, n) {
                    return;
                }
                match calendar::chosen(n) {
                    Some((true, which)) => _ = calendar::edit_dialog(hwnd, e, which),
                    Some((false, which)) => calendar::delete(&e, which),
                    None if n == 3 => calendar::show(&e.cal, false),
                    None => return,
                }
                self.load();
            }
            Hot::Cell(d) | Hot::More(d) => {
                self.sel = d;
                invalidate(hwnd);
                let menu = Menu::new();
                menu.item(1, tr!("New event"));
                if menu.show(hwnd, p.x, p.y) == 1 {
                    self.new_event(hwnd, d);
                }
            }
            _ => return,
        }
        invalidate(hwnd);
    }
    fn key(&mut self, hwnd: HWND, vk: u32) -> bool {
        match vk {
            VK_LEFT => self.select(self.sel - 1),
            VK_RIGHT => self.select(self.sel + 1),
            VK_UP => self.select(self.sel - 7),
            VK_DOWN => self.select(self.sel + 7),
            VK_PRIOR => self.go(add_months(self.month, -1)),
            VK_NEXT => self.go(add_months(self.month, 1)),
            VK_HOME => self.click(hwnd, Hot::Today),
            VK_RETURN => self.new_event(hwnd, self.sel),
            _ => return false,
        }
        invalidate(hwnd);
        true
    }
}
fn calendar_color(c: &Calendar, t: &gfx::Theme) -> COLORREF {
    calendar::calendar_color(&c.key).unwrap_or(t.accent)
}
/// Black or white, whichever reads better on a color.
fn on(c: COLORREF) -> COLORREF {
    let (r, g, b) = (c & 0xFF, c >> 8 & 0xFF, c >> 16 & 0xFF);
    if r * 299 + g * 587 + b * 114 > 140_000 {
        gfx::rgb(0, 0, 0)
    } else {
        gfx::rgb(255, 255, 255)
    }
}

impl Wnd for Cal {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            crate::comeback::WM_REMEMBER => {
                crate::comeback::write(hwnd, wp, "calendar=1\n");
                Some(1)
            }
            WM_CREATE => {
                set_window_icon(hwnd, ICON_CALENDAR);
                crate::applink::set_apart(hwnd, crate::applink::CALENDAR, "--calendar", tr!("Calendar"), ICON_CALENDAR);
                set_dark_titlebar(hwnd, gfx::theme().dark);
                let dpi = dpi_of(hwnd);
                if dpi != self.dpi {
                    self.dpi = dpi;
                    self.fonts = Fonts::new(dpi);
                }
                crate::app::register(hwnd);
                unsafe { SetTimer(hwnd, T_DAY, 30_000, std::ptr::null()) };
                Some(0)
            }
            WM_TIMER if wp == T_DAY => {
                let t = today();
                if t != self.today {
                    if self.sel == self.today {
                        self.sel = t;
                    }
                    self.today = t;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_SIZE => {
                invalidate(hwnd);
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let mm = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mm.ptMinTrackSize = POINT { x: self.s(760), y: self.s(520) };
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, rc| self.draw(dc, &rc));
                self.bb = bb;
                Some(0)
            }
            WM_MOUSEMOVE => {
                let hot = self.at(x_of(lp), y_of(lp));
                if hot != self.hot {
                    self.hot = hot;
                    invalidate(hwnd);
                }
                track_leave(hwnd);
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.hot = Hot::None;
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                self.click(hwnd, self.at(x_of(lp), y_of(lp)));
                Some(0)
            }
            WM_LBUTTONDBLCLK => {
                match self.at(x_of(lp), y_of(lp)) {
                    Hot::Cell(d) => {
                        self.new_event(hwnd, d);
                        invalidate(hwnd);
                    }
                    // quick clicks on the arrows
                    h => self.click(hwnd, h),
                }
                Some(0)
            }
            WM_RBUTTONUP => {
                self.menu(hwnd, self.at(x_of(lp), y_of(lp)));
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = hiword(wp) as i16 as i32;
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                if gfx::hit(&self.r_side, p.x, p.y) {
                    self.side.by(-d * self.s(64) / 120);
                } else {
                    self.wheel += d;
                    let n = self.wheel / 120;
                    self.wheel -= n * 120;
                    if n == 0 {
                        return Some(0);
                    }
                    if p.x < self.r_side.right {
                        self.side_month = add_months(self.side_month, -n);
                    } else {
                        self.go(add_months(self.month, -n));
                    }
                }
                self.hot = Hot::None;
                invalidate(hwnd);
                Some(0)
            }
            WM_GO_TO => {
                self.go_to();
                invalidate(hwnd);
                Some(0)
            }
            WM_CREATED => {
                if let Err(e) = *unsafe { take_box::<Result<(), String>>(lp) } {
                    dialogs::error(hwnd, &tf!("The calendar couldn't be created.\n{0}", e));
                }
                self.load();
                invalidate(hwnd);
                Some(0)
            }
            WM_SIGNED_IN => {
                if let Err(e) = *unsafe { take_box::<Result<(), String>>(lp) } {
                    dialogs::error(hwnd, &e);
                }
                self.load();
                invalidate(hwnd);
                Some(0)
            }
            WM_KEYDOWN => self.key(hwnd, wp as u32).then_some(0),
            // events or calendars changed: here, by a sync or in another window
            crate::app::WM_APP_CONFIG => {
                self.load();
                invalidate(hwnd);
                Some(0)
            }
            m if m == crate::plugins::WM_APP_PLUGINS => {
                self.load();
                invalidate(hwnd);
                Some(0)
            }
            crate::app::WM_APP_THEME => {
                set_dark_titlebar(hwnd, gfx::theme().dark);
                invalidate(hwnd);
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                invalidate(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            _ => None,
        }
    }
}
