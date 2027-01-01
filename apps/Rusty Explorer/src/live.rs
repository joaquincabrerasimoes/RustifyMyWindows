//! Live notifications: small cards that stay on the screen while something is going on (a transfer, a
//! timer, a recording) and change with it, until it ends or the user dismisses them.
//!
//! They come from three places, as the same JSON (docs/live-notifications.md):
//! - plugins, with `live.show` and `live.end` (plugins/mod.rs),
//! - other programs, with WM_COPYDATA to the shell's IPC window (`COPYDATA_LIVE`) or `--live <json>`,
//! - Rusty Explorer itself (`own_tick`): transfers and focus sessions.
//!
//! The cards are windows of the thread of the taskbar. They pile up at the place chosen in the settings
//! (`live_at`); one that the user drags (floating.rs) stays where it was left, and the next one of its
//! kind comes there too. What is in a card never goes to the log: it may be private.
use crate::floating::{self, Float, Spot};
use crate::gfx::{self, g, sc, Fonts};
use crate::json::Json;
use crate::panelview::bg_color;
use crate::pics::Pic;
use crate::popmenu::{self, Icon, PItem};
use crate::sys::*;
use crate::util::*;
use crate::{app, config, taskbar};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// To the taskbar's window. wparam 0: a `News` in lparam; 1: put the cards in their places.
pub const WM_APP_LIVE: u32 = WM_APP + 914;
/// To a card: its place (a RECT) and the DPI of it.
const WM_GO: u32 = WM_APP + 1;

pub const PLACES: [&str; 8] = ["Top left", "Top", "Top right", "Left", "Right", "Bottom left", "Bottom", "Bottom right"];
pub const TOP_RIGHT: u8 = 2;
const BOTTOM_RIGHT: u8 = 7;

/// Our own ones, as senders that can be turned off.
pub const TRANSFERS: &str = "own:transfers";
pub const FOCUS: &str = "own:focus";

const CLASS: &str = "BS_Live";
const W: i32 = 344;
const GAP: i32 = 8;
const T_BUSY: usize = 1;
/// Of all, and of one sender.
const MOST: usize = 24;
const MOST_OF_ONE: usize = 8;
/// A countdown that nobody ends goes away this long after 0.
const AFTER_ZERO: u64 = 5 * 10_000_000;
/// A message from another program.
const MOST_BYTES: usize = 1 << 20;

#[derive(Clone, Copy, PartialEq)]
pub enum Progress {
    At(f32),
    /// Going on, nobody knows for how long.
    Busy,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Clock {
    /// FILETIME.
    Until(u64),
    Since(u64),
}
/// Who hears what the user does with a card.
#[derive(Clone, PartialEq)]
pub enum Reply {
    None,
    Own,
    Plugin(String),
    Window(HWND),
}
impl Reply {
    /// The program or plugin isn't running any more.
    fn gone(&self) -> bool {
        match self {
            Reply::Window(h) => unsafe { IsWindow(*h) == 0 },
            Reply::Plugin(id) => crate::plugins::running(id).is_none(),
            _ => false,
        }
    }
}

#[derive(Clone)]
pub struct Live {
    /// Who shows it: for turning it off, and so that nobody changes a card of somebody else.
    pub source: String,
    /// Its name.
    pub who: String,
    pub id: String,
    /// Cards of a kind share the place the user gave one of them.
    pub kind: String,
    pub title: String,
    pub text: String,
    /// Large, at the right.
    pub value: String,
    /// Instead of `value`, counted by us.
    pub clock: Option<Clock>,
    pub glyph: Option<char>,
    pub picture: Option<Pic>,
    pub round: bool,
    pub color: Option<COLORREF>,
    pub progress: Option<Progress>,
    /// Id and text.
    pub buttons: Vec<(String, String)>,
    /// A web address a click opens, instead of telling the sender.
    pub open: String,
    pub ends: Option<Instant>,
    pub reply: Reply,
}
impl Live {
    fn own(source: &str, who: &str, id: &str, title: &str) -> Live {
        Live {
            source: source.into(),
            who: who.into(),
            id: id.into(),
            kind: String::new(),
            title: title.into(),
            text: String::new(),
            value: String::new(),
            clock: None,
            glyph: None,
            picture: None,
            round: false,
            color: None,
            progress: None,
            buttons: vec![],
            open: String::new(),
            ends: None,
            reply: Reply::Own,
        }
    }
    fn value_text(&self) -> String {
        let now = now_filetime();
        let secs = match self.clock {
            None => return self.value.clone(),
            // (rounded up: a timer of a minute starts at 1:00)
            Some(Clock::Until(t)) => (t.saturating_sub(now) + 9_999_999) / 10_000_000,
            Some(Clock::Since(t)) => now.saturating_sub(t) / 10_000_000,
        };
        let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
        if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
    }
    fn is(&self, key: &(String, String)) -> bool {
        self.source == key.0 && self.id == key.1
    }
    fn over(&self) -> bool {
        self.ends.is_some_and(|t| t <= Instant::now())
            || matches!(self.clock, Some(Clock::Until(t)) if t + AFTER_ZERO < now_filetime())
            || self.reply.gone()
    }
}

/// What a sender wrote. Reads its picture: not on a UI thread.
fn read(j: &Json, source: String, who: String, reply: Reply) -> Option<Live> {
    let text = |j: &Json, k: &str, most: usize| j.str(k).unwrap_or("").chars().map(|c| if c.is_control() { ' ' } else { c }).take(most).collect::<String>();
    let title = text(j, "title", 200);
    if title.trim().is_empty() {
        return None;
    }
    let secs = |k: &str| j.num(k).filter(|v| v.is_finite() && *v >= 0.0).map(|v| (v.min(8.64e6) * 1e7) as u64);
    let now = now_filetime();
    let id = text(j, "id", 100);
    Some(Live {
        source,
        who,
        kind: Some(text(j, "kind", 100)).filter(|k| !k.is_empty()).unwrap_or_else(|| id.clone()),
        id,
        title,
        text: text(j, "text", 300),
        value: text(j, "value", 16),
        clock: secs("until").map(|v| Clock::Until(now + v)).or_else(|| secs("since").map(|v| Clock::Since(now.saturating_sub(v)))),
        glyph: j.str("glyph").and_then(|v| u32::from_str_radix(v, 16).ok()).and_then(char::from_u32),
        picture: j.str("picture").and_then(Pic::read),
        round: j.bool("round"),
        color: j.str("color").and_then(|c| u32::from_str_radix(c.strip_prefix('#')?, 16).ok()).map(|c| gfx::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)),
        progress: if j.bool("busy") { Some(Progress::Busy) } else { j.num("progress").filter(|p| p.is_finite()).map(|p| Progress::At(p.clamp(0.0, 1.0) as f32)) },
        buttons: j.at("buttons").arr().iter().take(3).map(|b| (text(b, "id", 100), text(b, "label", 40))).filter(|b| !b.1.is_empty()).collect(),
        open: j.str("open").filter(|u| u.len() < 2000 && (u.starts_with("https://") || u.starts_with("http://"))).unwrap_or("").to_string(),
        ends: j.num("minutes").filter(|m| m.is_finite() && *m > 0.0).map(|m| Instant::now() + Duration::from_secs_f64(m.min(100_000.0) * 60.0)),
        reply,
    })
}

