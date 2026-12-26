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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    None,
    New,
    Changed,
    Deleted,
}

#[derive(Clone, Debug, PartialEq)]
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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Calendar {
    pub key: String,
    pub name: String,
    /// "#RRGGBB" or empty.
    pub color: String,
    pub readonly: bool,
    pub sync_token: String,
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
    let mut s = String::from("# Rusty Explorer calendar: uid, calendar, remote id, title, start, end, all-day, location, notes, updated, pending, etag\n");
    for e in events {
        let p = match e.pending {
            Pending::None => "",
            Pending::New => "new",
            Pending::Changed => "changed",
            Pending::Deleted => "deleted",
        };
        let f = [esc(&e.uid), esc(&e.cal), esc(&e.remote), esc(&e.title), e.start.to_string(), e.end.to_string(), (e.all_day as u8).to_string(), esc(&e.location), esc(&e.notes), e.updated.to_string(), p.into(), esc(&e.etag)];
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
            })
        })
        .collect()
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
                (f.len() >= 5).then(|| Calendar { key: unesc(f[0]), name: unesc(f[1]), color: unesc(f[2]), readonly: f[3] == "1", sync_token: unesc(f[4]) })
            })
            .collect();
        st.read_at = Some(m.unwrap_or_else(std::time::SystemTime::now));
    }
    f(&mut st)
}

fn save(st: &mut Store) {
    let _ = std::fs::create_dir_all(crate::config::config_dir());
    // the calendars first: other processes read both again when the events file changes
    let cals: String = st.cals.iter().map(|c| format!("{}\t{}\t{}\t{}\t{}\n", esc(&c.key), esc(&c.name), esc(&c.color), c.readonly as u8, esc(&c.sync_token))).collect();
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
    let mut v = vec![Calendar { key: LOCAL.into(), name: "On this PC".into(), color: String::new(), readonly: false, sync_token: String::new() }];
    v.extend(with_store(|st| st.cals.clone()));
    v
}

pub fn calendar_name(key: &str) -> String {
    calendars().into_iter().find(|c| c.key == key).map(|c| c.name).unwrap_or_else(|| key.to_string())
}
pub fn calendar_color(key: &str) -> Option<COLORREF> {
    let c = calendars().into_iter().find(|c| c.key == key)?.color;
    let h = c.trim_start_matches('#');
    let v = u32::from_str_radix(h.get(0..6)?, 16).ok()?;
    Some(crate::gfx::rgb(((v >> 16) & 0xFF) as u8, ((v >> 8) & 0xFF) as u8, (v & 0xFF) as u8))
}

fn new_uid() -> String {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!("re-{:x}-{:x}-{}", now(), unsafe { GetCurrentProcessId() }, N.fetch_add(1, Ordering::SeqCst))
}

