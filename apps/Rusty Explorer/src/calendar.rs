//! Calendar events: kept by Rusty Explorer itself (the "Local" calendar), and synced with
//! calendar plugins (Google Calendar, Outlook...) in both directions. Shown in the
//! clock's calendar (flyouts.rs): days with events get a dot, clicking a day lists its events.
//!
//! * Store: `%APPDATA%\RustyExplorer\calendar.txt`, one event per line (tab separated, escaped)
//!   plus `calendars.txt` (the calendars plugins offer, and their sync tokens).
//! * Times: unix seconds, UTC. All-day events hold dates (midnight UTC of the date) and cover the
//!   local days `[start, end)`.
//! * Sync (shell process only, `start_sync`): every 10 minutes and on demand. Local changes to an
//!   event of a plugin calendar are marked (new / changed / deleted) and pushed first, then the
//!   plugin's events are pulled. What the plugin answers wins after that.
//! * Reminders: a notification 10 minutes before timed events (and at 9:00 for all-day ones).
use crate::json::Json;
use crate::sys::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

pub const LOCAL: &str = "local";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Pending {
    #[default]
    None,
    New,
    Changed,
    Deleted,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Event {
    /// Ours (stable).
    pub uid: String,
    /// `local`, or `<plugin>/<calendar id>`.
    pub cal: String,
    /// The plugin's id for it (empty until pushed).
    pub remote: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub location: String,
    pub notes: String,
    pub updated: i64,
    pub pending: Pending,
    pub etag: String,
    /// Names of its tags (Outlook's categories, Google's colors).
    pub tags: Vec<String>,
    /// "#RRGGBB" of its own, or empty (its calendar's).
    pub color: String,
    /// The notes with their format, while only we have them: events of this PC, and changes not
    /// sent yet. For the others the plugin is asked (`calendar.details`).
    pub html: String,
    /// What the user changed and the plugin doesn't know yet, of "notes" and "tags": the rest is left alone.
    pub edited: Vec<String>,
    /// Attachments still to add or take away (`FileOp`).
    pub files: Vec<FileOp>,
    pub has_files: bool,
}

/// A change to the attachments of an event of a plugin.
#[derive(Clone, Debug, PartialEq)]
pub enum FileOp {
    /// Our copy of the file, its name, and its content id when it's a picture in the notes.
    Add { path: String, name: String, cid: String },
    Link { url: String, name: String },
    Remove(String),
}
impl FileOp {
    fn save(&self) -> String {
        match self {
            FileOp::Add { path, name, cid } => format!("add\u{1e}{path}\u{1e}{name}\u{1e}{cid}"),
            FileOp::Link { url, name } => format!("link\u{1e}{url}\u{1e}{name}"),
            FileOp::Remove(id) => format!("del\u{1e}{id}"),
        }
    }
    fn load(s: &str) -> Option<FileOp> {
        let f: Vec<&str> = s.split('\u{1e}').collect();
        Some(match f[..] {
            ["add", path, name, cid] => FileOp::Add { path: path.into(), name: name.into(), cid: cid.into() },
            ["link", url, name] => FileOp::Link { url: url.into(), name: name.into() },
            ["del", id] => FileOp::Remove(id.into()),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Calendar {
    pub key: String,
    pub name: String,
    /// "#RRGGBB" or empty.
    pub color: String,
    pub readonly: bool,
    pub sync_token: String,
    /// The tags its events can have, each with its color.
    pub tags: Vec<(String, String)>,
    /// One tag at most (Google's are the color of the event).
    pub one_tag: bool,
    /// The plugin answers `calendar.details`: notes with format, attachments, guests.
    pub details: bool,
    /// What can be attached.
    pub attach: Attach,
    /// Notes can have pictures.
    pub pictures: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Attach {
    #[default]
    Nothing,
    Files,
    Links,
}
fn save_tags(t: &[(String, String)]) -> String {
    t.iter().map(|(n, c)| format!("{n}\u{1e}{c}")).collect::<Vec<_>>().join("\u{1f}")
}
fn load_tags(s: &str) -> Vec<(String, String)> {
    list(s).iter().filter_map(|x| x.split_once('\u{1e}').map(|(n, c)| (n.into(), c.into()))).collect()
}
fn list(s: &str) -> Vec<String> {
    s.split('\u{1f}').filter(|x| !x.is_empty()).map(str::to_string).collect()
}
impl Calendar {
    fn local() -> Calendar {
        let tags = [("Red", "#D13438"), ("Orange", "#F7630C"), ("Yellow", "#EAA300"), ("Green", "#13A10E"), ("Teal", "#00B7C3"), ("Blue", "#3B78FF"), ("Purple", "#8764B8"), ("Pink", "#E3008C"), ("Gray", "#7A7574")];
        Calendar { key: LOCAL.into(), name: "On this PC".into(), tags: tags.map(|(n, c)| (n.into(), c.into())).to_vec(), details: true, attach: Attach::Files, pictures: true, ..Default::default() }
    }
    fn features(&self) -> String {
        [(self.one_tag, '1'), (self.details, 'd'), (self.attach == Attach::Files, 'f'), (self.attach == Attach::Links, 'l'), (self.pictures, 'p')].iter().filter(|x| x.0).map(|x| x.1).collect()
    }
    fn set_features(&mut self, f: &str) {
        self.one_tag = f.contains('1');
        self.details = f.contains('d');
        self.attach = if f.contains('f') { Attach::Files } else if f.contains('l') { Attach::Links } else { Attach::Nothing };
        self.pictures = f.contains('p');
    }
}

// ------------------------------------------------------------------ time

/// Days since 1970-01-01 of a civil date.
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `2026-12-07` (all-day) or `2026-12-07T15:00:00Z` / with an offset (`+01:00`) → unix seconds.
pub fn parse_time(s: &str) -> Option<(i64, bool)> {
    let s = s.trim();
    let num = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let day = days_from_civil(y, m, d) * 86400;
    if s.len() == 10 {
        return Some((day, true));
    }
    let (hh, mm) = (num(11, 13)?, num(14, 16)?);
    let ss = num(17, 19).unwrap_or(0);
    let mut t = day + hh * 3600 + mm * 60 + ss;
    // offset: Z, +hh:mm, -hh:mm (after optional fractional seconds)
    let tail = &s[16..];
    if let Some(i) = tail.rfind(['+', '-']).filter(|&i| i > 0 && tail.len() >= i + 6) {
        let sign = if tail.as_bytes()[i] == b'-' { -1 } else { 1 };
        let oh: i64 = tail.get(i + 1..i + 3)?.parse().ok()?;
        let om: i64 = tail.get(i + 4..i + 6)?.parse().ok()?;
        t -= sign * (oh * 3600 + om * 60);
    }
    Some((t, false))
}

pub fn fmt_time(t: i64, all_day: bool) -> String {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    if all_day {
        return format!("{y:04}-{m:02}-{d:02}");
    }
    let s = t.rem_euclid(86400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

fn st_of(y: i64, m: i64, d: i64, h: i64, mi: i64) -> SYSTEMTIME {
    SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDayOfWeek: 0, wDay: d as u16, wHour: h as u16, wMinute: mi as u16, wSecond: 0, wMilliseconds: 0 }
}

#[link(name = "kernel32")]
extern "system" {
    fn TzSpecificLocalTimeToSystemTime(tz: *const std::ffi::c_void, local: *const SYSTEMTIME, utc: *mut SYSTEMTIME) -> BOOL;
}

/// Unix seconds of a local wall-clock time (DST of that date).
pub fn local_to_unix(y: i64, m: i64, d: i64, h: i64, mi: i64) -> i64 {
    let local = st_of(y, m, d, h, mi);
    let mut utc: SYSTEMTIME = unsafe { std::mem::zeroed() };
    if unsafe { TzSpecificLocalTimeToSystemTime(std::ptr::null(), &local, &mut utc) } == 0 {
        return days_from_civil(y, m, d) * 86400 + h * 3600 + mi * 60;
    }
    days_from_civil(utc.wYear as i64, utc.wMonth as i64, utc.wDay as i64) * 86400 + utc.wHour as i64 * 3600 + utc.wMinute as i64 * 60 + utc.wSecond as i64
}

/// Local wall-clock time of unix seconds: (y, m, d, h, min).
pub fn unix_to_local(t: i64) -> (i64, i64, i64, i64, i64) {
    let (y, m, d) = civil_from_days(t.div_euclid(86400));
    let s = t.rem_euclid(86400);
    let utc = SYSTEMTIME { wSecond: (s % 60) as u16, ..st_of(y, m, d, s / 3600, s / 60 % 60) };
    let mut local: SYSTEMTIME = unsafe { std::mem::zeroed() };
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return (y, m, d, s / 3600, s / 60 % 60);
    }
    (local.wYear as i64, local.wMonth as i64, local.wDay as i64, local.wHour as i64, local.wMinute as i64)
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Local time of day in the user's format ("15:00" / "3:00 PM").
pub fn fmt_clock(t: i64) -> String {
    let (y, m, d, h, mi) = unix_to_local(t);
    let st = st_of(y, m, d, h, mi);
    let mut buf = [0u16; 64];
    let n = unsafe { GetTimeFormatEx(std::ptr::null(), 2 /*TIME_NOSECONDS*/, &st, std::ptr::null(), buf.as_mut_ptr(), 64) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        format!("{h:02}:{mi:02}")
    }
}

impl Event {
    /// Does it take place on local day (y, m, d)?
    pub fn on_day(&self, y: i64, m: i64, d: i64) -> bool {
        if self.all_day {
            let day = days_from_civil(y, m, d) * 86400;
            return self.start <= day && day < self.end.max(self.start + 86400);
        }
        let from = local_to_unix(y, m, d, 0, 0);
        let (ny, nm, nd) = civil_from_days(days_from_civil(y, m, d) + 1);
        let to = local_to_unix(ny, nm, nd, 0, 0);
        self.start < to && self.end.max(self.start + 1) > from
    }

    /// Its first and last local day, in days since 1970-01-01.
    pub fn days(&self) -> (i64, i64) {
        let day = |t: i64| {
            let (y, m, d, ..) = unix_to_local(t);
            days_from_civil(y, m, d)
        };
        if self.all_day {
            return (self.start.div_euclid(86400), (self.end.max(self.start + 86400) - 1).div_euclid(86400));
        }
        (day(self.start), day((self.end - 1).max(self.start)))
    }

    /// For plugins (docs/plugins.md "Events").
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("id", self.remote.clone().into()),
            ("title", self.title.clone().into()),
            ("start", fmt_time(self.start, self.all_day).into()),
            ("end", fmt_time(self.end, self.all_day).into()),
            ("all_day", self.all_day.into()),
            ("location", self.location.clone().into()),
            ("notes", self.notes.clone().into()),
            ("etag", self.etag.clone().into()),
            ("notes_html", self.html.clone().into()),
            ("tags", Json::Arr(self.tags.iter().map(|t| t.clone().into()).collect())),
            ("edited", Json::Arr(self.edited.iter().map(|t| t.clone().into()).collect())),
        ])
    }

    /// From a plugin; None when it lacks what we need.
    pub fn from_json(cal: &str, j: &Json) -> Option<Event> {
        let remote = j.str("id")?.to_string();
        let (start, all_day) = parse_time(j.str("start")?)?;
        let end = j.str("end").and_then(parse_time).map(|e| e.0).unwrap_or(start + if all_day { 86400 } else { 3600 });
        Some(Event {
            uid: format!("{cal}#{remote}"),
            cal: cal.to_string(),
            remote,
            title: j.str("title").unwrap_or("").to_string(),
            start,
            end: end.max(start),
            all_day: j.bool("all_day") || all_day,
            location: j.str("location").unwrap_or("").to_string(),
            notes: j.str("notes").unwrap_or("").to_string(),
            updated: j.str("updated").and_then(parse_time).map(|t| t.0).unwrap_or_else(now),
            pending: Pending::None,
            etag: j.str("etag").unwrap_or("").to_string(),
            tags: j.at("tags").arr().iter().filter_map(|t| t.as_str()).map(str::to_string).collect(),
            color: j.str("color").unwrap_or("").to_string(),
            has_files: j.bool("attachments"),
            ..Default::default()
        })
    }
}

// ------------------------------------------------------------------ store

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\t', "\\t").replace('\n', "\\n").replace('\r', "")
}
fn unesc(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some(x) => o.push(x),
                None => {}
            }
        } else {
            o.push(c);
        }
    }
    o
}

