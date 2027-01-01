//! The window where the user chooses the icons and sees all the devices.
use crate::displays::{self, Display};
use crate::gui::{self, fill, rgb, round_rect, text, text_width, wz, App, Look, HDC, HWND, LPARAM, LRESULT, RECT, WPARAM};
use crate::monitor::{self, Ask, Msg, Shared};
use crate::store::{self, Icon, Prefs, Seen, Store, KINDS, MAX_ICONS};
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering::SeqCst};
use std::sync::Arc;

const CLASS: &str = "RustyBatteryMonitor";
/// Something was read.
const WM_NEWS: u32 = gui::WM_APP + 1;
const WM_FRONT: u32 = gui::WM_APP + 2;
const WM_DISPLAYCHANGE: u32 = 0x7E;
const LINE: u32 = gui::DT_VCENTER | gui::DT_SINGLELINE | gui::DT_END_ELLIPSIS;

static WINDOW: AtomicIsize = AtomicIsize::new(0);

#[repr(C)]
struct CHOOSECOLORW {
    size: u32,
    owner: HWND,
    inst: isize,
    result: u32,
    custom: *mut u32,
    flags: u32,
    data: isize,
    hook: isize,
    template: *const u16,
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SetForegroundWindow(h: HWND) -> i32;
    fn ShowWindow(h: HWND, cmd: i32) -> i32;
    fn IsIconic(h: HWND) -> i32;
    fn DestroyWindow(h: HWND) -> i32;
    fn AllowSetForegroundWindow(process: u32) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(m: isize, name: *const u8) -> *const c_void;
    fn CreateEventW(security: *const c_void, manual: i32, on: i32, name: *const u16) -> isize;
    fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> isize;
    fn SetEvent(h: isize) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn WaitForSingleObject(h: isize, ms: u32) -> u32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn SaveDC(dc: HDC) -> i32;
    fn RestoreDC(dc: HDC, n: i32) -> i32;
    fn IntersectClipRect(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> i32;
}

/// Open it, or bring it to the front.
pub fn open(sh: &Arc<Shared>) {
    let h = WINDOW.load(SeqCst);
    if h != 0 {
        unsafe { gui::PostMessageW(h, WM_FRONT, 0, 0) };
        return;
    }
    // (until the window says which one it is, another click must not make a second one)
    WINDOW.store(-1, SeqCst);
    let sh = sh.clone();
    std::thread::spawn(move || {
        gui::run(CLASS, tr!("Battery Monitor"), 860, 660, Win::new(sh));
        WINDOW.store(0, SeqCst);
    });
}
const EVENT: &str = "Local\\RustyBatteryMonitor.Configure";
/// The button of the Control Panel may be in another process, whose copy of the plugin reads no devices.
pub fn listen(sh: Arc<Shared>) {
    std::thread::spawn(move || unsafe {
        let h = CreateEventW(std::ptr::null(), 0, 0, wz(EVENT).as_ptr());
        while h != 0 && WaitForSingleObject(h, u32::MAX) == 0 {
            open(&sh);
        }
    });
}
/// Ask the copy of the taskbar to open the window. False: there is none.
pub fn ask() -> bool {
    unsafe {
        // EVENT_MODIFY_STATE
        let h = OpenEventW(2, 0, wz(EVENT).as_ptr());
        if h == 0 {
            return false;
        }
        AllowSetForegroundWindow(u32::MAX);
        let ok = SetEvent(h) != 0;
        CloseHandle(h);
        ok
    }
}
pub fn news() {
    let h = WINDOW.load(SeqCst);
    if h > 0 {
        unsafe { gui::PostMessageW(h, WM_NEWS, 0, 0) };
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Icons,
    Devices,
    General,
}
#[derive(Clone, PartialEq)]
enum Act {
    Tab(Tab),
    Add,
    Icon(usize, Field),
    Rename(String),
    Kind(String),
    Warn(String),
    Hide(String),
    Minutes,
    DefaultWarn,
    Tiers,
    Full,
    KeepLevel,
    Rough,
    G435,
    Read,
    Thumb,
}
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Device,
    Second,
    Style,
    Upright,
    Color,
    GlyphColor,
    Number,
    HideOff,
    Left,
    Displays,
    Up,
    Down,
    Remove,
}
const STYLES: [&str; 6] = ["bar", "battery", "outline", "inside", "ring", "text"];
fn style_name(s: &str) -> &'static str {
    match s {
        "battery" => tr!("Battery with the number inside"),
        "outline" => tr!("Symbol and battery"),
        "inside" => tr!("Symbol and battery with the number inside"),
        "ring" => tr!("Ring around the symbol"),
        "text" => tr!("Symbol and number"),
        _ => tr!("Thin bar under the number"),
    }
}
fn rough_name(number: bool) -> &'static str {
    if number { tr!("Approximate number") } else { tr!("Words") }
}
fn upright_name(up: bool) -> &'static str {
    if up { tr!("Battery standing up") } else { tr!("Battery lying down") }
}
/// "2: DELL U2720Q"
fn display_name(d: &Display) -> String {
    if d.name.is_empty() { tf!("Display {0}", d.number) } else { format!("{}: {}", d.number, d.name) }
}
/// Where the icon is, by the displays that are connected.
fn displays_name(chosen: &[String], all: &[Display]) -> String {
    let there: Vec<&Display> = all.iter().filter(|d| chosen.contains(&d.id)).collect();
    match there[..] {
        _ if chosen.is_empty() => tr!("On all displays").into(),
        [] => tr!("On a display that isn't connected").into(),
        [d] => tf!("Only on {0}", display_name(d)),
        _ => tf!("On displays {0}", there.iter().map(|d| d.number.to_string()).collect::<Vec<_>>().join(", ")),
    }
}
/// "" is a line in the menu.
const COLORS: [&str; 13] = ["auto", "brand", "accent", "text", "", "#22C55E", "#3B82F6", "#06B6D4", "#A855F7", "#EC4899", "#F59E0B", "#EF4444", "pick"];
fn color_name(c: &str) -> String {
    match c {
        "auto" => tr!("By level: green, yellow, red").into(),
        "brand" => tr!("The brand's").into(),
        "accent" => tr!("Windows' accent color").into(),
        "text" => tr!("Like the text").into(),
        "#22C55E" => tr!("Green").into(),
        "#3B82F6" => tr!("Blue").into(),
        "#06B6D4" => tr!("Turquoise").into(),
        "#A855F7" => tr!("Purple").into(),
        "#EC4899" => tr!("Pink").into(),
        "#F59E0B" => tr!("Yellow").into(),
        "#EF4444" => tr!("Red").into(),
        "pick" => tr!("Another color...").into(),
        c => c.into(),
    }
}
fn colorref(hex: &str) -> Option<u32> {
    let v = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
    Some(rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}
fn warn_name(w: u8) -> String {
    if w == 0 { tr!("Never").into() } else { tf!("At {0}%", w) }
}
fn glyph_text(hex: &str) -> String {
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_default()
}

pub struct Win {
    sh: Arc<Shared>,
    look: Look,
    hwnd: HWND,
    tab: Tab,
    hits: Vec<(RECT, Act)>,
    hot: Option<Act>,
    scroll: i32,
    /// Of the page, and what is seen of it.
    height: (i32, i32),
    drag: Option<(i32, i32)>,
    edit: Option<(String, String)>,
    displays: Vec<Display>,
}
/// A filled circle: a character, because GDI only smooths text.
fn dot(dc: HDC, l: &Look, r: &RECT, c: u32) {
    text(dc, r, "\u{E91F}", l.icons(r.w() * 96 / l.dpi), c, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
}

/// A gauge as Rusty Explorer draws it on the taskbar, for the preview.
fn preview(dc: HDC, l: &Look, r: &RECT, icon: &Icon, d: Option<&Seen>, st: &Store) {
    let dim = d.is_none_or(|d| d.status.asleep || !d.status.connected || monitor::old(d, st));
    let ink = if dim { l.t.muted } else { l.t.text };
    let pick = |c: &str| monitor::color(c, d, st).and_then(|c| colorref(&c)).unwrap_or(ink);
    let (color, glyph_color) = (pick(&icon.color), pick(&icon.glyph_color));
    let glyph = glyph_text(d.map_or("E83F", |d| st.glyph(&d.status)));
    let percent_of = |d: Option<&Seen>| d.and_then(|d| d.status.percent).unwrap_or(0) as i32;
    let level_of = |d: Option<&Seen>| if icon.number { d.map_or("–".into(), |d| monitor::level(d, st)) } else { String::new() };
    let (percent, level) = (percent_of(d), level_of(d));
    // the other battery of the same icon: its level, number and color
    let other = monitor::second(icon, st).map(|b| (percent_of(Some(b)), level_of(Some(b)), monitor::color(&icon.color, Some(b), st).and_then(|c| colorref(&c)).unwrap_or(ink)));
    let font = l.font(13, 400);
    let (gw, tw) = (l.sc(22), if level.is_empty() { 0 } else { text_width(dc, &level, font).max(l.sc(24)) });
    let mid = (r.top + r.bottom) / 2;
    let center = (r.left + r.right) / 2;
    let sym = |x: i32| text(dc, &RECT::new(x, r.top, x + gw, r.bottom), &glyph, l.icons(16), glyph_color, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
    let up = icon.upright;
    // a battery standing up is narrow: its number goes without the %
    let words_in = |level: &str| match icon.style.as_str() {
        "outline" => String::new(),
        _ if up => level.trim_end_matches('%').to_string(),
        _ => level.to_string(),
    };
    let inside = words_in(&level);
    let inside2 = other.as_ref().map_or(String::new(), |o| words_in(&o.1));
    let small = l.font(11, 600);
    let iw = [&inside, &inside2].into_iter().filter(|t| !t.is_empty()).map(|t| text_width(dc, t, small)).max().unwrap_or(0);
    let (bw, bh) = match up {
        true if iw == 0 => (l.sc(17), l.sc(29)),
        true => (l.sc(22).max(iw + l.sc(6)), l.sc(31)),
        false => (l.sc(36).max(iw + l.sc(10)), l.sc(18)),
    };
    let one = |x: i32, mid: i32, percent: i32, inside: &str, color: u32| {
        let (w, h) = (bw, bh);
        let b = RECT::new(x, mid - h / 2, x + w, mid + h / 2);
        round_rect(dc, &b, l.sc(4), ink);
        round_rect(dc, &b.inset(l.sc(1).max(1)), l.sc(3), l.t.card);
        let tip = if up { RECT::new(x + w / 3, b.top - l.sc(2), b.right - w / 3, b.top) } else { RECT::new(b.right, mid - l.sc(3), b.right + l.sc(2), mid + l.sc(3)) };
        fill(dc, &tip, ink);
        let i = b.inset(l.sc(2).max(2));
        if percent > 0 {
            let on = if up {
                RECT::new(i.left, i.bottom - ((i.bottom - i.top) * percent / 100).max(l.sc(3)), i.right, i.bottom)
            } else {
                RECT::new(i.left, i.top, i.left + (i.w() * percent / 100).max(l.sc(3)), i.bottom)
            };
            round_rect(dc, &on, l.sc(2), color);
        }
        text(dc, &b, inside, small, l.t.text, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
    };
    // both: one over the other, or side by side when they stand up
    let gap = l.sc(3);
    let all = if up && other.is_some() { bw * 2 + gap } else { bw };
    let body = |x: i32| match &other {
        None => one(x, mid, percent, &inside, color),
        Some(o) => {
            let (x2, off) = if up { (x + bw + gap, 0) } else { (x, (bh + gap) / 2) };
            one(x, mid - off, percent, &inside, color);
            one(x2, mid + off, o.0, &inside2, o.2);
        }
    };
    let words = |x: i32, up: i32| text(dc, &RECT::new(x, r.top - up, x + tw, r.bottom - up), &level, font, ink, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
    match icon.style.as_str() {
        "battery" => body(center - all / 2),
        "outline" | "inside" => {
            let x = center - (gw + l.sc(4) + all) / 2;
            sym(x);
            body(x + gw + l.sc(4));
        }
        "ring" => {
            let q = l.sc(26);
            let c = RECT::new(center - q / 2, mid - q / 2, center + q / 2, mid + q / 2);
            let track = l.t.hover;
            // a ring of dots, which needs nothing but ellipses
            for n in 0..36 {
                let a = n as f32 * std::f32::consts::TAU / 36.0 - std::f32::consts::FRAC_PI_2;
                let (x, y) = (center as f32 + a.cos() * (q / 2) as f32, mid as f32 + a.sin() * (q / 2) as f32);
                let k = l.sc(3).max(2);
                let on = if n * 100 < percent * 36 { color } else { track };
                dot(dc, l, &RECT::new(x as i32 - k / 2, y as i32 - k / 2, x as i32 - k / 2 + k, y as i32 - k / 2 + k), on);
            }
            text(dc, &c, &glyph, l.icons(12), glyph_color, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
        }
        "text" => {
            let x = center - (gw + l.sc(4) + tw) / 2;
            sym(x);
            words(x + gw + l.sc(4), 0);
        }
        _ => {
            let bar = tw.max(l.sc(24));
            let x = center - (gw + l.sc(4) + bar) / 2;
            sym(x);
            let x = x + gw + l.sc(4);
            words(x, l.sc(2));
            let y = mid + l.sc(9);
            fill(dc, &RECT::new(x, y, x + bar, y + l.sc(3)), l.t.hover);
            fill(dc, &RECT::new(x, y, x + bar * percent / 100, y + l.sc(3)), color);
        }
    }
}

/// Windows' accent color, as the panels of Rusty Explorer have it (`gfx.rs` there): a dark one is lighter on dark.
fn accent(t: &mut gui::Theme) {
    let mix = |c: u32, with: u32, f: f32| (0..3).fold(0, |o, i| {
        let (a, b) = ((c >> (i * 8) & 0xFF) as f32, (with >> (i * 8) & 0xFF) as f32);
        o | ((a + (b - a) * f) as u32) << (i * 8)
    });
    let light = |c: u32| ((c & 0xFF) * 299 + (c >> 8 & 0xFF) * 587 + (c >> 16 & 0xFF) * 114) / 1000;
    let mut c = crate::monitor::accent_color();
    if light(t.bg) < 128 && light(c) < 110 {
        c = mix(c, 0xFF_FFFF, 0.45);
    }
    (t.accent, t.accent_hover, t.on_accent) = (c, mix(c, t.text, 0.15), if light(c) > 140 { 0x141414 } else { 0xFF_FFFF });
}

impl Win {
    pub fn new(sh: Arc<Shared>) -> Win {
        Win { sh, look: Look::new(), hwnd: 0, tab: Tab::Icons, hits: vec![], hot: None, scroll: 0, height: (0, 0), drag: None, edit: None, displays: displays::list() }
    }
    fn button(&mut self, dc: HDC, r: RECT, label: &str, act: Act, strong: bool) {
        let hot = self.hot.as_ref() == Some(&act);
        let t = self.look.t;
        let (bg, fg) = match (strong, hot) {
            (true, false) => (t.accent, t.on_accent),
            (true, true) => (t.accent_hover, t.on_accent),
            (false, true) => (t.press, t.text),
            _ => (t.hover, t.text),
        };
        round_rect(dc, &r, self.look.sc(5), bg);
        text(dc, &r.inset(self.look.sc(6)), label, self.look.font(13, 400), fg, LINE | gui::DT_CENTER);
        self.hits.push((r, act));
    }
    fn wide(&self, dc: HDC, label: &str) -> i32 {
        text_width(dc, label, self.look.font(13, 400)) + self.look.sc(26)
    }
    /// A box with what is chosen, which opens a menu.
    fn choice(&mut self, dc: HDC, r: RECT, value: &str, swatch: Option<u32>, act: Act) {
        let l = &self.look;
        let hot = self.hot.as_ref() == Some(&act);
        round_rect(dc, &r, l.sc(5), if hot { l.t.press } else { l.t.hover });
        let mut x = r.left + l.sc(10);
        if let Some(c) = swatch {
            let m = (r.top + r.bottom) / 2;
            dot(dc, l, &RECT::new(x, m - l.sc(6), x + l.sc(12), m + l.sc(6)), c);
            x += l.sc(18);
        }
        text(dc, &RECT::new(x, r.top, r.right - l.sc(24), r.bottom), value, l.font(13, 400), l.t.text, LINE);
        text(dc, &RECT::new(r.right - l.sc(24), r.top, r.right - l.sc(6), r.bottom), "\u{E70D}", l.icons(9), l.t.muted, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
        self.hits.push((r, act));
    }
    fn switch(&mut self, dc: HDC, right: i32, mid: i32, on: bool, act: Act) {
        let l = &self.look;
        let r = RECT::new(right - l.sc(40), mid - l.sc(10), right, mid + l.sc(10));
        round_rect(dc, &r, l.sc(10), if on { l.t.accent } else { l.t.muted });
        round_rect(dc, &r.inset(l.sc(1).max(1)), l.sc(9), if on { l.t.accent } else { l.t.card });
        let x = if on { r.right - l.sc(16) } else { r.left + l.sc(4) };
        let c = if on { l.t.on_accent } else { l.t.muted };
        dot(dc, l, &RECT::new(x, mid - l.sc(6), x + l.sc(12), mid + l.sc(6)), c);
        self.hits.push((r, act));
    }
    fn paint_icons(&mut self, dc: HDC, st: &Store, left: i32, right: i32, mut y: i32) -> i32 {
        let dpi = self.look.dpi;
        let s = |v: i32| v * dpi / 96;
        let (full, gap) = (st.icons.len(), s(10));
        let all = self.displays.clone();
        for (n, icon) in st.icons.iter().enumerate() {
            // (nothing to choose with one display)
            let where_ = all.len() > 1 || !icon.displays.is_empty();
            // (nor a second battery with one device)
            let pair = !icon.device.is_empty() && (!icon.second.is_empty() || st.shown().iter().any(|d| d.status.key != icon.device));
            let card = RECT::new(left, y, right, y + s(if where_ || pair { 204 } else { 168 }));
            round_rect(dc, &card, s(8), self.look.t.card);
            let d = monitor::shown_by(icon, st);
            let show = RECT::new(card.left + s(14), card.top + s(14), card.left + s(134), card.bottom - s(14));
            round_rect(dc, &show, s(6), self.look.t.bg);
            preview(dc, &self.look, &show, icon, d, st);
            let (x, end) = (show.right + s(16), card.right - s(14));
            let half = (end - x - gap) / 2;
            let at = |col: i32, row: i32| {
                let (l, t) = (x + col * (half + gap), card.top + s(14) + row * s(36));
                RECT::new(l, t, l + half, t + s(30))
            };
            let device = if icon.device.is_empty() { tr!("All devices").to_string() } else { d.map_or(tr!("A device that wasn't found").to_string(), |d| st.name(&d.status)) };
            self.choice(dc, at(0, 0), &device, None, Act::Icon(n, Field::Device));
            self.choice(dc, at(1, 0), style_name(&icon.style), None, Act::Icon(n, Field::Style));
            let ink = self.look.t.text;
            let swatch = |c: &str| Some(monitor::color(c, d, st).and_then(|c| colorref(&c)).unwrap_or(ink));
            self.choice(dc, at(0, 1), &tf!("Level: {0}", color_name(&icon.color)), swatch(&icon.color), Act::Icon(n, Field::Color));
            self.choice(dc, at(1, 1), &tf!("Symbol: {0}", color_name(&icon.glyph_color)), swatch(&icon.glyph_color), Act::Icon(n, Field::GlyphColor));
            let r = at(0, 2);
            let mid = (r.top + r.bottom) / 2;
            let mut bx = x;
            for (label, on, f) in [(tr!("Number"), icon.number, Field::Number), (tr!("Hide while it is off"), icon.hide_off, Field::HideOff)] {
                self.switch(dc, bx + s(40), mid, on, Act::Icon(n, f));
                let w = text_width(dc, label, self.look.font(13, 400));
                text(dc, &RECT::new(bx + s(48), r.top, bx + s(52) + w, r.bottom), label, self.look.font(13, 400), self.look.t.text, LINE);
                bx += s(68) + w;
            }
            let (r4, label) = (at(0, 3), tr!("To the left of the hidden icons"));
            self.switch(dc, x + s(40), (r4.top + r4.bottom) / 2, icon.left, Act::Icon(n, Field::Left));
            let battery = icon.has_battery();
            if battery {
                self.choice(dc, at(1, 3), upright_name(icon.upright), None, Act::Icon(n, Field::Upright));
            }
            text(dc, &RECT::new(x + s(48), r4.top, if battery { r4.right } else { end }, r4.bottom), label, self.look.font(13, 400), self.look.t.text, LINE);
            if where_ {
                self.choice(dc, at(0, 4), &displays_name(&icon.displays, &all), None, Act::Icon(n, Field::Displays));
            }
            if pair {
                let name = match st.seen.iter().find(|d| d.status.key == icon.second) {
                    _ if icon.second.is_empty() => tr!("Second battery: none").to_string(),
                    Some(b) => tf!("Second battery: {0}", st.name(&b.status)),
                    None => tf!("Second battery: {0}", tr!("A device that wasn't found")),
                };
                self.choice(dc, at(where_ as i32, 4), &name, None, Act::Icon(n, Field::Second));
            }
            let mut bx = end;
            for (g, f, on) in [("\u{E74D}", Field::Remove, true), ("\u{E70D}", Field::Down, n + 1 < full), ("\u{E70E}", Field::Up, n > 0)] {
                let b = RECT::new(bx - s(30), r.top, bx, r.bottom);
                let act = Act::Icon(n, f);
                if on && self.hot.as_ref() == Some(&act) {
                    round_rect(dc, &b, s(5), self.look.t.press);
                }
                text(dc, &b, g, self.look.icons(13), if on { self.look.t.text } else { self.look.t.press }, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
                if on {
                    self.hits.push((b, act));
                }
                bx -= s(34);
            }
            y = card.bottom + gap;
        }
        if full < MAX_ICONS {
            let label = tr!("Add an icon");
            let w = self.wide(dc, label);
            self.button(dc, RECT::new(left, y, left + w, y + s(32)), label, Act::Add, true);
            y += s(42);
        }
        let note = tr!("Each one is an icon of its own on the taskbar: drag them there to change their order, also to the other side of the hidden icons. Click one to open its panel.");
        text(dc, &RECT::new(left, y, right, y + s(40)), note, self.look.font(12, 400), self.look.t.muted, gui::DT_WORDBREAK);
        y += s(44);
        if all.len() > 1 {
            let note = tr!("An icon can only be on displays that have a taskbar: right-click the taskbar > Show on all displays.");
            text(dc, &RECT::new(left, y, right, y + s(36)), note, self.look.font(12, 400), self.look.t.muted, gui::DT_WORDBREAK);
            y += s(40);
        }
        y
    }
    fn paint_devices(&mut self, dc: HDC, st: &Store, left: i32, right: i32, mut y: i32) -> i32 {
        let dpi = self.look.dpi;
        let s = |v: i32| v * dpi / 96;
        if st.seen.is_empty() {
            let r = RECT::new(left, y + s(40), right, y + s(100));
            text(dc, &r, tr!("No devices yet. Wireless devices appear here when they are on."), self.look.font(14, 400), self.look.t.muted, gui::DT_CENTER | gui::DT_WORDBREAK);
            return r.bottom;
        }
        let mut list: Vec<&Seen> = st.seen.iter().collect();
        list.sort_by_key(|d| (d.status.unsupported, !d.status.connected, st.name(&d.status).to_lowercase()));
        for d in list {
            let q = &d.status;
            let p = st.prefs(&q.key);
            // (one more line for the notice of a rough level)
            let more = if q.coarse { s(20) } else { 0 };
            let card = RECT::new(left, y, right, y + s(96) + more);
            round_rect(dc, &card, s(8), self.look.t.card);
            let ink = if p.hidden || !q.connected { self.look.t.muted } else { self.look.t.text };
            text(dc, &RECT::new(card.left + s(12), card.top, card.left + s(48), card.top + s(54)), &glyph_text(st.glyph(q)), self.look.icons(20), ink, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
            let (x, end) = (card.left + s(58), card.right - s(14));
            let name = RECT::new(x - s(6), card.top + s(8), end - s(110), card.top + s(32));
            let act = Act::Rename(q.key.clone());
            let editing = self.edit.as_ref().filter(|e| e.0 == q.key).map(|e| format!("{}|", e.1));
            if editing.is_some() || self.hot.as_ref() == Some(&act) {
                round_rect(dc, &name, s(4), self.look.t.hover);
            }
            text(dc, &RECT::new(x, name.top, name.right - s(4), name.bottom), editing.as_deref().unwrap_or(&st.name(q)), self.look.font(15, 600), ink, LINE);
            self.hits.push((name, act));
            if !q.unsupported {
                let level = if q.connected && q.charging { format!("\u{26A1} {}", monitor::level(d, st)) } else { monitor::level(d, st) };
                text(dc, &RECT::new(end - s(106), card.top + s(8), end, card.top + s(32)), &level, self.look.font(16, 600), ink, LINE | gui::DT_RIGHT);
            }
            let sub: Vec<String> = [q.via.clone(), q.detail.clone(), monitor::state(d), q.note.clone()].into_iter().filter(|t| !t.is_empty()).collect();
            text(dc, &RECT::new(x, card.top + s(32), end, card.top + s(52)), &sub.join(" · "), self.look.font(12, 400), self.look.t.muted, LINE);
            if q.coarse {
                let notice = format!("\u{26A0} {}", tr!("This device doesn't say its exact level: any percentage of it is an approximation."));
                text(dc, &RECT::new(x, card.top + s(52), end, card.top + s(72)), &notice, self.look.font(12, 400), ink, LINE);
            }
            let (top, low) = (card.top + s(58) + more, card.top + s(86) + more);
            self.choice(dc, RECT::new(x, top, x + s(230), low), store::kind_name(st.kind(q)), None, Act::Kind(q.key.clone()));
            if !q.unsupported {
                let warn = p.warn.map_or(tr!("Warn: like the others").to_string(), |w| tf!("Warn: {0}", warn_name(w)));
                self.choice(dc, RECT::new(x + s(240), top, x + s(440), low), &warn, None, Act::Warn(q.key.clone()));
                let label = tr!("Show it");
                let w = text_width(dc, label, self.look.font(13, 400));
                self.switch(dc, end, (top + low) / 2, !p.hidden, Act::Hide(q.key.clone()));
                text(dc, &RECT::new(end - s(50) - w, top, end - s(48), low), label, self.look.font(13, 400), self.look.t.text, LINE);
            }
            y = card.bottom + s(8);
        }
        y
    }
    fn paint_general(&mut self, dc: HDC, st: &Store, left: i32, right: i32, mut y: i32) -> i32 {
        let dpi = self.look.dpi;
        let s = |v: i32| v * dpi / 96;
        let g = &st.general;
        type Row = (&'static str, &'static str, Act, Result<bool, String>);
        let rows: [Row; 7] = [
            (tr!("Read the batteries"), tr!("Also when a device is connected and when a panel is opened."), Act::Minutes, Err(tn!(g.minutes as i64, "Every minute", "Every {0} minutes", g.minutes))),
            (tr!("Warn when a battery is low"), tr!("Each device can have its own level, on the page Devices."), Act::DefaultWarn, Err(warn_name(g.warn))),
            (tr!("Warn again at 10% and at 5%"), "", Act::Tiers, Ok(g.tiers)),
            (tr!("Say when a device is fully charged"), "", Act::Full, Ok(g.full)),
            (tr!("Keep showing the last level of a device that is off or asleep"), tr!("It is drawn paler."), Act::KeepLevel, Ok(g.keep_level)),
            (tr!("Devices that only say a rough level"), tr!("Some controllers only say full, medium, low or empty. The number is an approximation."), Act::Rough, Err(rough_name(g.rough_number).into())),
            (tr!("Read the Logitech G435 while it plays"), tr!("Some of these headsets make a short noise when they are asked."), Act::G435, Ok(g.g435)),
        ];
        for (title, sub, act, value) in rows {
            let card = RECT::new(left, y, right, y + s(60));
            round_rect(dc, &card, s(8), self.look.t.card);
            let end = card.right - s(16);
            let edge = end - if value.is_ok() { s(56) } else { s(196) };
            let split = if sub.is_empty() { card.bottom } else { card.top + s(32) };
            text(dc, &RECT::new(card.left + s(16), card.top + if sub.is_empty() { 0 } else { s(8) }, edge, split), title, self.look.font(14, 400), self.look.t.text, LINE);
            text(dc, &RECT::new(card.left + s(16), split, edge, card.bottom - s(8)), sub, self.look.font(12, 400), self.look.t.muted, LINE);
            let mid = (card.top + card.bottom) / 2;
            match value {
                Ok(on) => self.switch(dc, end, mid, on, act),
                Err(v) => self.choice(dc, RECT::new(end - s(180), mid - s(15), end, mid + s(15)), &v, None, act),
            }
            y = card.bottom + s(8);
        }
        y
    }

    fn change(&mut self, f: impl FnOnce(&mut Store)) {
        f(&mut self.sh.store());
        self.sh.tell(Msg::Changed);
        gui::redraw(self.hwnd);
    }
    fn prefs(&mut self, key: &str, f: impl FnOnce(&mut Prefs)) {
        self.change(|s| f(s.prefs.entry(key.to_string()).or_default()));
    }
    /// What the field has now is the device's name; empty: its own.
    fn rename_done(&mut self) {
        if let Some((key, name)) = self.edit.take() {
            let name = name.trim().to_string();
            self.change(|s| {
                let own = s.seen.iter().any(|d| d.status.key == key && d.status.name == name);
                s.prefs.entry(key).or_default().name = if own { String::new() } else { name };
            });
        }
    }
    fn menu(&self, x: i32, y: i32, items: Vec<(String, bool)>) -> Option<usize> {
        gui::menu(self.hwnd, x, y, &items)
    }
    fn act(&mut self, a: Act, x: i32, y: i32) {
        let st = self.sh.store().clone();
        match a {
            Act::Tab(t) => {
                self.tab = t;
                self.scroll = 0;
                gui::redraw(self.hwnd);
            }
            Act::Add => {
                let (list, items) = devices_menu(&st, None);
                if let Some(i) = self.menu(x, y, items) {
                    self.change(|s| s.add_icon(list.get(i).map_or("", |k| k)));
                }
            }
            Act::Icon(n, f) => self.icon_act(&st, n, f, x, y),
            Act::Rename(key) => {
                let name = st.seen.iter().find(|d| d.status.key == key).map(|d| st.name(&d.status)).unwrap_or_default();
                self.edit = Some((key, name));
                gui::redraw(self.hwnd);
            }
            Act::Kind(key) => {
                let Some(d) = st.seen.iter().find(|d| d.status.key == key) else { return };
                let now = st.kind(&d.status);
                if let Some(i) = self.menu(x, y, KINDS.iter().map(|k| (store::kind_name(k.0).to_string(), k.0 == now)).collect()) {
                    let own = KINDS[i].0 == d.status.kind;
                    self.prefs(&key, |p| p.kind = (!own).then_some(KINDS[i].0));
                }
            }
            Act::Warn(key) => {
                let now = st.prefs(&key).warn;
                let levels = [None, Some(0), Some(5), Some(10), Some(15), Some(20), Some(25), Some(30), Some(35), Some(40)];
                let name = |w: Option<u8>| w.map_or(tr!("Like the others").to_string(), warn_name);
                if let Some(i) = self.menu(x, y, levels.iter().map(|w| (name(*w), *w == now)).collect()) {
                    self.prefs(&key, |p| p.warn = levels[i]);
                }
            }
            Act::Hide(key) => self.prefs(&key, |p| p.hidden = !p.hidden),
            Act::Minutes => {
                let list = [1u32, 2, 5, 10, 15, 30, 60];
                if let Some(i) = self.menu(x, y, list.iter().map(|m| (tn!(*m as i64, "Every minute", "Every {0} minutes", m), *m == st.general.minutes)).collect()) {
                    self.change(|s| s.general.minutes = list[i]);
                    self.sh.read_now(Ask::Now);
                }
            }
            Act::DefaultWarn => {
                let list = [0u8, 5, 10, 15, 20, 25, 30, 35, 40];
                if let Some(i) = self.menu(x, y, list.iter().map(|w| (warn_name(*w), *w == st.general.warn)).collect()) {
                    self.change(|s| s.general.warn = list[i]);
                }
            }
            Act::Tiers => self.change(|s| s.general.tiers = !s.general.tiers),
            Act::Full => self.change(|s| s.general.full = !s.general.full),
            Act::KeepLevel => self.change(|s| s.general.keep_level = !s.general.keep_level),
            Act::Rough => {
                let now = st.general.rough_number;
                if let Some(i) = self.menu(x, y, [false, true].iter().map(|n| (rough_name(*n).to_string(), *n == now)).collect()) {
                    self.change(|s| s.general.rough_number = i == 1);
                }
            }
            Act::G435 => self.change(|s| s.general.g435 = !s.general.g435),
            Act::Read => self.sh.read_now(Ask::Now),
            Act::Thumb => {}
        }
    }
    fn icon_act(&mut self, st: &Store, n: usize, f: Field, x: i32, y: i32) {
        let Some(icon) = st.icons.get(n) else { return };
        // (the list may have changed while a menu was open)
        let id = icon.id.clone();
        let set = move |s: &mut Store, f: &dyn Fn(&mut Icon)| {
            if let Some(i) = s.icons.iter_mut().find(|i| i.id == id) {
                f(i);
            }
        };
        match f {
            Field::Device => {
                let (list, items) = devices_menu(st, Some(&icon.device));
                if let Some(i) = self.menu(x, y, items) {
                    self.change(|s| {
                        set(s, &|k| {
                            k.device = list[i].clone();
                            // not with all of them, nor the same one twice
                            if k.device.is_empty() || k.device == k.second {
                                k.second.clear();
                            }
                        })
                    });
                }
            }
            Field::Second => {
                let mut keys = vec![String::new()];
                let mut items = vec![(tr!("No second battery").to_string(), icon.second.is_empty())];
                for d in st.shown().into_iter().filter(|d| d.status.key != icon.device) {
                    keys.push(d.status.key.clone());
                    items.push((st.name(&d.status), d.status.key == icon.second));
                }
                if let Some(i) = self.menu(x, y, items) {
                    self.change(|s| {
                        set(s, &|k| {
                            k.second = keys[i].clone();
                            // the other styles have no battery to put it under
                            if !k.second.is_empty() && !k.has_battery() {
                                k.style = "inside".into();
                            }
                        })
                    });
                }
            }
            Field::Style => {
                if let Some(i) = self.menu(x, y, STYLES.iter().map(|k| (style_name(k).to_string(), *k == icon.style)).collect()) {
                    self.change(|s| {
                        set(s, &|k| {
                            k.style = STYLES[i].into();
                            if !k.has_battery() {
                                k.second.clear();
                            }
                        })
                    });
                }
            }
            Field::Upright => {
                if let Some(i) = self.menu(x, y, [false, true].map(|up| (upright_name(up).to_string(), up == icon.upright)).to_vec()) {
                    self.change(|s| set(s, &|k| k.upright = i == 1));
                }
            }
            Field::Color | Field::GlyphColor => {
                let now = if f == Field::Color { &icon.color } else { &icon.glyph_color };
                let own = now.starts_with('#') && !COLORS.contains(&now.as_str());
                let items = COLORS.iter().map(|c| (if c.is_empty() { String::new() } else { color_name(c) }, c == now || own && *c == "pick")).collect();
                let Some(i) = self.menu(x, y, items) else { return };
                let c = if COLORS[i] == "pick" {
                    let Some(c) = pick_color(self.hwnd, colorref(now).unwrap_or(rgb(34, 197, 94))) else { return };
                    format!("#{:02X}{:02X}{:02X}", c & 0xFF, c >> 8 & 0xFF, c >> 16 & 0xFF)
                } else {
                    COLORS[i].to_string()
                };
                self.change(|s| set(s, &|k| *(if f == Field::Color { &mut k.color } else { &mut k.glyph_color }) = c.clone()));
            }
            Field::Number => self.change(|s| set(s, &|k| k.number = !k.number)),
            Field::HideOff => self.change(|s| set(s, &|k| k.hide_off = !k.hide_off)),
            Field::Left => self.change(|s| set(s, &|k| k.left = !k.left)),
            // the menu comes back after each display, to choose several
            Field::Displays => loop {
                let Some(now) = self.sh.store().icons.iter().find(|i| i.id == icon.id).map(|i| i.displays.clone()) else { return };
                let mut ids = vec![String::new(), String::new()];
                let mut items = vec![(tr!("All displays").to_string(), now.is_empty()), (String::new(), false)];
                for d in &self.displays {
                    ids.push(d.id.clone());
                    items.push((display_name(d), now.contains(&d.id)));
                }
                for id in now.iter().filter(|id| !self.displays.iter().any(|d| d.id == **id)) {
                    ids.push(id.clone());
                    items.push((tr!("A display that isn't connected").to_string(), true));
                }
                let Some(i) = self.menu(x, y, items) else { return };
                let id = ids[i].clone();
                self.change(|s| {
                    set(s, &|k| match k.displays.iter().position(|d| *d == id) {
                        _ if id.is_empty() => k.displays.clear(),
                        Some(at) => _ = k.displays.remove(at),
                        None => k.displays.push(id.clone()),
                    })
                });
                if i == 0 {
                    return;
                }
            },
            Field::Up => self.change(|s| s.icons.swap(n - 1, n)),
            Field::Down => self.change(|s| s.icons.swap(n, n + 1)),
            Field::Remove => self.change(|s| _ = s.icons.remove(n)),
        }
    }
    fn scroll_to(&mut self, y: i32) {
        self.scroll = y.clamp(0, (self.height.0 - self.height.1).max(0));
        gui::redraw(self.hwnd);
    }
}

/// The keys (empty: all of them) and what the menu says.
fn devices_menu(st: &Store, now: Option<&str>) -> (Vec<String>, Vec<(String, bool)>) {
    let mut keys = vec![String::new()];
    let mut items = vec![(tr!("All devices").to_string(), now == Some(""))];
    for d in st.shown() {
        keys.push(d.status.key.clone());
        items.push((st.name(&d.status), now == Some(d.status.key.as_str())));
    }
    (keys, items)
}
/// Windows' own dialog.
fn pick_color(hwnd: HWND, now: u32) -> Option<u32> {
    type Choose = unsafe extern "system" fn(*mut CHOOSECOLORW) -> i32;
    let mut custom = [0xFFFFFFu32; 16];
    unsafe {
        let m = LoadLibraryW(wz("comdlg32.dll").as_ptr());
        let f = if m == 0 { std::ptr::null() } else { GetProcAddress(m, c"ChooseColorW".as_ptr().cast()) };
        if f.is_null() {
            return None;
        }
        let f: Choose = std::mem::transmute(f);
        // CC_RGBINIT, CC_FULLOPEN, CC_ANYCOLOR
        let mut c = CHOOSECOLORW { size: std::mem::size_of::<CHOOSECOLORW>() as u32, owner: hwnd, inst: 0, result: now, custom: custom.as_mut_ptr(), flags: 0x103, data: 0, hook: 0, template: std::ptr::null() };
        (f(&mut c) != 0).then_some(c.result)
    }
}

impl App for Win {
    fn look(&mut self) -> &mut Look {
        &mut self.look
    }
    fn min_size(&self) -> (i32, i32) {
        (720, 420)
    }
    fn created(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        WINDOW.store(hwnd, SeqCst);
        unsafe { SetForegroundWindow(hwnd) };
    }
    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        if self.hwnd != 0 {
            accent(&mut self.look.t);
        }
        let st = self.sh.store().clone();
        let dpi = self.look.dpi;
        let s = |v: i32| v * dpi / 96;
        self.hits.clear();
        fill(dc, &RECT::new(0, 0, w, h), self.look.t.bg);
        let (left, right, top) = (s(20), w - s(20), s(60));
        let mut x = left;
        for (t, label) in [(Tab::Icons, tr!("Icons")), (Tab::Devices, tr!("Devices")), (Tab::General, tr!("General"))] {
            let on = self.tab == t;
            let font = self.look.font(15, if on { 600 } else { 400 });
            let r = RECT::new(x, s(12), x + text_width(dc, label, font) + s(24), s(46));
            if self.hot == Some(Act::Tab(t)) {
                round_rect(dc, &r, s(5), self.look.t.hover);
            }
            text(dc, &r, label, font, if on { self.look.t.text } else { self.look.t.muted }, gui::DT_CENTER | gui::DT_VCENTER | gui::DT_SINGLELINE);
            if on {
                fill(dc, &RECT::new(r.left + s(12), r.bottom - s(3), r.right - s(12), r.bottom), self.look.t.accent);
            }
            self.hits.push((r, Act::Tab(t)));
            x = r.right + s(4);
        }
        let label = tr!("Read again");
        let bw = self.wide(dc, label);
        self.button(dc, RECT::new(right - bw, s(14), right, s(44)), label, Act::Read, false);
        let fixed = self.hits.len();

        let saved = unsafe { SaveDC(dc) };
        unsafe { IntersectClipRect(dc, 0, top, w, h) };
        let y = top + s(4) - self.scroll;
        let end = match self.tab {
            Tab::Icons => self.paint_icons(dc, &st, left, right, y),
            Tab::Devices => self.paint_devices(dc, &st, left, right, y),
            Tab::General => self.paint_general(dc, &st, left, right, y),
        };
        unsafe { RestoreDC(dc, saved) };
        // what is under the tabs can't be clicked
        for r in self.hits[fixed..].iter_mut() {
            r.0.top = r.0.top.max(top);
        }
        self.height = (end + self.scroll - top + s(16), h - top);
        let (all, seen) = self.height;
        if all > seen {
            let t = (seen * seen / all).max(s(30));
            let y = top + (seen - t) * self.scroll.min(all - seen) / (all - seen);
            let r = RECT::new(w - s(10), y, w - s(4), y + t);
            round_rect(dc, &r, s(3), self.look.t.muted);
            self.hits.push((RECT::new(w - s(14), y, w, y + t), Act::Thumb));
        }
        if self.scroll > (all - seen).max(0) {
            // the list became shorter
            self.scroll = (all - seen).max(0);
            gui::redraw(self.hwnd);
        }
    }
    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let (x, y) = gui::mouse(lp);
        match msg {
            WM_NEWS => gui::redraw(hwnd),
            WM_DISPLAYCHANGE => {
                self.displays = displays::list();
                gui::redraw(hwnd);
                return None;
            }
            WM_FRONT => unsafe {
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, 9);
                }
                SetForegroundWindow(hwnd);
            },
            gui::WM_MOUSEMOVE => {
                if let Some((from, scroll)) = self.drag {
                    let (all, seen) = self.height;
                    let t = (seen * seen / all.max(1)).max(self.look.sc(30));
                    self.scroll_to(scroll + (y - from) * (all - seen) / (seen - t).max(1));
                    return Some(0);
                }
                gui::track_leave(hwnd);
                let hot = self.hits.iter().rev().find(|h| h.0.contains(x, y)).map(|h| h.1.clone());
                if hot != self.hot {
                    self.hot = hot;
                    gui::redraw(hwnd);
                }
            }
            gui::WM_MOUSELEAVE => {
                self.hot = None;
                gui::redraw(hwnd);
            }
            gui::WM_LBUTTONDOWN => {
                let hit = self.hits.iter().rev().find(|h| h.0.contains(x, y)).cloned();
                if !matches!((&hit, &self.edit), (Some((_, Act::Rename(k))), Some(e)) if *k == e.0) {
                    self.rename_done();
                }
                if matches!(hit, Some((_, Act::Thumb))) {
                    self.drag = Some((y, self.scroll));
                    gui::capture_mouse(hwnd, true);
                }
            }
            gui::WM_LBUTTONUP => {
                if self.drag.take().is_some() {
                    gui::capture_mouse(hwnd, false);
                    return Some(0);
                }
                if let Some((r, a)) = self.hits.iter().rev().find(|h| h.0.contains(x, y)).cloned() {
                    if self.edit.is_none() {
                        self.act(a, r.left, r.bottom);
                    }
                }
            }
            gui::WM_MOUSEWHEEL => {
                let turn = (wp >> 16) as u16 as i16 as i32;
                self.scroll_to(self.scroll - turn * self.look.sc(80) / 120);
            }
            gui::WM_CHAR => {
                let Some(e) = &mut self.edit else {
                    if wp == 27 {
                        unsafe { DestroyWindow(hwnd) };
                    }
                    return Some(0);
                };
                match char::from_u32(wp as u32) {
                    Some('\r') => self.rename_done(),
                    Some('\u{1b}') => self.edit = None,
                    Some('\u{8}') => _ = e.1.pop(),
                    Some(c) if !c.is_control() && e.1.chars().count() < 60 => e.1.push(c),
                    _ => {}
                }
                gui::redraw(hwnd);
            }
            _ => return None,
        }
        Some(0)
    }
}

// ---- pictures of it, without showing it --------------------------------------------------------

#[repr(C)]
struct Header {
    size: u32,
    w: i32,
    h: i32,
    planes: u16,
    bits: u16,
    rest: [u32; 6],
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateCompatibleDC(dc: HDC) -> HDC;
    fn CreateDIBSection(dc: HDC, info: *const Header, usage: u32, bits: *mut *mut c_void, section: isize, offset: u32) -> isize;
    fn SelectObject(dc: HDC, o: isize) -> isize;
    fn DeleteObject(o: isize) -> i32;
    fn DeleteDC(dc: HDC) -> i32;
}
/// `--shot <folder>`: every page, light and dark, as .bmp files, with whatever is in `sh`.
pub fn shot(sh: Arc<Shared>, dir: &std::path::Path) {
    let (w, h) = (860, 660);
    for (theme, t) in [("light", gui::LIGHT), ("dark", gui::DARK)] {
        for (name, tab) in [("icons", Tab::Icons), ("devices", Tab::Devices), ("general", Tab::General)] {
            let mut win = Win::new(sh.clone());
            win.look.set_dpi(96);
            win.look.t = t;
            win.tab = tab;
            win.displays = ["DELL U2720Q", "LG ULTRAGEAR", ""].iter().enumerate().map(|(i, n)| Display { id: format!("sample{i}"), number: i + 1, name: n.to_string() }).collect();
            let header = Header { size: 40, w, h: -h, planes: 1, bits: 32, rest: [0; 6] };
            let mut bits = std::ptr::null_mut();
            unsafe {
                let dc = CreateCompatibleDC(0);
                let bmp = CreateDIBSection(dc, &header, 0, &mut bits, 0, 0);
                if bmp == 0 || bits.is_null() {
                    return;
                }
                let old = SelectObject(dc, bmp);
                win.paint(dc, w, h);
                let n = (w * h * 4) as usize;
                let mut file = b"BM".to_vec();
                file.extend_from_slice(&(54 + n as u32).to_le_bytes());
                file.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0]);
                file.extend_from_slice(std::slice::from_raw_parts((&header as *const Header).cast(), 40));
                file.extend_from_slice(std::slice::from_raw_parts(bits.cast(), n));
                let _ = std::fs::write(dir.join(format!("{name}-{theme}.bmp")), file);
                SelectObject(dc, old);
                DeleteObject(bmp);
                DeleteDC(dc);
            }
        }
    }
}