// ------------------------------------------------------------------ from the senders

pub enum News {
    Show(Live),
    /// Sender and id.
    End(String, String),
}
enum Ask {
    Show { source: String, who: String, reply: Reply, j: Json },
    End { source: String, id: String },
}

fn post(n: News) {
    let h = app::shell_hwnd();
    if h != 0 {
        post_box(h, WM_APP_LIVE, 0, n);
    }
}
/// One thread reads them, in order: pictures take a moment.
fn queue(a: Ask) {
    static TX: Mutex<Option<Sender<Ask>>> = Mutex::new(None);
    let mut tx = TX.lock().unwrap_or_else(|e| e.into_inner());
    let tx = tx.get_or_insert_with(|| {
        let (tx, rx) = channel::<Ask>();
        std::thread::Builder::new()
            .name("live".into())
            .spawn(move || {
                while let Ok(a) = rx.recv() {
                    match a {
                        Ask::Show { source, who, reply, j } => {
                            if let Some(l) = read(&j, source, who, reply) {
                                post(News::Show(l));
                            }
                        }
                        Ask::End { source, id } => post(News::End(source, id)),
                    }
                }
            })
            .ok();
        tx
    });
    let _ = tx.send(a);
}

/// `live.show` and `live.end` of a plugin.
pub fn from_plugin(id: &str, name: &str, method: &str, p: &Json) -> Result<Json, String> {
    let source = format!("plugin:{0}", id);
    if method == "live.end" {
        queue(Ask::End { source, id: p.str("id").unwrap_or("").to_string() });
        return Ok(Json::Null);
    }
    if p.str("title").is_none_or(|t| t.trim().is_empty()) {
        return Err(tr!("title missing").into());
    }
    queue(Ask::Show { source, who: name.to_string(), reply: Reply::Plugin(id.to_string()), j: p.clone() });
    Ok(Json::Null)
}
/// COPYDATA_LIVE: `{"show": {...}}` or `{"end": "id"}` from the window `from` (0: a command line).
/// True: it was understood.
pub fn from_program(from: HWND, text: &str) -> bool {
    if text.len() > MOST_BYTES {
        return false;
    }
    let Ok(j) = crate::json::parse(text.trim_start_matches('\u{feff}').trim()) else { return false };
    let show = j.at("show");
    let named = |j: &Json| j.str("app").map(|a| a.chars().take(60).collect::<String>()).filter(|a| !a.trim().is_empty());
    let path = if from != 0 && unsafe { IsWindow(from) } != 0 { process_path(window_pid(from)) } else { None };
    let (source, who, reply) = match path {
        Some(p) => {
            let name = named(show).unwrap_or_else(|| split_ext(file_name(&p)).0.to_string());
            (format!("app:{0}", crate::notify::id_of_path(&p)), name, Reply::Window(from))
        }
        None => {
            let name = named(show).or_else(|| named(&j)).unwrap_or_else(|| tr!("Command line").into());
            (format!("cli:{0}", name), name, Reply::None)
        }
    };
    // (these are lines of the settings)
    let source = source.replace('|', " ");
    if let Some(id) = j.str("end") {
        queue(Ask::End { source, id: id.to_string() });
        return true;
    }
    if show.str("title").is_none_or(|t| t.trim().is_empty()) {
        return false;
    }
    let mut show = show.clone();
    // (nobody will notice that a script has ended)
    if reply == Reply::None && show.num("minutes").is_none() {
        show.set("minutes", 480f64.into());
    }
    queue(Ask::Show { source, who, reply, j: show });
    true
}
/// `--live <json or file>`: hand it to the shell that is running. True: it took it.
pub fn from_command_line(arg: &str) -> bool {
    let text = if arg.trim_start().starts_with('{') { arg.to_string() } else { std::fs::read_to_string(arg).unwrap_or_default() };
    unsafe {
        let ipc = FindWindowW(wz(crate::notify::IPC_CLASS).as_ptr(), wz("Rusty Explorer Shell").as_ptr());
        ipc != 0 && !text.is_empty() && send_text(ipc, 0, crate::notify::COPYDATA_LIVE, &text)
    }
}
unsafe fn send_text(to: HWND, from: HWND, tag: usize, text: &str) -> bool {
    let data = wz(text);
    let cds = crate::notify::COPYDATA_STRUCT_NEW(tag, &data);
    let mut r = 0usize;
    SendMessageTimeoutW(to, WM_COPYDATA, from as WPARAM, &cds as *const COPYDATASTRUCT as isize, SMTO_ABORTIFHUNG, 2000, &mut r) != 0 && r != 0
}