pub(crate) fn serialize(events: &[Event]) -> String {
    let mut s = String::from("# Rusty Explorer calendar: uid, calendar, remote id, title, start, end, all-day, location, notes, updated, pending, etag, tags, color, notes with format, edited, attachments to send, has attachments\n");
    for e in events {
        let p = match e.pending {
            Pending::None => "",
            Pending::New => "new",
            Pending::Changed => "changed",
            Pending::Deleted => "deleted",
        };
        let f = [esc(&e.uid), esc(&e.cal), esc(&e.remote), esc(&e.title), e.start.to_string(), e.end.to_string(), (e.all_day as u8).to_string(), esc(&e.location), esc(&e.notes), e.updated.to_string(), p.into(), esc(&e.etag),
            esc(&e.tags.join("\u{1f}")), esc(&e.color), esc(&e.html), e.edited.join("\u{1f}"), esc(&e.files.iter().map(FileOp::save).collect::<Vec<_>>().join("\u{1f}")), (e.has_files as u8).to_string()];
        s.push_str(&f.join("\t"));
        s.push('\n');
    }
    s
}

pub(crate) fn deserialize(text: &str) -> Vec<Event> {
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            if f.len() < 12 {
                return None;
            }
            Some(Event {
                uid: unesc(f[0]),
                cal: unesc(f[1]),
                remote: unesc(f[2]),
                title: unesc(f[3]),
                start: f[4].parse().ok()?,
                end: f[5].parse().ok()?,
                all_day: f[6] == "1",
                location: unesc(f[7]),
                notes: unesc(f[8]),
                updated: f[9].parse().unwrap_or(0),
                pending: match f[10] {
                    "new" => Pending::New,
                    "changed" => Pending::Changed,
                    "deleted" => Pending::Deleted,
                    _ => Pending::None,
                },
                etag: unesc(f[11]),
                // files of older versions end here
                tags: list(&more(&f, 12)),
                color: more(&f, 13),
                html: more(&f, 14),
                edited: list(&more(&f, 15)),
                files: list(&more(&f, 16)).iter().filter_map(|x| FileOp::load(x)).collect(),
                has_files: more(&f, 17) == "1",
            })
        })
        .collect()
}