/// Add or change an event (from the UI). Plugin calendars get it at the next sync (soon).
pub fn put(mut e: Event) {
    let local = e.cal == LOCAL;
    with_store(|st| {
        e.updated = now();
        match st.events.iter_mut().find(|x| x.uid == e.uid) {
            Some(x) => {
                // moved to another calendar: delete there, create here
                if x.cal != e.cal && !x.remote.is_empty() && x.cal != LOCAL {
                    let mut gone = x.clone();
                    gone.uid = new_uid();
                    gone.pending = Pending::Deleted;
                    e.remote.clear();
                    e.pending = if local { Pending::None } else { Pending::New };
                    *x = e.clone();
                    st.events.push(gone);
                } else {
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

pub fn delete(uid: &str) {
    let mut push = false;
    with_store(|st| {
        if let Some(i) = st.events.iter().position(|x| x.uid == uid) {
            let e = &mut st.events[i];
            if e.cal == LOCAL || e.remote.is_empty() {
                st.events.remove(i);
            } else {
                e.pending = Pending::Deleted;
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
    Event { uid: String::new(), cal: default_calendar(), remote: String::new(), title: String::new(), start, end: start + 3600, all_day: false, location: String::new(), notes: String::new(), updated: now(), pending: Pending::New, etag: String::new() }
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
                let cal = Calendar { key: key.clone(), name: c.str("name").unwrap_or(cid).to_string(), color: c.str("color").unwrap_or("").to_string(), readonly: c.bool("readonly"), sync_token: String::new() };
                match st.cals.iter_mut().find(|x| x.key == key) {
                    Some(x) => {
                        x.name = cal.name;
                        x.color = cal.color;
                        x.readonly = cal.readonly;
                    }
                    None => st.cals.push(cal),
                }
            });
            push(&inst, &key, cid);
            pull(&inst, &key, cid);
        }
    }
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
    let todo: Vec<Event> = with_store(|st| st.events.iter().filter(|e| e.cal == key && e.pending != Pending::None).cloned().collect());
    for e in todo {
        let (method, params) = match e.pending {
            Pending::New => ("calendar.create", Json::obj(vec![("calendar", cid.into()), ("event", e.to_json())])),
            Pending::Changed => ("calendar.update", Json::obj(vec![("calendar", cid.into()), ("event", e.to_json())])),
            Pending::Deleted => ("calendar.delete", Json::obj(vec![("calendar", cid.into()), ("id", e.remote.clone().into())])),
            Pending::None => continue,
        };
        match inst.request(method, params, Duration::from_secs(60)) {
            Ok(r) => with_store(|st| {
                if e.pending == Pending::Deleted {
                    st.events.retain(|x| x.uid != e.uid);
                } else if let Some(x) = st.events.iter_mut().find(|x| x.uid == e.uid) {
                    if let Some(back) = Event::from_json(key, r.at("event")) {
                        x.remote = back.remote;
                        x.etag = back.etag;
                    }
                    x.pending = Pending::None;
                }
                save(st);
            }),
            Err(e2) => warn!("calendar: {method} in {key}: {e2}"),
        }
    }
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
            st.events.retain(|e| e.cal != key || e.pending != Pending::None);
        }
        for (ev, deleted) in incoming {
            let pos = st.events.iter().position(|x| x.cal == key && x.remote == ev.remote);
            match (pos, deleted) {
                (Some(i), true) => {
                    if st.events[i].pending == Pending::None {
                        st.events.remove(i);
                    }
                }
                (Some(i), false) => {
                    if st.events[i].pending == Pending::None {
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

/// Add or edit an event in a form. Returns true when it was saved.
pub fn edit_dialog(owner: HWND, mut e: Event) -> bool {
    use crate::dialogs::{self, Field};
    let cals: Vec<Calendar> = {
        let hide = hidden();
        calendars().into_iter().filter(|c| c.key == e.cal || !c.readonly && !hide.contains(&c.key)).collect()
    };
    let names: Vec<String> = cals.iter().map(|c| c.name.clone()).collect();
    let mut cal_i = cals.iter().position(|c| c.key == e.cal).unwrap_or(0);
    let (sy, sm, sd, sh, smi) = if e.all_day { let (y, m, d) = civil_from_days(e.start.div_euclid(86400)); (y, m, d, 9, 0) } else { unix_to_local(e.start) };
    let (ey, em, ed, eh, emi) = if e.all_day {
        let (y, m, d) = civil_from_days((e.end - 1).max(e.start).div_euclid(86400));
        (y, m, d, 10, 0)
    } else {
        unix_to_local(e.end)
    };
    let mut v = [
        e.title.clone(),
        format!("{sy:04}-{sm:02}-{sd:02}"),
        format!("{sh:02}:{smi:02}"),
        format!("{ey:04}-{em:02}-{ed:02}"),
        format!("{eh:02}:{emi:02}"),
        e.location.clone(),
        e.notes.clone(),
    ];
    let mut all_day = e.all_day;
    let new = e.uid.is_empty();
    loop {
        let fields = vec![
            Field::text("Title", &v[0]),
            Field::text("Date (YYYY-MM-DD)", &v[1]),
            Field::check("All day", all_day),
            Field::text("Starts at", &v[2]),
            Field::text("Ends on (YYYY-MM-DD)", &v[3]),
            Field::text("Ends at", &v[4]),
            Field::choice("Calendar", names.clone(), cal_i),
            Field::text("Location", &v[5]),
            Field::text("Notes", &v[6]),
        ];
        let Some(r) = dialogs::form(owner, if new { "New event" } else { "Edit event" }, "", fields, "Save") else { return false };
        v = [r[0].text(), r[1].text(), r[3].text(), r[4].text(), r[5].text(), r[7].text(), r[8].text()];
        all_day = r[2].bool();
        cal_i = r[6].index().min(cals.len().saturating_sub(1));
        let start_d = parse_date(&v[1]);
        let end_d = if v[3].trim().is_empty() { start_d } else { parse_date(&v[3]) };
        let (Some((y, m, d)), Some((y2, m2, d2))) = (start_d, end_d) else {
            crate::util::message_box(owner, "Write the dates as year-month-day, like 2026-12-24.", "Calendar", MB_ICONWARNING);
            continue;
        };
        if all_day {
            e.start = days_from_civil(y, m, d) * 86400;
            e.end = (days_from_civil(y2, m2, d2) + 1) * 86400;
        } else {
            let (Some((h, mi)), Some((h2, mi2))) = (parse_clock(&v[2]), parse_clock(&v[4])) else {
                crate::util::message_box(owner, "Write the times as hours:minutes, like 09:30 or 17:00.", "Calendar", MB_ICONWARNING);
                continue;
            };
            e.start = local_to_unix(y, m, d, h, mi);
            e.end = local_to_unix(y2, m2, d2, h2, mi2);
        }
        if e.end < e.start {
            crate::util::message_box(owner, "The event ends before it starts.", "Calendar", MB_ICONWARNING);
            continue;
        }
        e.all_day = all_day;
        e.title = v[0].trim().to_string();
        e.location = v[5].trim().to_string();
        e.notes = v[6].clone();
        e.cal = cals.get(cal_i).map(|c| c.key.clone()).unwrap_or_else(|| LOCAL.into());
        put(e);
        return true;
    }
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