// ------------------------------------------------------------------ the cards (thread of the taskbar)

struct Card {
    live: Live,
    hwnd: HWND,
    /// Where the user put it.
    spot: Option<Spot>,
    /// In the user's hand.
    lifted: bool,
}
thread_local! {
    static CARDS: RefCell<Vec<Card>> = const { RefCell::new(vec![]) };
    /// Dismissed, and still going on.
    static DISMISSED: RefCell<Vec<((String, String), Reply)>> = const { RefCell::new(vec![]) };
    static FONTS: RefCell<Vec<Rc<Fonts>>> = const { RefCell::new(vec![]) };
    /// How much of the edge the pile takes.
    static PILE: Cell<i32> = const { Cell::new(0) };
    /// Our own ones that are shown.
    static OWN: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(vec![]) };
}

fn fonts(dpi: u32) -> Rc<Fonts> {
    FONTS.with(|f| {
        let mut f = f.borrow_mut();
        if let Some(x) = f.iter().find(|x| x.dpi == dpi) {
            return x.clone();
        }
        let x = Rc::new(Fonts::new(dpi));
        f.push(x.clone());
        x
    })
}
fn allowed(c: &config::Config, source: &str) -> bool {
    c.live && !c.live_off.iter().any(|s| s == source)
}
/// "place|sender|kind"
fn read_place(l: &str) -> Option<(Spot, &str, &str)> {
    let mut p = l.splitn(3, '|');
    Some((Spot::parse(p.next()?)?, p.next()?, p.next()?))
}
fn place_of(l: &Live) -> Option<Spot> {
    config::get().live_places.iter().filter_map(|x| read_place(x)).find(|(_, s, k)| *s == l.source && *k == l.kind).map(|x| x.0)
}
fn save_place(source: &str, kind: &str, spot: Option<&Spot>) {
    config::update(|c| {
        c.live_places.retain(|x| read_place(x).is_some_and(|(_, s, k)| (s, k) != (source, kind)));
        if let Some(s) = spot {
            c.live_places.push(format!("{}|{source}|{kind}", s.text()));
            if c.live_places.len() > 40 {
                c.live_places.remove(0);
            }
        }
    });
}
fn relayout() {
    unsafe { PostMessageW(app::shell_hwnd(), WM_APP_LIVE, 1, 0) };
}