fn more(f: &[&str], i: usize) -> String {
    f.get(i).map(|x| unesc(x)).unwrap_or_default()
}

fn events_path() -> String {
    format!(r"{}\calendar.txt", crate::config::config_dir())
}
fn calendars_path() -> String {
    format!(r"{}\calendars.txt", crate::config::config_dir())
}

/// The store, shared by the UI and the sync thread of this process. Another process's changes are
/// picked up when the file is newer than what we read.
struct Store {
    events: Vec<Event>,
    cals: Vec<Calendar>,
    read_at: Option<std::time::SystemTime>,
}
static STORE: Mutex<Store> = Mutex::new(Store { events: Vec::new(), cals: Vec::new(), read_at: None });

fn mtime(p: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

fn with_store<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    let mut st = STORE.lock().unwrap_or_else(|e| e.into_inner());
    let m = mtime(&events_path());
    if st.read_at.is_none() || (m.is_some() && m > st.read_at) {
        st.events = deserialize(&std::fs::read_to_string(events_path()).unwrap_or_default());
        st.cals = std::fs::read_to_string(calendars_path())
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split('\t').collect();
                (f.len() >= 5).then(|| {
                    let mut c = Calendar { key: unesc(f[0]), name: unesc(f[1]), color: unesc(f[2]), readonly: f[3] == "1", sync_token: unesc(f[4]), tags: load_tags(&more(&f, 5)), ..Default::default() };
                    c.set_features(&more(&f, 6));
                    c
                })
            })
            .collect();
        st.read_at = Some(m.unwrap_or_else(std::time::SystemTime::now));
    }
    f(&mut st)
}

