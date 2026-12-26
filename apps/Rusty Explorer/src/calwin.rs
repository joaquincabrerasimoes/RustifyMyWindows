//! The Calendar window: a month with its events written in the days (calendar.rs has the events),
//! a small month to move around and the calendars to show. Opened from the clock's panel or with
//! `--calendar`. One window, with a thread of its own.
use crate::calendar::{self, civil_from_days, days_from_civil, Calendar, Event};
use crate::flyouts::{day_abbrev, day_cell, first_weekday, lead_days, month_abbrev, month_name};
use crate::gfx::{self, g, sc, Fonts};
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicIsize, Ordering};

const CLASS: &str = "BS_Calendar";
const T_DAY: usize = 1;
static WINDOW: AtomicIsize = AtomicIsize::new(0);

pub fn open() {
    let h = WINDOW.load(Ordering::SeqCst) as HWND;
    if h != 0 && unsafe { IsWindow(h) } != 0 {
        if unsafe { IsIconic(h) } != 0 {
            unsafe { ShowWindow(h, SW_RESTORE) };
        }
        force_foreground(h);
        return;
    }
    crate::app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    let r = std::thread::Builder::new().name("calendar".into()).spawn(|| {
        com_init();
        static REG: std::sync::Once = std::sync::Once::new();
        REG.call_once(|| register_class::<Cal>(CLASS, CS_DBLCLKS, IDC_ARROW));
        let wa = monitor_info_at(cursor_pos()).rcWork;
        let dpi = unsafe { GetDpiForSystem() };
        let w = sc(1240, dpi).min(wa.right - wa.left - 40);
        let h = sc(800, dpi).min(wa.bottom - wa.top - 40);
        let (x, y) = (wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2);
        let hwnd = create_window(Cal::new(dpi), CLASS, "Calendar", WS_OVERLAPPEDWINDOW, 0, x, y, w, h, 0);
        if hwnd != 0 {
            WINDOW.store(hwnd as isize, Ordering::SeqCst);
            unsafe {
                ShowWindow(hwnd, SW_SHOWNORMAL);
                SetForegroundWindow(hwnd);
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
    /// Calendars, the plugin each comes from, and if it's shown.
    cals: Vec<(Calendar, String, bool)>,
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
        "(No title)"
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
        let plugins = crate::plugins::plugins();
        self.cals = calendar::calendars()
            .into_iter()
            .map(|c| {
                let id = c.key.split('/').next().unwrap_or("");
                let from = plugins.iter().find(|p| p.m.id == id).map_or("Rusty Explorer".into(), |p| p.m.name.clone());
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
    /// Select a day and show it.
    fn select(&mut self, d: Day) {
        self.sel = d;
        let (y, m, _) = date(d);
        if (y, m) != self.month {
            self.go((y, m));
        }
    }
    fn color(&self, e: &Event, t: &gfx::Theme) -> COLORREF {
        calendar::calendar_color(&e.cal).unwrap_or(t.accent)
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
        let groups = self.cals.iter().enumerate().filter(|(i, c)| *i == 0 || self.cals[i - 1].1 != c.1).count() as i32;
        self.side.set(self.cals.len() as i32 * row + groups * s(34), gfx::height(&area));
        let saved = unsafe { SaveDC(dc) };
        unsafe { IntersectClipRect(dc, area.left, area.top, area.right, area.bottom) };
        let mut y = area.top - self.side.pos;
        for i in 0..self.cals.len() {
            let (c, from, shown) = self.cals[i].clone();
            if i == 0 || self.cals[i - 1].1 != from {
                gfx::label(dc, &from, &gfx::rc(s(18), y + s(8), r.right - s(16), y + s(34)), t.dim, self.fonts.bold);
                y += s(34);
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
        for (i, (hot, ch, name)) in [(Hot::Add, g::ADD, "Add a calendar"), (Hot::Settings, g::SETTINGS, "Calendar settings")].into_iter().enumerate() {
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
        let w = gfx::measure(dc, self.fonts.ui, "Today") + s(28);
        let b = gfx::rcw(x, s(11), w, s(32));
        self.button(dc, b, Hot::Today, t);
        gfx::round_frame(dc, &b, s(4), t.border);
        gfx::text(dc, "Today", &b, t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        x += w + s(8);
        for (hot, ch) in [(Hot::Prev, g::CHEVRON_UP), (Hot::Next, g::CHEVRON_DOWN)] {
            let b = gfx::rcw(x, s(11), s(32), s(32));
            self.button(dc, b, hot, t);
            gfx::glyph(dc, self.fonts.icon_sm, ch, &b, t.text);
            x += s(34);
        }
        let w = gfx::measure(dc, self.fonts.bold, "New event") + s(50);
        let b = gfx::rcw(r.right - s(16) - w, s(11), w, s(32));
        gfx::round_fill(dc, &b, s(4), if self.hot == Hot::New { gfx::blend(t.accent, t.text, 0.88) } else { t.accent });
        gfx::glyph(dc, self.fonts.icon_sm, g::ADD, &gfx::rcw(b.left + s(10), b.top, s(20), s(32)), t.accent_text);
        gfx::label(dc, "New event", &gfx::rc(b.left + s(36), b.top, b.right, b.bottom), t.accent_text, self.fonts.bold);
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
                    gfx::label(dc, &format!("+{n} more"), &gfx::rc(b.left + s(9), b.top, b.right, b.bottom), t.dim, self.fonts.small);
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
    fn new_event(&mut self, hwnd: HWND, d: Day) {
        let (y, m, d) = civil_from_days(d);
        calendar::edit_dialog(hwnd, calendar::blank(y, m, d));
    }
    fn readonly(&self, e: &Event) -> bool {
        self.cals.iter().any(|c| c.0.key == e.cal && c.0.readonly)
    }
    /// Edit an event, or show it when its calendar can't be changed.
    fn open_event(&mut self, hwnd: HWND, e: Event) {
        if !self.readonly(&e) {
            calendar::edit_dialog(hwnd, e);
            return;
        }
        let ((y, m, d), (y2, m2, d2)) = (civil_from_days(e.days().0), civil_from_days(e.days().1));
        let day = |y: i64, m: i64, d: i64| {
            let dow = (days_from_civil(y, m, d) + 4).rem_euclid(7);
            crate::taskbar::fmt_long_date(&SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: dow as u16, wDay: d as u16, ..Default::default() })
        };
        let mut text = day(y, m, d);
        if (y, m, d) != (y2, m2, d2) {
            text += &format!(" \u{2013} {}", day(y2, m2, d2));
        }
        if !e.all_day {
            text += &format!("\n{} \u{2013} {}", calendar::fmt_clock(e.start), calendar::fmt_clock(e.end));
        }
        for x in [&e.location, &e.notes] {
            if !x.trim().is_empty() {
                text += &format!("\n\n{}", x.trim());
            }
        }
        text += &format!("\n\nCalendar: {} (can't be changed)", calendar::calendar_name(&e.cal));
        message_box(hwnd, &text, title_of(&e), 0);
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
            Hot::Add => crate::cpanel::open_own("Plugins"),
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
                self.open_event(hwnd, e);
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
                    self.open_event(hwnd, e.clone());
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
                menu.item(1, if ro { "Open" } else { "Edit" }).item_if(2, "Delete", !ro).sep();
                menu.item(3, &format!("Hide the calendar \u{201c}{}\u{201d}", calendar::calendar_name(&e.cal).replace('&', "&&")));
                match menu.show(hwnd, p.x, p.y) {
                    1 => self.open_event(hwnd, e),
                    2 => calendar::delete(&e.uid),
                    3 => calendar::show(&e.cal, false),
                    _ => return,
                }
                self.load();
            }
            Hot::Cell(d) | Hot::More(d) => {
                self.sel = d;
                invalidate(hwnd);
                let menu = Menu::new();
                menu.item(1, "New event");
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
            WM_CREATE => {
                set_window_icon(hwnd, ICON_CALENDAR);
                crate::applink::set_apart(hwnd, crate::applink::CALENDAR, "--calendar", "Calendar", ICON_CALENDAR);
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