/// WM_APP_LIVE.
pub fn incoming(n: News) {
    match n {
        News::Show(l) => {
            let key = (l.source.clone(), l.id.clone());
            if DISMISSED.with(|d| d.borrow().iter().any(|x| x.0 == key)) || !allowed(&config::get(), &l.source) {
                return;
            }
            let known = CARDS.with(|c| {
                let mut c = c.borrow_mut();
                let x = c.iter_mut().find(|x| x.live.is(&key))?;
                x.live = l.clone();
                Some(x.hwnd)
            });
            if let Some(h) = known {
                invalidate(h);
                layout();
                return;
            }
            let (all, of_it) = CARDS.with(|c| (c.borrow().len(), c.borrow().iter().filter(|x| x.live.source == l.source).count()));
            if all >= MOST || of_it >= MOST_OF_ONE {
                debug!("live: too many cards, one of {} isn't shown", l.source);
                return;
            }
            // (one card in each place)
            let taken = CARDS.with(|c| c.borrow().iter().any(|x| x.spot.is_some() && x.live.source == l.source && x.live.kind == l.kind));
            let spot = if taken { None } else { place_of(&l) };
            static REG: std::sync::Once = std::sync::Once::new();
            REG.call_once(|| register_class::<Wind>(CLASS, 0, IDC_ARROW));
            let f = fonts(96);
            let w = Wind { key, hwnd: 0, fonts: f, bb: Default::default(), float: Float::default(), shown: false, dragged: false, hot: None, pressed: None, parts: vec![], began: Instant::now() };
            let hwnd = create_window(w, CLASS, tr!("Live notification"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, 0, 0, 1, 1, 0);
            if hwnd == 0 {
                return;
            }
            CARDS.with(|c| c.borrow_mut().push(Card { live: l, hwnd, spot, lifted: false }));
            layout();
        }
        News::End(source, id) => {
            let key = (source, id);
            DISMISSED.with(|d| d.borrow_mut().retain(|x| x.0 != key));
            remove(|l| l.is(&key));
        }
    }
}
fn remove(which: impl Fn(&Live) -> bool) {
    let gone: Vec<HWND> = CARDS.with(|c| {
        let mut c = c.borrow_mut();
        let gone = c.iter().filter(|x| which(&x.live)).map(|x| x.hwnd).collect();
        c.retain(|x| !which(&x.live));
        gone
    });
    if gone.is_empty() {
        return;
    }
    for h in gone {
        unsafe { DestroyWindow(h) };
    }
    relayout();
}
/// WM_APP_CONFIG.
pub fn config_changed() {
    let c = config::snapshot();
    remove(|l| !allowed(&c, &l.source));
    // "Put them back" in the settings
    CARDS.with(|cards| {
        for x in cards.borrow_mut().iter_mut().filter(|x| x.spot.is_some() && !x.lifted) {
            if !c.live_places.iter().filter_map(|p| read_place(p)).any(|(_, s, k)| s == x.live.source && k == x.live.kind) {
                x.spot = None;
            }
        }
    });
    layout();
}

/// The places of a pile of cards with these heights, the oldest closest to the edge. None: no room left.
fn pile(heights: &[i32], area: &RECT, w: i32, margin: i32, gap: i32, place: u8) -> Vec<Option<RECT>> {
    let x = match place {
        0 | 3 | 5 => area.left + margin,
        1 | 6 => (area.left + area.right - w) / 2,
        _ => area.right - margin - w,
    };
    let (top, bottom) = (area.top + margin, area.bottom - margin);
    let up = place >= 5;
    let mut at = match place {
        3 | 4 => {
            let all: i32 = heights.iter().sum::<i32>() + gap * (heights.len() as i32 - 1).max(0);
            ((top + bottom - all) / 2).max(top)
        }
        _ if up => bottom,
        _ => top,
    };
    heights
        .iter()
        .map(|&h| {
            let y = if up { at - h } else { at };
            if y < top || y + h > bottom {
                return None;
            }
            at = if up { y - gap } else { y + h + gap };
            Some(gfx::rcw(x, y, w, h))
        })
        .collect()
}
/// The pile where the settings say, with cards of these heights.
fn pile_now(heights: &[i32]) -> Vec<Option<RECT>> {
    let m = taskbar::primary_monitor();
    let dpi = taskbar::monitor_dpi(m);
    let at = config::get().live_at;
    pile(heights, &taskbar::usable_area(m), sc(W, dpi), sc(floating::MARGIN, dpi), sc(GAP, dpi), at)
}

/// Every card to its place.
pub fn layout() {
    let dpi = taskbar::monitor_dpi(taskbar::primary_monitor());
    let plan: Vec<(HWND, u32, Option<RECT>)> = CARDS.with(|c| {
        let c = c.borrow();
        let piled: Vec<&Card> = c.iter().filter(|x| x.spot.is_none() && !x.lifted).collect();
        let heights: Vec<i32> = piled.iter().map(|x| card(0, &x.live, &fonts(dpi), &gfx::theme(), None).0).collect();
        let places = pile_now(&heights);
        PILE.with(|p| p.set(places.iter().flatten().map(|r| gfx::height(r) + sc(GAP, dpi)).sum()));
        let mut plan: Vec<_> = piled.iter().zip(places).map(|(x, r)| (x.hwnd, dpi, r)).collect();
        for x in c.iter().filter(|x| !x.lifted) {
            if let Some(s) = &x.spot {
                let dpi = taskbar::monitor_dpi(s.monitor());
                let h = card(0, &x.live, &fonts(dpi), &gfx::theme(), None).0;
                plan.push((x.hwnd, dpi, Some(s.rect(sc(W, dpi), h))));
            }
        }
        plan
    });
    for (h, dpi, r) in plan {
        match r {
            Some(r) => unsafe {
                SendMessageW(h, WM_GO, dpi as WPARAM, &r as *const RECT as LPARAM);
            },
            None => floating::show(h, false),
        }
    }
    crate::flyouts::make_room();
}
/// What the pile takes of the edge where the pop-ups of notifications are, which come after it.
pub fn room_taken(top: bool) -> i32 {
    let corner = if top { TOP_RIGHT } else { BOTTOM_RIGHT };
    let at = config::get().live_at;
    if at == corner { PILE.with(|p| p.get()) } else { 0 }
}

/// Once a second, from the taskbar.
pub fn tick() {
    own_tick();
    // (without the borrow: a plugin's state is behind a lock)
    let all: Vec<(Live, HWND)> = CARDS.with(|c| c.borrow().iter().map(|x| (x.live.clone(), x.hwnd)).collect());
    let over: Vec<(String, String)> = all.iter().filter(|x| x.0.over()).map(|x| (x.0.source.clone(), x.0.id.clone())).collect();
    if !over.is_empty() {
        remove(|l| over.iter().any(|k| l.is(k)));
    }
    for (l, h) in all {
        // (the ones that were over have no window now)
        if l.clock.is_some() && !l.over() {
            invalidate(h);
        }
    }
    // when who showed it is gone it has ended, and may come again
    DISMISSED.with(|d| {
        let mut d = d.borrow_mut();
        if !d.is_empty() {
            d.retain(|(_, r)| !r.gone());
            if d.len() > 200 {
                d.remove(0);
            }
        }
    });
}

// ------------------------------------------------------------------ our own

fn own_tick() {
    use crate::transfer;
    use std::sync::atomic::Ordering::Relaxed;
    let mut now: Vec<Live> = vec![];
    // a transfer whose window can't be seen
    if crate::transferui::out_of_sight() {
        for j in transfer::jobs() {
            if j.is_finished() || j.started.elapsed().as_millis() < 1500 {
                continue;
            }
            let mut l = Live::own(TRANSFERS, tr!("File transfers"), &j.id.to_string(), &j.title);
            l.kind = "transfer".into();
            l.glyph = Some(g::COPY);
            let (done, total, bytes) = crate::transferui::amounts(&j);
            let paused = j.paused.load(Relaxed);
            l.text = match j.phase() {
                transfer::WAITING => tr!("It needs an answer: click here").into(),
                _ if paused => tr!("Paused").into(),
                transfer::SCANNING => tr!("Looking at what there is").into(),
                _ if bytes => format!("{} of {}", fmt_size(done), fmt_size(total)),
                _ => tf!("{0} of {1} items", fmt_count(done), fmt_count(total)),
            };
            if j.phase() == transfer::RUNNING && total > 0 {
                let f = crate::transferui::fraction(&j);
                l.value = format!("{}%", (f * 100.0) as i32);
                l.progress = Some(Progress::At(f as f32));
            } else if j.phase() == transfer::SCANNING {
                l.progress = Some(Progress::Busy);
            }
            l.buttons = vec![("pause".into(), if paused { tr!("Resume") } else { tr!("Pause") }.into()), ("cancel".into(), tr!("Cancel").into())];
            now.push(l);
        }
    }
    let until = crate::quiet::focus_until();
    if until > now_filetime() {
        let mut l = Live::own(FOCUS, tr!("Focus sessions"), "focus", tr!("Focus session"));
        l.kind = "focus".into();
        l.text = tf!("Until {0}", fmt_clock_st(&filetime_to_local(until), false));
        l.clock = Some(Clock::Until(until));
        l.glyph = Some('\u{E823}');
        l.buttons = vec![("stop".into(), tr!("End now").into())];
        now.push(l);
    }
    let shown: Vec<(&'static str, String)> = now.iter().map(|l| (if l.source == FOCUS { FOCUS } else { TRANSFERS }, l.id.clone())).collect();
    let before = OWN.with(|o| std::mem::replace(&mut *o.borrow_mut(), shown.clone()));
    for (s, id) in before.into_iter().filter(|k| !shown.contains(k)) {
        incoming(News::End(s.into(), id));
    }
    for l in now {
        incoming(News::Show(l));
    }
}
fn own_event(l: &Live, event: &str, button: &str) {
    use std::sync::atomic::Ordering::Relaxed;
    if l.source == FOCUS {
        match (event, button) {
            ("button", _) => _ = std::process::Command::new(exe_path()).args(["--settings-do", "behavior", "focus-end"]).spawn(),
            ("click", _) => _ = crate::cpanel::open_uri("ms-settings:quiethours"),
            _ => {}
        }
        return;
    }
    let Some(j) = crate::transfer::jobs().into_iter().find(|j| j.id.to_string() == l.id) else { return };
    match (event, button) {
        ("click", _) => crate::transferui::show(),
        ("button", "pause") => _ = j.paused.fetch_xor(true, Relaxed),
        ("button", "cancel") => j.cancel(),
        _ => {}
    }
}

// ------------------------------------------------------------------ what the user does

/// Tell whoever shows it: "click", "button" (with its id) or "dismiss".
fn event(l: &Live, event: &'static str, button: &str) {
    if event == "click" && !l.open.is_empty() {
        shell_exec(0, &l.open, "", None, None);
        return;
    }
    let mut j = Json::obj(vec![("id", l.id.clone().into()), ("event", event.into())]);
    if event == "button" {
        j.set("button", button.into());
    }
    match &l.reply {
        Reply::None => {}
        Reply::Own => own_event(l, event, button),
        Reply::Plugin(id) => crate::plugins::panels::tell(id, "live.event", j),
        Reply::Window(h) => {
            let h = *h;
            // it may want to come to the front
            unsafe { AllowSetForegroundWindow(window_pid(h)) };
            std::thread::spawn(move || unsafe {
                send_text(h, 0, crate::notify::COPYDATA_LIVE, &j.to_string());
            });
        }
    }
}
fn dismiss(key: &(String, String)) {
    let l = CARDS.with(|c| c.borrow().iter().find(|x| x.live.is(key)).map(|x| x.live.clone()));
    let Some(l) = l else { return };
    DISMISSED.with(|d| d.borrow_mut().push((key.clone(), l.reply.clone())));
    event(&l, "dismiss", "");
    remove(|x| x.is(key));
}
/// It was dragged and is at `r` now.
fn dropped(key: &(String, String), r: &RECT) {
    let heights: Vec<i32> = CARDS.with(|c| c.borrow().iter().filter(|x| x.spot.is_none() && !x.lifted).map(|x| gfx::height(&window_rect(x.hwnd))).chain([gfx::height(r)]).collect());
    let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    // back on the pile: it is one of them again
    let back = pile_now(&heights).iter().flatten().any(|p| gfx::hit(p, cx, cy));
    let spot = if back { None } else { Some(Spot::of(r)) };
    set_spot(key, spot);
}
fn set_spot(key: &(String, String), spot: Option<Spot>) {
    let whose = CARDS.with(|c| {
        let mut c = c.borrow_mut();
        let x = c.iter_mut().find(|x| x.live.is(key))?;
        x.lifted = false;
        x.spot = spot.clone();
        Some((x.live.source.clone(), x.live.kind.clone()))
    });
    if let Some((source, kind)) = whose {
        save_place(&source, &kind, spot.as_ref());
    }
    relayout();
}

// ------------------------------------------------------------------ drawing

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Close,
    Button(usize),
}
struct Look<'a> {
    hot: Option<Part>,
    began: &'a Instant,
}