fn save(st: &mut Store) {
    let _ = std::fs::create_dir_all(crate::config::config_dir());
    // the calendars first: other processes read both again when the events file changes
    let cals: String = st.cals.iter().map(|c| format!("{}\t{}\t{}\t{}\t{}\t{}\t{}\n", esc(&c.key), esc(&c.name), esc(&c.color), c.readonly as u8, esc(&c.sync_token), esc(&save_tags(&c.tags)), c.features())).collect();
    let _ = std::fs::write(calendars_path(), cals);
    let tmp = format!("{}.tmp", events_path());
    if std::fs::write(&tmp, serialize(&st.events)).is_ok() {
        let _ = std::fs::rename(&tmp, events_path());
    }
    st.read_at = mtime(&events_path());
    crate::app::broadcast(crate::plugins::WM_APP_PLUGINS, crate::plugins::what::CALENDAR, 0);
}

/// Calendars the user doesn't want to see. They are still synced, so they come back at once.
fn hidden() -> Vec<String> {
    crate::config::get().cal_hidden.clone()
}

/// Show or hide the events (and reminders) of a calendar.
pub fn show(key: &str, on: bool) {
    crate::config::update(|c| {
        c.cal_hidden.retain(|k| k != key);
        if !on {
            c.cal_hidden.push(key.to_string());
        }
    });
}

/// The calendar new events go to: the one the user chose, while it's there, can be written to and
/// is shown.
pub fn default_calendar() -> String {
    let (want, hide) = {
        let c = crate::config::get();
        (c.cal_default.clone(), c.cal_hidden.clone())
    };
    let v: Vec<String> = calendars().into_iter().filter(|c| !c.readonly && !hide.contains(&c.key)).map(|c| c.key).collect();
    if v.contains(&want) {
        want
    } else {
        v.into_iter().next().unwrap_or_else(|| LOCAL.into())
    }
}

/// Events on a local day, sorted (all-day first, then by start).
pub fn events_on(y: i64, m: i64, d: i64) -> Vec<Event> {
    let hide = hidden();
    let mut v: Vec<Event> = with_store(|st| st.events.iter().filter(|e| e.pending != Pending::Deleted && !hide.contains(&e.cal) && e.on_day(y, m, d)).cloned().collect());
    v.sort_by_key(|e| (!e.all_day, e.start, e.title.to_lowercase()));
    v
}

/// Events that touch the local days `first..=last` (days since 1970-01-01), in no order.
pub fn events_between(first: i64, last: i64) -> Vec<Event> {
    let hide = hidden();
    // a day more on each side: time zones
    let (from, to) = ((first - 1) * 86400, (last + 2) * 86400);
    let v: Vec<Event> = with_store(|st| st.events.iter().filter(|e| e.pending != Pending::Deleted && !hide.contains(&e.cal) && e.start < to && e.end.max(e.start + 86400) > from).cloned().collect());
    v.into_iter()
        .filter(|e| {
            let (a, b) = e.days();
            a <= last && b >= first
        })
        .collect()
}

/// Which days of a month have events (for the dots), 1-based.
pub fn days_with_events(y: i64, m: i64) -> HashSet<i64> {
    let mut out = HashSet::new();
    let hide = hidden();
    with_store(|st| {
        for d in 1..=31 {
            if civil_from_days(days_from_civil(y, m, d)).1 != m {
                break;
            }
            if st.events.iter().any(|e| e.pending != Pending::Deleted && !hide.contains(&e.cal) && e.on_day(y, m, d)) {
                out.insert(d);
            }
        }
    });
    out
}

/// Calendars an event can be added to: Local, then the writable plugin calendars.
pub fn calendars() -> Vec<Calendar> {
    let mut v = vec![Calendar::local()];
    v.extend(with_store(|st| st.cals.clone()));
    // those of an account together, the accounts in the order they came
    let mut accounts: Vec<String> = vec![];
    for c in &v {
        if !accounts.iter().any(|a| a == plugin_of(&c.key)) {
            accounts.push(plugin_of(&c.key).to_string());
        }
    }
    v.sort_by_key(|c| accounts.iter().position(|a| a == plugin_of(&c.key)));
    tell_apart(&mut v);
    v
}
/// Services give the same few colors to the calendars of every account: one that a calendar of another
/// account has already is shown in another color here.
fn tell_apart(v: &mut [Calendar]) {
    const COLORS: [&str; 10] = ["#E3008C", "#00B7C3", "#F7630C", "#8764B8", "#13A10E", "#EAA300", "#3B78FF", "#D13438", "#038387", "#A4262C"];
    for i in 1..v.len() {
        let (before, rest) = v.split_at(i);
        let c = &rest[0];
        if !before.iter().any(|b| plugin_of(&b.key) != plugin_of(&c.key) && b.color.eq_ignore_ascii_case(&c.color)) {
            continue;
        }
        if let Some(new) = COLORS.iter().find(|n| !v.iter().any(|x| x.color.eq_ignore_ascii_case(n))) {
            v[i].color = new.to_string();
        }
    }
}

/// The id of the plugin (one per account) in the key of a calendar.
fn plugin_of(key: &str) -> &str {
    key.split('/').next().unwrap_or("")
}
/// Where a calendar comes from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owner {
    /// "Google Calendar"
    pub service: String,
    /// "ada@example.com", empty when it isn't known or it is this PC.
    pub account: String,
}
impl Owner {
    pub fn title(&self) -> String {
        if self.account.is_empty() { self.service.clone() } else { format!("{} \u{b7} {}", self.account, self.service) }
    }
}
pub fn owner(key: &str) -> Owner {
    if key == LOCAL {
        return Owner { service: "Rusty Explorer".into(), ..Default::default() };
    }
    let id = plugin_of(key);
    match crate::plugins::plugins().into_iter().find(|p| p.m.id == id) {
        // (without an account the number tells them apart)
        Some(p) => Owner { service: if p.account.is_empty() { p.m.name } else { p.service }, account: p.account },
        None => Owner { service: id.to_string(), ..Default::default() },
    }
}
/// A calendar with its account, for lists: "Family \u{2013} ada@example.com \u{b7} Google Calendar".
pub fn full_name(c: &Calendar) -> String {
    let o = owner(&c.key);
    if c.key == LOCAL {
        c.name.clone()
    } else if o.account == c.name {
        // (Google calls the main calendar like the account)
        o.title()
    } else {
        format!("{} \u{2013} {}", c.name, o.title())
    }
}
/// The calendar of an event and its account, when there are several accounts it could be of.
pub fn source(e: &Event) -> Option<String> {
    let all = calendars();
    let mut ids: Vec<&str> = all.iter().filter(|c| c.key != LOCAL).map(|c| plugin_of(&c.key)).collect();
    ids.dedup();
    let c = all.iter().find(|c| c.key == e.cal && ids.len() > 1)?;
    let o = owner(&c.key);
    Some(if c.key == LOCAL || o.account.is_empty() || o.account == c.name { c.name.clone() } else { format!("{} ({})", c.name, o.account) })
}