/// The height of a card, and where its buttons are. Draws it when there is a `Look` (and then `dc` is one).
fn card(dc: HDC, l: &Live, f: &Fonts, t: &gfx::Theme, look: Option<&Look>) -> (i32, Vec<(RECT, Part)>) {
    let s = |v| sc(v, f.dpi);
    let own = dc == 0;
    let dc = if own { unsafe { GetDC(0) } } else { dc };
    let mut parts = vec![];
    let w = s(W);
    let left = if l.glyph.is_some() || l.picture.is_some() { s(60) } else { s(14) };
    let close = gfx::rcw(w - s(32), s(6), s(26), s(26));
    parts.push((close, Part::Close));
    let value = l.value_text();
    let mut right = close.left - s(4);
    if !value.is_empty() {
        // (digits are as wide as each other: it doesn't move while it counts)
        right -= gfx::measure(dc, f.big, &value.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect::<String>()) + s(10);
    }
    let lines = if l.text.is_empty() {
        0
    } else {
        let room = (right - left).max(1);
        if gfx::measure(dc, f.small, &l.text) <= room { 1 } else { 2 }
    };
    let words = s(20) + lines * s(17);
    let block = words.max(s(36));
    let mut y = s(11) + block + s(11);
    if let Some(k) = look {
        let color = l.color.unwrap_or(t.accent);
        if l.glyph.is_some() || l.picture.is_some() {
            let r = gfx::rcw(s(12), s(11) + (block - s(36)) / 2, s(36), s(36));
            match (&l.picture, l.glyph) {
                (Some(p), _) => p.draw(dc, &r, l.round, None),
                (_, Some(gl)) => {
                    gfx::round_fill(dc, &r, s(8), gfx::blend(color, bg_color(t), 0.22));
                    gfx::glyph(dc, f.icon, gl, &r, if l.color.is_some() { gfx::blend(color, t.text, 0.75) } else { t.accent });
                }
                _ => {}
            }
        }
        let top = s(11) + (block - words) / 2;
        gfx::label(dc, &l.title, &gfx::rc(left, top, right, top + s(20)), t.text, f.bold);
        if lines > 0 {
            let r = gfx::rc(left, top + s(20), right, top + s(20) + lines * s(17));
            gfx::text(dc, &l.text, &r, t.dim, f.small, DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX | DT_EDITCONTROL);
        }
        if !value.is_empty() {
            gfx::text(dc, &value, &gfx::rc(right, s(11), close.left - s(4), s(11) + block), t.text, f.big, DT_SINGLELINE | DT_RIGHT | DT_VCENTER | DT_NOPREFIX);
        }
        if k.hot == Some(Part::Close) {
            gfx::round_fill(dc, &close, s(5), t.hover);
        }
        gfx::glyph(dc, f.icon_sm, g::CLOSE, &close, if k.hot == Some(Part::Close) { t.text } else { t.dim });
    }
    if let Some(p) = l.progress {
        let r = gfx::rc(s(14), y - s(2), w - s(14), y + s(2));
        if let Some(k) = look {
            let color = l.color.unwrap_or(t.accent);
            match p {
                Progress::At(v) => gfx::progress_bar(dc, &r, v as f64, t, color),
                Progress::Busy => {
                    gfx::progress_bar(dc, &r, 0.0, t, color);
                    // a piece that goes from one end to the other
                    let (all, piece) = (gfx::width(&r), s(70));
                    // (without animations it stays in the middle)
                    let part = if animations() { (k.began.elapsed().as_secs_f32() / 1.6).fract() } else { 0.5 };
                    let at = r.left - piece + ((all + piece) as f32 * part) as i32;
                    let (a, b) = (at.max(r.left), (at + piece).min(r.right));
                    if b - a >= s(4) {
                        gfx::round_fill(dc, &gfx::rc(a, r.top, b, r.bottom), s(2), color);
                    }
                }
            }
        }
        y += s(12);
    }
    if !l.buttons.is_empty() {
        let n = l.buttons.len() as i32;
        let bw = (w - s(28) - (n - 1) * s(6)) / n;
        for (i, (_, label)) in l.buttons.iter().enumerate() {
            let r = gfx::rcw(s(14) + i as i32 * (bw + s(6)), y, bw, s(28));
            if let Some(k) = look {
                gfx::round_fill(dc, &r, s(4), if k.hot == Some(Part::Button(i)) { t.hover } else { crate::panelview::card_color(t) });
                gfx::round_frame(dc, &r, s(4), t.border);
                gfx::text(dc, label, &r, t.text, f.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
            }
            parts.push((r, Part::Button(i)));
        }
        y += s(28) + s(12);
    }
    if own {
        unsafe { ReleaseDC(0, dc) };
    }
    (y, parts)
}

// ------------------------------------------------------------------ the window of a card

struct Wind {
    key: (String, String),
    hwnd: HWND,
    fonts: Rc<Fonts>,
    bb: gfx::BackBuf,
    float: Float,
    shown: bool,
    /// It was in the user's hand: where it arrives is its place.
    dragged: bool,
    hot: Option<Part>,
    pressed: Option<Part>,
    parts: Vec<(RECT, Part)>,
    began: Instant,
}
impl Wind {
    fn live(&self) -> Option<Live> {
        CARDS.with(|c| c.borrow().iter().find(|x| x.live.is(&self.key)).map(|x| x.live.clone()))
    }
    fn draw(&mut self, dc: HDC, w: i32, h: i32) {
        let t = gfx::theme();
        gfx::fill(dc, &gfx::rc(0, 0, w, h), bg_color(&t));
        if let Some(l) = self.live() {
            self.parts = card(dc, &l, &self.fonts, &t, Some(&Look { hot: self.hot, began: &self.began })).1;
        }
        gfx::round_frame(dc, &gfx::rc(0, 0, w, h), sc(8, self.fonts.dpi), t.border);
    }
    fn at(&self, lp: LPARAM) -> Option<Part> {
        self.parts.iter().find(|(r, _)| gfx::hit(r, x_of(lp), y_of(lp))).map(|(_, p)| *p)
    }
    /// WM_GO
    fn go(&mut self, r: &RECT, dpi: u32) {
        if self.float.dragging() || self.dragged {
            return;
        }
        if self.fonts.dpi != dpi {
            self.fonts = fonts(dpi);
        }
        let (w, h) = (gfx::width(r), gfx::height(r));
        let now = window_rect(self.hwnd);
        if (gfx::width(&now), gfx::height(&now)) != (w, h) {
            self.float.finish();
            let now = window_rect(self.hwnd);
            unsafe {
                SetWindowRgn(self.hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, sc(16, dpi), sc(16, dpi)), 1);
                // (what is at the bottom grows upwards)
                let y = if self.shown && now.bottom == r.bottom { r.top } else { now.top };
                SetWindowPos(self.hwnd, 0, now.left, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            invalidate(self.hwnd);
        }
        if !self.shown {
            self.shown = true;
            // it comes a little way from the nearest edge, up or down
            let a = taskbar::usable_area(unsafe { MonitorFromPoint(POINT { x: r.left, y: r.top }, MONITOR_DEFAULTTONEAREST) });
            let from = if r.top + r.bottom > a.top + a.bottom { r.top + sc(28, dpi) } else { r.top - sc(28, dpi) };
            unsafe { SetWindowPos(self.hwnd, 0, r.left, from, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
        }
        floating::show(self.hwnd, true);
        let to = self.float.target();
        if (to.x, to.y) != (r.left, r.top) {
            self.float.glide_to(r.left, r.top);
        }
        let busy = self.live().is_some_and(|l| l.progress == Some(Progress::Busy));
        unsafe {
            if busy {
                SetTimer(self.hwnd, T_BUSY, 33, std::ptr::null());
            } else {
                KillTimer(self.hwnd, T_BUSY);
            }
        }
    }
    fn let_go(&mut self) -> bool {
        let drag = self.float.release();
        self.dragged |= drag;
        drag
    }
    fn menu(&mut self) {
        let Some(l) = self.live() else { return };
        let mine = CARDS.with(|c| c.borrow().iter().any(|x| x.live.is(&self.key) && x.spot.is_some()));
        let mut items = vec![PItem::new(1, tr!("Dismiss"), Icon::Glyph(g::CLOSE))];
        if mine {
            items.push(PItem::new(2, tr!("Put back with the others"), Icon::None));
        }
        let who = l.who.replace('&', "&&");
        items.extend([PItem::sep(), PItem::new(3, &tf!("Turn off live notifications of {0}", who), Icon::None), PItem::new(4, tr!("Settings"), Icon::None)]);
        let p = cursor_pos();
        let key = self.key.clone();
        // (the card may be gone by the answer: nothing of it is used after this)
        match popmenu::track(self.hwnd, p.x, p.y, items, &mut |_| vec![], false) {
            Some(1) => dismiss(&key),
            Some(2) => set_spot(&key, None),
            Some(3) => config::update(|c| c.live_off.push(l.source.clone())),
            Some(4) => _ = crate::cpanel::open_own("Notifications"),
            _ => {}
        }
    }
}
impl Wnd for Wind {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                self.hwnd = hwnd;
                self.float.bind(hwnd);
                None
            }
            WM_GO => {
                let r = unsafe { *(lp as *const RECT) };
                self.go(&r, wp as u32);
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
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            crate::slide::WM_PICTURE => {
                let r = client_rect(hwnd);
                self.draw(wp as HDC, r.right, r.bottom);
                Some(0)
            }
            floating::WM_FRAME => {
                if self.float.frame() && std::mem::take(&mut self.dragged) {
                    dropped(&self.key, &window_rect(hwnd));
                }
                Some(0)
            }
            WM_TIMER => {
                if !self.float.moving() && unsafe { IsWindowVisible(hwnd) } != 0 {
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let mut begins = false;
                if self.float.mouse(|| begins = true) {
                    if begins {
                        // the others close the gap
                        CARDS.with(|c| c.borrow_mut().iter_mut().filter(|x| x.live.is(&self.key)).for_each(|x| x.lifted = true));
                        relayout();
                    }
                    return Some(0);
                }
                let hot = self.at(lp);
                if hot != self.hot {
                    self.hot = hot;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if self.hot.take().is_some() {
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONDOWN => {
                self.pressed = self.at(lp);
                if self.pressed.is_none() {
                    self.float.press();
                }
                unsafe { SetCapture(hwnd) };
                Some(0)
            }
            WM_LBUTTONUP => {
                let drag = self.let_go();
                let (pressed, on) = (self.pressed.take(), self.at(lp));
                let had = unsafe { GetCapture() } == hwnd;
                unsafe { ReleaseCapture() };
                if drag || !had || pressed != on {
                    return Some(0);
                }
                let Some(l) = self.live() else { return Some(0) };
                match on {
                    Some(Part::Close) => {
                        let key = self.key.clone();
                        dismiss(&key);
                    }
                    Some(Part::Button(i)) => {
                        if let Some((id, _)) = l.buttons.get(i) {
                            event(&l, "button", id);
                        }
                    }
                    None => {
                        let r = client_rect(hwnd);
                        if gfx::hit(&r, x_of(lp), y_of(lp)) {
                            event(&l, "click", "");
                        }
                    }
                }
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd {
                    self.let_go();
                    self.pressed = None;
                }
                None
            }
            WM_RBUTTONUP => {
                self.menu();
                Some(0)
            }
            WM_DESTROY => {
                self.float.finish();
                floating::forget(hwnd);
                None
            }
            _ => None,
        }
    }
}

/// `--live-shot <folder> [json]`: draws cards to PNGs, for developers.
pub fn screenshots(dir: &str, file: Option<&str>) {
    let mut list = vec![];
    if let Some(j) = file.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| crate::json::parse(t.trim_start_matches('\u{feff}').trim()).ok()) {
        let one = [j.clone()];
        for j in if j.arr().is_empty() { &one[..] } else { j.arr() } {
            list.extend(read(j.get("show").unwrap_or(j), "cli:shot".into(), tr!("Sample").into(), Reply::None));
        }
    }
    if list.is_empty() {
        let mut a = Live::own(TRANSFERS, tr!("File transfers"), "1", tr!("Copying 1,204 items to Backup"));
        (a.text, a.value, a.glyph, a.progress) = (tr!("3.1 GB of 7.4 GB").into(), "42%".into(), Some(g::COPY), Some(Progress::At(0.42)));
        a.buttons = vec![("pause".into(), tr!("Pause").into()), ("cancel".into(), tr!("Cancel").into())];
        let mut b = Live::own(FOCUS, tr!("Focus sessions"), "2", tr!("Focus session"));
        (b.text, b.glyph) = ("Until 18:30".into(), Some('\u{E823}'));
        b.clock = Some(Clock::Until(now_filetime() + 1475 * 10_000_000));
        let mut c = Live::own("cli:x", tr!("Sample"), "3", tr!("Building"));
        (c.text, c.progress, c.color) = (tr!("A longer text that needs a second line to say all it has to say about what is going on").into(), Some(Progress::Busy), Some(gfx::rgb(230, 120, 40)));
        list = vec![a, b, c];
    }
    let began = Instant::now() - Duration::from_millis(800);
    for dark in [true, false] {
        gfx::refresh_theme(Some(dark));
        let t = gfx::theme();
        for dpi in [96, 144] {
            let f = Fonts::new(dpi);
            for (i, l) in list.iter().enumerate() {
                let h = card(0, l, &f, &t, None).0;
                gfx::draw_to_png(&format!("{dir}\\live_{i}_{}_{dpi}.png", if dark { "dark" } else { "light" }), sc(W, dpi), h, |dc, r| {
                    gfx::fill(dc, &r, bg_color(&t));
                    card(dc, l, &f, &t, Some(&Look { hot: None, began: &began }));
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piles() {
        let a = gfx::rc(0, 0, 1000, 400);
        let p = pile(&[100, 100, 100, 100], &a, 300, 12, 8, TOP_RIGHT);
        assert_eq!(p[0], Some(gfx::rcw(688, 12, 300, 100)));
        assert_eq!(p[1], Some(gfx::rcw(688, 120, 300, 100)));
        assert_eq!(p[3], None);
        let p = pile(&[100, 50], &a, 300, 12, 8, BOTTOM_RIGHT);
        assert_eq!((p[0], p[1]), (Some(gfx::rcw(688, 288, 300, 100)), Some(gfx::rcw(688, 230, 300, 50))));
    }
}