pub fn calendar_name(key: &str) -> String {
    calendars().into_iter().find(|c| c.key == key).map(|c| full_name(&c)).unwrap_or_else(|| key.to_string())
}
/// Forget the calendars of an account that was removed.
pub fn forget(plugin: &str) {
    with_store(|st| {
        let before = (st.cals.len(), st.events.len());
        st.cals.retain(|c| plugin_of(&c.key) != plugin);
        st.events.retain(|e| {
            let gone = plugin_of(&e.cal) == plugin;
            if gone && !e.files.is_empty() {
                let _ = std::fs::remove_dir_all(files_dir(&e.uid));
            }
            !gone
        });
        if before != (st.cals.len(), st.events.len()) {
            save(st);
        }
    });
}
pub fn calendar_color(key: &str) -> Option<COLORREF> {
    parse_color(&calendars().into_iter().find(|c| c.key == key)?.color)
}
/// The color of an event: its own (a tag's), or its calendar's.
pub fn event_color(e: &Event) -> Option<COLORREF> {
    parse_color(&e.color).or_else(|| calendar_color(&e.cal))
}
/// "#RRGGBB"
pub fn parse_color(c: &str) -> Option<COLORREF> {
    let h = c.trim_start_matches('#');
    let v = u32::from_str_radix(h.get(0..6)?, 16).ok()?;
    Some(crate::gfx::rgb(((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8))
}

/// Where the attachments of an event of this PC are, and copies of those still to send.
pub fn files_dir(uid: &str) -> String {
    let h = uid.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!(r"{}\calendar-files\{h:016x}", crate::config::config_dir())
}

pub fn new_uid() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("re-{:x}-{:x}-{}", now(), unsafe { GetCurrentProcessId() }, N.fetch_add(1, Ordering::SeqCst))
}

/// Add or change an event (from the UI). Plugin calendars get it at the next sync (soon).
pub fn put(mut e: Event) {
    let local = e.cal == LOCAL;
    with_store(|st| {
        e.updated = now();
        if local {
            e.edited.clear();
            e.files.clear();
        }
        match st.events.iter_mut().find(|x| x.uid == e.uid) {
            Some(x) => {
                // moved to another calendar: delete there, create here
                if x.cal != e.cal && !x.remote.is_empty() && x.cal != LOCAL {
                    let mut gone = x.clone();
                    gone.uid = new_uid();
                    gone.pending = Pending::Deleted;
                    gone.files.clear();
                    e.remote.clear();
                    e.pending = if local { Pending::None } else { Pending::New };
                    *x = e.clone();
                    st.events.push(gone);
                } else {
                    if e.remote.is_empty() && x.cal == e.cal {
                        // it was sent while its window was open: it isn't new any more
                        e.remote = x.remote.clone();
                        e.etag = x.etag.clone();
                    }
                    e.pending = if local || x.pending == Pending::New || e.remote.is_empty() { if local { Pending::None } else { Pending::New } } else { Pending::Changed };
                    *x = e.clone();
                }
            }
            None => {
                if e.uid.is_empty() {
                    e.uid = new_uid();
                }
                e.pending = if local { Pending::None } else { Pending::New };
                st.events.push(e.clone());
            }
        }
        save(st);
    });
    if !local {
        sync_soon();
    }
}

/// The changes to the attachments of an event that are still to be sent.
pub fn files_to_send(uid: &str) -> Vec<FileOp> {
    with_store(|st| st.events.iter().find(|e| e.uid == uid).map(|e| e.files.clone()).unwrap_or_default())
}

pub fn delete(uid: &str) {
    let mut push = false;
    with_store(|st| {
        if let Some(i) = st.events.iter().position(|x| x.uid == uid) {
            let e = &mut st.events[i];
            if e.cal == LOCAL || e.remote.is_empty() {
                st.events.remove(i);
                let _ = std::fs::remove_dir_all(files_dir(uid));
            } else {
                e.pending = Pending::Deleted;
                e.files.clear();
                push = true;
            }
            save(st);
        }
    });
    if push {
        sync_soon();
    }
}

/// A new, empty event on a local day (9:00-10:00), in the default calendar.
pub fn blank(y: i64, m: i64, d: i64) -> Event {
    let start = local_to_unix(y, m, d, 9, 0);
    Event { uid: String::new(), cal: default_calendar(), start, end: start + 3600, updated: now(), pending: Pending::New, ..Default::default() }
}

// ------------------------------------------------------------------ sync with plugins

static WAKE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
static SYNC_STARTED: AtomicBool = AtomicBool::new(false);

/// Sync as soon as possible (after a local change, a plugin's `refresh`, the flyout opening).
pub fn sync_soon() {
    let (m, c) = &WAKE;
    *m.lock().unwrap() = true;
    c.notify_all();
}

/// The sync and reminder thread (shell process).
pub fn start_sync() {
    if SYNC_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("calendar-sync".into())
        .spawn(|| {
            crate::util::com_init();
            // let the shell come up first
            std::thread::sleep(Duration::from_secs(20));
            let mut last_sync = std::time::Instant::now() - Duration::from_secs(3600);
            let mut reminded: HashSet<String> = HashSet::new();
            loop {
                if last_sync.elapsed() >= Duration::from_secs(600) || take_wake() {
                    sync_all();
                    last_sync = std::time::Instant::now();
                }
                remind(&mut reminded);
                let (m, c) = &WAKE;
                let g = m.lock().unwrap();
                let _ = c.wait_timeout_while(g, Duration::from_secs(30), |w| !*w);
            }
        })
        .ok();
}

fn take_wake() -> bool {
    std::mem::replace(&mut *WAKE.0.lock().unwrap(), false)
}

/// Sync window: a month back, a year ahead.
fn range() -> (i64, i64) {
    let t = now();
    (t - 31 * 86400, t + 366 * 86400)
}

fn sync_all() {
    let plugins = crate::plugins::with_capability("calendar");
    let mut keys_seen: Vec<String> = vec![];
    let ran: Vec<String> = plugins.iter().map(|i| i.id.clone()).collect();
    for inst in plugins {
        let pid = inst.id.clone();
        let cals = match inst.request("calendar.calendars", Json::Obj(vec![]), Duration::from_secs(60)) {
            Ok(r) => r,
            Err(e) => {
                debug!("calendar: {pid}: {e}");
                // keep what we have from it: it may only be signed out or offline
                keys_seen.extend(with_store(|st| st.cals.iter().filter(|c| c.key.starts_with(&format!("{pid}/"))).map(|c| c.key.clone()).collect::<Vec<_>>()));
                continue;
            }
        };
        for c in cals.at("calendars").arr() {
            let Some(cid) = c.str("id") else { continue };
            let key = format!("{pid}/{cid}");
            keys_seen.push(key.clone());
            with_store(|st| {
                let cal = Calendar { key: key.clone(), name: c.str("name").unwrap_or(cid).to_string(), color: c.str("color").unwrap_or("").to_string(), readonly: c.bool("readonly"),
                    tags: c.at("tags").arr().iter().filter_map(|t| Some((t.str("name")?.to_string(), t.str("color").unwrap_or("").to_string()))).collect(),
                    one_tag: c.bool("one_tag"),
                    details: c.bool("details"),
                    attach: match c.str("attachments") {
                        Some("files") => Attach::Files,
                        Some("links") => Attach::Links,
                        _ => Attach::Nothing,
                    },
                    pictures: c.bool("pictures"),
                    ..Default::default()
                };
                match st.cals.iter_mut().find(|x| x.key == key) {
                    Some(x) => *x = Calendar { sync_token: std::mem::take(&mut x.sync_token), ..cal },
                    None => st.cals.push(cal),
                }
            });
            push(&inst, &key, cid);
            pull(&inst, &key, cid);
        }
    }
    // an account whose plugin is on but didn't start this time: keep what we have from it
    let late: Vec<String> = crate::plugins::plugins().into_iter().filter(|p| crate::plugins::is_enabled(p) && !ran.contains(&p.m.id)).map(|p| p.m.id).collect();
    keys_seen.extend(with_store(|st| st.cals.iter().map(|c| c.key.clone()).filter(|k| late.iter().any(|id| id == plugin_of(k))).collect::<Vec<_>>()));
    // calendars that are gone (plugin removed or turned off, calendar deleted): forget them
    with_store(|st| {
        let before = (st.cals.len(), st.events.len());
        st.cals.retain(|c| keys_seen.contains(&c.key));
        st.events.retain(|e| e.cal == LOCAL || keys_seen.contains(&e.cal));
        if before != (st.cals.len(), st.events.len()) {
            save(st);
        }
    });
}

fn push(inst: &std::sync::Arc<crate::plugins::host::Instance>, key: &str, cid: &str) {
    let todo: Vec<Event> = with_store(|st| st.events.iter().filter(|e| e.cal == key && (e.pending != Pending::None || !e.files.is_empty())).cloned().collect());
    for e in todo {
        let (method, params) = match e.pending {
            Pending::New => ("calendar.create", Json::obj(vec![("calendar", cid.into()), ("event", e.to_json())])),
            Pending::Changed => ("calendar.update", Json::obj(vec![("calendar", cid.into()), ("event", e.to_json())])),
            Pending::Deleted => ("calendar.delete", Json::obj(vec![("calendar", cid.into()), ("id", e.remote.clone().into())])),
            Pending::None => {
                send_files(inst, key, cid, &e, &e.remote);
                continue;
            }
        };
        match inst.request(method, params, Duration::from_secs(60)) {
            Ok(r) => {
                let remote = with_store(|st| {
                    let mut remote = None;
                    if e.pending == Pending::Deleted {
                        st.events.retain(|x| x.uid != e.uid);
                    } else if let Some(x) = st.events.iter_mut().find(|x| x.uid == e.uid && x.cal == key) {
                        let same = x.updated == e.updated;
                        if let Some(back) = Event::from_json(key, r.at("event")) {
                            x.remote = back.remote;
                            x.etag = back.etag;
                            if same {
                                x.color = back.color;
                            }
                        }
                        if same {
                            x.pending = Pending::None;
                            x.html.clear();
                            x.edited.clear();
                        } else if x.pending == Pending::New {
                            // changed again meanwhile: it exists now, so the rest is a change
                            x.pending = Pending::Changed;
                        }
                        remote = Some(x.remote.clone());
                    }
                    save(st);
                    remote
                });
                if let Some(remote) = remote {
                    send_files(inst, key, cid, &e, &remote);
                }
            }
            Err(e2) => warn!("calendar: {method} in {key}: {e2}"),
        }
    }
}

/// Add and take away what the user attached to an event, once the service has the event.
fn send_files(inst: &std::sync::Arc<crate::plugins::host::Instance>, key: &str, cid: &str, e: &Event, remote: &str) {
    for op in &e.files {
        let mut p = vec![("calendar", cid.into()), ("event", remote.into())];
        let (method, what) = match op {
            FileOp::Add { path, name, cid } => {
                p.extend([("path", path.clone().into()), ("name", name.clone().into()), ("cid", cid.clone().into())]);
                ("calendar.attach", name.clone())
            }
            FileOp::Link { url, name } => {
                p.extend([("url", url.clone().into()), ("name", name.clone().into())]);
                ("calendar.attach", name.clone())
            }
            FileOp::Remove(id) => {
                p.push(("id", id.clone().into()));
                ("calendar.detach", "an attachment".into())
            }
        };
        // a big file on a slow connection
        let r = inst.request(method, Json::obj(p), Duration::from_secs(900));
        with_store(|st| {
            if let Some(x) = st.events.iter_mut().find(|x| x.uid == e.uid) {
                x.files.retain(|f| f != op);
            }
            save(st);
        });
        match r {
            Ok(_) => {
                if let FileOp::Add { path, .. } = op {
                    let _ = std::fs::remove_file(path);
                }
            }
            Err(why) => {
                warn!("calendar: {method} in {key}: {why}");
                let verb = if method == "calendar.attach" { "attach" } else { "remove" };
                crate::notify::send(&format!("Couldn't {verb} {what}"), &format!("{}: {why}", if e.title.is_empty() { "(No title)" } else { &e.title }), "Calendar", crate::notify::Action::None);
            }
        }
    }
    let _ = std::fs::remove_dir(files_dir(&e.uid));
}

fn pull(inst: &std::sync::Arc<crate::plugins::host::Instance>, key: &str, cid: &str) {
    let (from, to) = range();
    let token = with_store(|st| st.cals.iter().find(|c| c.key == key).map(|c| c.sync_token.clone()).unwrap_or_default());
    let params = Json::obj(vec![("calendar", cid.into()), ("from", fmt_time(from, false).into()), ("to", fmt_time(to, false).into()), ("sync_token", token.into())]);
    let r = match inst.request("calendar.events", params, Duration::from_secs(120)) {
        Ok(r) => r,
        Err(e) => {
            debug!("calendar: events of {key}: {e}");
            return;
        }
    };
    let full = r.bool("full") || r.str("sync_token").is_none();
    with_store(|st| {
        let incoming: Vec<(Event, bool)> = r
            .at("events")
            .arr()
            .iter()
            .filter_map(|j| {
                if j.bool("deleted") {
                    // a deleted event may come with nothing but its id
                    let mut e = Event::from_json(key, &Json::obj(vec![("id", j.str("id")?.into()), ("start", "1970-01-01".into())]))?;
                    e.title.clear();
                    return Some((e, true));
                }
                Some((Event::from_json(key, j)?, false))
            })
            .collect();
        if full {
            // everything of this calendar is in the answer, except what we still have to push
            st.events.retain(|e| e.cal != key || e.pending != Pending::None || !e.files.is_empty());
        }
        for (ev, deleted) in incoming {
            let pos = st.events.iter().position(|x| x.cal == key && x.remote == ev.remote);
            match (pos, deleted) {
                (Some(i), true) => {
                    if st.events[i].pending == Pending::None && st.events[i].files.is_empty() {
                        st.events.remove(i);
                    }
                }
                (Some(i), false) => {
                    if st.events[i].pending == Pending::None && st.events[i].files.is_empty() {
                        let uid = st.events[i].uid.clone();
                        st.events[i] = Event { uid, ..ev };
                    }
                }
                (None, false) => st.events.push(ev),
                (None, true) => {}
            }
        }
        if let Some(c) = st.cals.iter_mut().find(|c| c.key == key) {
            c.sync_token = r.str("sync_token").unwrap_or("").to_string();
        }
        save(st);
    });
}

fn remind(done: &mut HashSet<String>) {
    let t = now();
    let (y, m, d, h, _) = unix_to_local(t);
    let today = events_on(y, m, d);
    for e in today {
        let key = format!("{}@{}", e.uid, e.start);
        if done.contains(&key) {
            continue;
        }
        let due = if e.all_day { h >= 9 } else { e.start - t <= 600 && e.start > t - 60 };
        if due {
            done.insert(key);
            let when = if e.all_day { "Today".to_string() } else { format!("At {}", fmt_clock(e.start)) };
            let body = if e.location.is_empty() { when } else { format!("{when} \u{00b7} {}", e.location) };
            crate::notify::send(if e.title.is_empty() { "(No title)" } else { &e.title }, &body, "Calendar", crate::notify::Action::None);
        }
    }
}

// ------------------------------------------------------------------ editing (UI)

/// `2026-12-07` -> (y, m, d)
pub(crate) fn parse_date(s: &str) -> Option<(i64, i64, i64)> {
    let f: Vec<i64> = s.trim().split(['-', '/', '.']).map(|x| x.trim().parse().ok()).collect::<Option<Vec<_>>>()?;
    let (y, m, d) = match f.as_slice() {
        [y, m, d] if *y > 1000 => (*y, *m, *d),
        _ => return None,
    };
    ((1..=12).contains(&m) && d >= 1 && d <= 31 && civil_from_days(days_from_civil(y, m, d)) == (y, m, d)).then_some((y, m, d))
}

/// `9:30`, `09:30`, `9` -> (h, min)
pub(crate) fn parse_clock(s: &str) -> Option<(i64, i64)> {
    let s = s.trim().to_ascii_lowercase();
    let (pm, am) = (s.ends_with("pm") || s.ends_with("p.m."), s.ends_with("am") || s.ends_with("a.m."));
    let core = s.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.' || c == ' ');
    let (h, m) = match core.split_once(':') {
        Some((h, m)) => (h.trim().parse::<i64>().ok()?, m.trim().parse::<i64>().ok()?),
        None => (core.parse::<i64>().ok()?, 0),
    };
    let h = if pm && h < 12 { h + 12 } else if am && h == 12 { 0 } else { h };
    ((0..24).contains(&h) && (0..60).contains(&m)).then_some((h, m))
}

/// Add or edit an event in its window (evwin.rs). Returns true when it was saved.
pub fn edit_dialog(owner: HWND, e: Event) -> bool {
    crate::evwin::open(owner, e)
}

/// "All day", "09:00 – 10:00", or the range of a multi-day event.
pub fn when_text(e: &Event, y: i64, m: i64, d: i64) -> String {
    if e.all_day {
        return "All day".into();
    }
    let (sy, sm, sd, ..) = unix_to_local(e.start);
    let (ey, em, ed, ..) = unix_to_local(e.end);
    let from = if (sy, sm, sd) == (y, m, d) { fmt_clock(e.start) } else { "\u{2026}".into() };
    let to = if (ey, em, ed) == (y, m, d) { fmt_clock(e.end) } else { "\u{2026}".into() };
    format!("{from} \u{2013} {to}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_clocks_typed_by_hand() {
        assert_eq!(parse_date("2026-12-07"), Some((2026, 12, 7)));
        assert_eq!(parse_date("2026/2/29"), None);
        assert_eq!(parse_date("2028-2-29"), Some((2028, 2, 29)));
        assert_eq!(parse_clock("9:30"), Some((9, 30)));
        assert_eq!(parse_clock("17"), Some((17, 0)));
        assert_eq!(parse_clock("3:15 PM"), Some((15, 15)));
        assert_eq!(parse_clock("12am"), Some((0, 0)));
        assert_eq!(parse_clock("25:00"), None);
    }

    #[test]
    fn civil_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 7)), (2026, 12, 7));
        assert_eq!(civil_from_days(days_from_civil(2028, 2, 29)), (2028, 2, 29));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
    }

    #[test]
    fn times() {
        let (t, all) = parse_time("2026-12-07T15:30:00Z").unwrap();
        assert!(!all);
        assert_eq!(fmt_time(t, false), "2026-12-07T15:30:00Z");
        assert_eq!(parse_time("2026-12-07T16:30:00+01:00").unwrap().0, t);
        assert_eq!(parse_time("2026-12-07T12:30:00.000-03:00").unwrap().0, t);
        let (d, all) = parse_time("2026-12-07").unwrap();
        assert!(all);
        assert_eq!(fmt_time(d, true), "2026-12-07");
        assert!(parse_time("bad").is_none());
    }

    #[test]
    fn store_round_trip_and_days() {
        let d0 = days_from_civil(2026, 12, 7) * 86400;
        let e = Event {
            uid: "u1".into(),
            cal: "gcal/primary".into(),
            remote: "r\t1".into(),
            title: "Line1\nLine2 \\ x".into(),
            start: d0,
            end: d0 + 2 * 86400,
            all_day: true,
            location: "Here".into(),
            notes: String::new(),
            updated: 5,
            pending: Pending::Changed,
            etag: "e".into(),
            tags: vec!["Work".into(), "Family trip".into()],
            color: "#D13438".into(),
            html: "<div>a\tb</div>".into(),
            edited: vec!["notes".into()],
            files: vec![FileOp::Add { path: r"C:\x\a.png".into(), name: "a.png".into(), cid: "c1".into() }, FileOp::Remove("9".into())],
            has_files: true,
        };
        let back = deserialize(&serialize(std::slice::from_ref(&e)));
        assert_eq!(back, vec![e.clone()]);
        // an all-day event ending (exclusively) on the 9th covers the 7th and 8th
        assert!(e.on_day(2026, 12, 7) && e.on_day(2026, 12, 8));
        assert!(!e.on_day(2026, 12, 9) && !e.on_day(2026, 12, 6));
        let j = e.to_json();
        assert_eq!(j.str("start"), Some("2026-12-07"));
        let e2 = Event::from_json("gcal/primary", &j).unwrap();
        assert_eq!((e2.start, e2.end, e2.all_day, e2.remote.as_str()), (e.start, e.end, true, "r\t1"));
    }
}
