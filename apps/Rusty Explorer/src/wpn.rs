//! What apps say through Windows' notification platform: the number or sign on the taskbar button of a Store app (its
//! badge) and the notifications with pictures and buttons (toasts).
//!
//! Windows keeps both in a database, `wpndatabase.db` (SQLite, read with Windows' own winsqlite3.dll), and leaves
//! showing them to the shell. It is only read here, on a thread of its own: `run` compares it with what it saw last and
//! posts `News` to the taskbar. Without the file or the DLL there is nothing to show, and the rest works as always.
//! It has other people's messages: never write its contents to the log.
use crate::notify::{self, Action, Notification};
use crate::quick::winrt::{self, iid, HSTRING};
use crate::sys::*;
use crate::thumbs::{self, Thumb};
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// lParam: a boxed `News`.
pub const WM_APP_WPN: u32 = WM_APP + 913;

/// What changed since the last one.
#[derive(Default)]
pub struct News {
    /// Notifications from before we started: for the notification center only.
    pub old: Vec<Notification>,
    pub new: Vec<Notification>,
    /// The same notification with something else in it (a progress).
    pub changed: Vec<Notification>,
    /// The app took them away, or their time is over.
    pub gone: Vec<i64>,
}

// ------------------------------------------------------------------ badges
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Badge {
    Number(u32),
    /// A character of the icon font, and whether it is a warning.
    Sign(char, bool),
}
static BADGES: Mutex<Option<HashMap<String, Badge>>> = Mutex::new(None);

/// `<badge value="3"/>`; None: nothing to show.
fn badge_of(xml: &str) -> Option<Badge> {
    let value = tokens(xml).into_iter().find_map(|t| match t {
        Token::Open { name, attrs, .. } if name == "badge" => attrs.into_iter().find(|a| a.0 == "value").map(|a| a.1),
        _ => None,
    })?;
    if let Ok(n) = value.trim().parse::<u32>() {
        return (n > 0).then_some(Badge::Number(n));
    }
    Some(match value.trim().to_ascii_lowercase().as_str() {
        "activity" => Badge::Sign('\u{E895}', false),
        "alarm" => Badge::Sign('\u{EA8F}', false),
        "alert" | "attention" => Badge::Sign('\u{E8C9}', true),
        "error" => Badge::Sign('\u{E711}', true),
        "available" => Badge::Sign('\u{E73E}', false),
        "away" => Badge::Sign('\u{E708}', false),
        "busy" => Badge::Sign('\u{E738}', true),
        "newmessage" => Badge::Sign('\u{E715}', false),
        "paused" => Badge::Sign('\u{E769}', false),
        "playing" => Badge::Sign('\u{E768}', false),
        "unavailable" => Badge::Sign('\u{E711}', false),
        _ => return None,
    })
}
/// The badge of an app, by any of its names: the key of its button or what starts it.
pub fn badge(names: &[&str]) -> Option<Badge> {
    let all = BADGES.lock().unwrap_or_else(|e| e.into_inner());
    let all = all.as_ref().filter(|a| !a.is_empty())?;
    let found = names.iter().find_map(|n| {
        let n = n.to_lowercase();
        all.get(n.strip_prefix("shell:appsfolder\\").unwrap_or(&n)).copied()
    })?;
    // Windows' switch "Show badges on taskbar apps"
    (reg_get_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", "TaskbarBadges") != Some(0)).then_some(found)
}

// ------------------------------------------------------------------ notifications of apps
/// How an app is told about a click.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum How {
    App,
    /// Without its window (an answer to a message).
    Quiet,
    /// The text is an address to open.
    Address,
    /// "snooze" or "dismiss": for the shell.
    Shell,
}
pub struct Button {
    pub text: String,
    pub args: String,
    pub how: How,
    /// It sends this field, and is drawn next to it.
    pub field: String,
}
pub struct Field {
    pub id: String,
    pub title: String,
    pub hint: String,
    pub value: String,
    /// What there is to choose from (its id and text); empty: it is for writing.
    pub choices: Vec<(String, String)>,
}
/// All there is in a toast besides its title and text.
pub struct Toast {
    pub app: String,
    pub id: i64,
    tag: String,
    group: String,
    args: String,
    how: How,
    pub logo: Option<Thumb>,
    pub picture: Option<Thumb>,
    /// Where it comes from ("via SMS").
    pub from: String,
    /// How much is done (None: it isn't known) and what of.
    pub progress: Option<(Option<f32>, String)>,
    pub buttons: Vec<Button>,
    pub fields: Vec<Field>,
    pub sound: String,
    /// It stays on the screen until it is answered (a call, a reminder).
    pub stays: bool,
    pub long: bool,
    /// An alarm or a call: shown in do not disturb too.
    pub urgent: bool,
}
impl std::fmt::Debug for Toast {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Toast({}, {})", self.app, self.id)
    }
}

// ------------------------------------------------------------------ reading its XML
#[derive(Debug)]
enum Token {
    /// Names in lower case, without their prefix.
    Open { name: String, attrs: Vec<(String, String)>, empty: bool },
    Close(String),
    Text(String),
}
fn decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.find(';').filter(|&e| e < 12);
        let c = end.and_then(|e| match &rest[1..e] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            n => match n.strip_prefix('#')? {
                h if h.starts_with(['x', 'X']) => char::from_u32(u32::from_str_radix(&h[1..], 16).ok()?),
                d => char::from_u32(d.parse().ok()?),
            },
        });
        match (c, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}
/// Enough of XML for what apps send; never fails, and leaves out what it doesn't understand.
fn tokens(xml: &str) -> Vec<Token> {
    let local = |n: &str| n.rsplit(':').next().unwrap_or(n).to_ascii_lowercase();
    let mut out = vec![];
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        if !rest[..i].trim().is_empty() {
            out.push(Token::Text(decode(&rest[..i])));
        }
        rest = &rest[i..];
        if let Some(r) = rest.strip_prefix("<!--") {
            rest = r.find("-->").map_or("", |e| &r[e + 3..]);
            continue;
        }
        if let Some(r) = rest.strip_prefix("<![CDATA[") {
            let e = r.find("]]>").unwrap_or(r.len());
            out.push(Token::Text(r[..e].to_string()));
            rest = r.get(e + 3..).unwrap_or("");
            continue;
        }
        // to the end of the tag: a '>' may be inside of a value
        let mut quote = None;
        let end = rest.char_indices().skip(1).find(|&(_, c)| match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                false
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                false
            }
            None => c == '>',
        });
        let Some((end, _)) = end else { break };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if tag.starts_with(['?', '!']) {
            continue;
        }
        if let Some(n) = tag.strip_prefix('/') {
            out.push(Token::Close(local(n.trim())));
            continue;
        }
        let empty = tag.ends_with('/');
        let tag = tag.trim_end_matches('/').trim_end();
        let at = tag.find(char::is_whitespace).unwrap_or(tag.len());
        let mut attrs = vec![];
        let mut a = &tag[at..];
        while let Some(eq) = a.find('=') {
            let name = local(a[..eq].trim());
            let v = a[eq + 1..].trim_start();
            let Some(q) = v.chars().next().filter(|c| matches!(c, '"' | '\'')) else { break };
            let Some(e) = v[1..].find(q) else { break };
            attrs.push((name, decode(&v[1..1 + e])));
            a = &v[e + 2..];
        }
        out.push(Token::Open { name: local(&tag[..at]), attrs, empty });
    }
    out
}

/// What a toast says, before its pictures are read.
#[derive(Default)]
struct Said {
    args: String,
    how: String,
    scenario: String,
    long: bool,
    /// When the app says it happened (ISO 8601).
    when: String,
    texts: Vec<String>,
    from: String,
    logo: String,
    round: bool,
    picture: String,
    progress: Option<(Option<f32>, String)>,
    buttons: Vec<(String, String, String, String)>,
    fields: Vec<Field>,
    sound: String,
    silent: bool,
}
/// `data`: the values of the names in braces, which apps change while a toast is shown.
fn understand(xml: &str, data: &[(String, String)]) -> Said {
    let value = |s: &str| -> String {
        match s.trim().strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            Some(k) => data.iter().find(|d| d.0 == k).map(|d| d.1.clone()).unwrap_or_default(),
            None => s.to_string(),
        }
    };
    let mut t = Said::default();
    // the first binding only: others are the same in another language or for older versions
    let (mut bindings, mut inside) = (0, false);
    // where the text being read goes: Some(true) = where it comes from
    let mut text: Option<bool> = None;
    let mut words = String::new();
    for token in tokens(xml) {
        match token {
            Token::Open { name, attrs, empty } => {
                let get = |k: &str| attrs.iter().find(|a| a.0 == k).map(|a| a.1.clone()).unwrap_or_default();
                match name.as_str() {
                    "toast" => {
                        (t.args, t.how, t.scenario, t.when) = (get("launch"), get("activationtype"), get("scenario").to_ascii_lowercase(), get("displaytimestamp"));
                        t.long = get("duration").eq_ignore_ascii_case("long");
                    }
                    "binding" => {
                        bindings += 1;
                        inside = bindings == 1 && !empty;
                    }
                    "text" if inside && !empty => {
                        text = Some(get("placement").eq_ignore_ascii_case("attribution"));
                        words.clear();
                    }
                    "image" if inside => {
                        let (src, place) = (value(&get("src")), get("placement").to_ascii_lowercase());
                        if place == "applogooverride" {
                            t.logo = src;
                            t.round = get("hint-crop").eq_ignore_ascii_case("circle");
                        } else if place == "hero" || t.picture.is_empty() {
                            t.picture = src;
                        }
                    }
                    "progress" if inside => {
                        let v = value(&get("value"));
                        let part = v.trim().parse::<f32>().ok().map(|v| v.clamp(0.0, 1.0));
                        let mut said = value(&get("valuestringoverride"));
                        if let (true, Some(p)) = (said.is_empty(), part) {
                            said = format!("{:.0}%", p * 100.0);
                        }
                        let all = [value(&get("title")), value(&get("status")), said];
                        t.progress = Some((part, all.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  \u{b7}  ")));
                    }
                    "input" => t.fields.push(Field { id: get("id"), title: get("title"), hint: get("placeholdercontent"), value: get("defaultinput"), choices: vec![] }),
                    "selection" => {
                        if let Some(f) = t.fields.last_mut() {
                            f.choices.push((get("id"), get("content")));
                        }
                    }
                    // (the ones for its right-click menu aren't buttons)
                    "action" if !get("placement").eq_ignore_ascii_case("contextmenu") => t.buttons.push((get("content"), get("arguments"), get("activationtype"), get("hint-inputid"))),
                    "audio" => {
                        t.sound = get("src");
                        t.silent = get("silent").eq_ignore_ascii_case("true");
                    }
                    _ => {}
                }
            }
            Token::Text(s) if text.is_some() => words.push_str(&s),
            Token::Close(name) if name == "text" => {
                if let Some(from) = text.take() {
                    let s = value(words.trim());
                    if from {
                        t.from = s;
                    } else if !s.is_empty() {
                        t.texts.push(s);
                    }
                }
            }
            Token::Close(name) if name == "binding" => inside = false,
            _ => {}
        }
    }
    // (a field for writing has no choices; one to choose from starts at its default, or at the first)
    for f in &mut t.fields {
        if !f.choices.is_empty() && !f.choices.iter().any(|c| c.0 == f.value) {
            f.value = f.choices[0].0.clone();
        }
    }
    t
}
fn how(s: &str) -> How {
    match s.to_ascii_lowercase().as_str() {
        "background" => How::Quiet,
        "protocol" => How::Address,
        "system" => How::Shell,
        _ => How::App,
    }
}
/// "2026-12-29T18:30:00Z" as a FILETIME; only in UTC, otherwise the time it arrived will do.
fn iso_time(s: &str) -> Option<u64> {
    #[link(name = "kernel32")]
    extern "system" {
        fn SystemTimeToFileTime(st: *const SYSTEMTIME, ft: *mut FILETIME) -> BOOL;
    }
    let s = s.strip_suffix('Z').or_else(|| s.strip_suffix("+00:00"))?;
    let n: Vec<u16> = s.split(['-', 'T', ':', '.']).take(6).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [y, mo, d, h, mi, sec] = n[..] else { return None };
    let mut st: SYSTEMTIME = zeroed();
    (st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond) = (y, mo, d, h, mi, sec);
    let mut ft = FILETIME::default();
    (unsafe { SystemTimeToFileTime(&st, &mut ft) } != 0).then(|| ft.to_u64())
}

// ------------------------------------------------------------------ pictures
/// The family (Name_publisher) and the name of the app in a packaged app's id.
fn package(id: &str) -> Option<(&str, &str)> {
    id.split_once('!').filter(|(f, _)| f.contains('_'))
}
fn package_dir(id: &str) -> Option<String> {
    let (name, publisher) = package(id)?.0.rsplit_once('_')?;
    crate::appicons::package_root(name, Some(publisher))
}
/// A picture of a package is there in several sizes: "Logo.png" as "Logo.scale-200.png".
fn sized(path: String) -> Option<String> {
    if path_exists(&path) {
        return Some(path);
    }
    let (stem, ext) = split_ext(file_name(&path));
    let (stem, ext) = (format!("{}.", stem.to_lowercase()), ext.trim_start_matches('.').to_lowercase());
    let dir = parent_path(&path)?;
    let mut found: Vec<String> = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    found.retain(|n| {
        let n = n.to_lowercase();
        n.starts_with(&stem) && n.ends_with(&ext) && !n.contains("contrast")
    });
    found.sort_by_key(|n| (!n.contains("scale-200"), !n.contains("scale-"), n.clone()));
    found.first().map(|n| join_path(&dir, n))
}
fn picture_bytes(id: &str, src: &str) -> Option<Vec<u8>> {
    const MOST: u64 = 8 << 20;
    let low = src.to_ascii_lowercase();
    if low.starts_with("https://") || low.starts_with("http://") {
        // Windows gets these for Store apps only
        package(id)?;
        return crate::http::get(src, &[]).ok().filter(|b| b.len() as u64 <= MOST);
    }
    let rest = |scheme: &str| low.starts_with(scheme).then(|| crate::http::form_decode(&src[scheme.len()..].replace('+', "%2B")).replace('/', "\\"));
    let path = if let Some(p) = rest("ms-appx:///").or_else(|| rest("ms-appx://")) {
        sized(join_path(&package_dir(id)?, &p))?
    } else if let Some(p) = rest("ms-appdata:///") {
        let (place, file) = p.split_once('\\')?;
        let state = match place.to_ascii_lowercase().as_str() {
            "local" => "LocalState",
            "roaming" => "RoamingState",
            "temp" => "TempState",
            "localcache" => "LocalCache",
            _ => return None,
        };
        expand_env(&format!("%LOCALAPPDATA%\\Packages\\{}\\{state}\\{file}", package(id)?.0))
    } else if let Some(p) = rest("file:///") {
        p
    } else {
        src.to_string()
    };
    // only a file of this PC: another one may take long, or sign in there
    if path.as_bytes().get(1) != Some(&b':') || std::fs::metadata(&path).ok()?.len() > MOST {
        return None;
    }
    std::fs::read(&path).ok()
}
/// Only the types Windows itself reads: other codecs may crash, and this is the shell.
fn picture(id: &str, src: &str, w: i32, h: i32) -> Option<Thumb> {
    if src.is_empty() {
        return None;
    }
    let b = picture_bytes(id, src)?;
    if ![&b"\x89PNG"[..], b"\xFF\xD8\xFF", b"GIF8", b"BM"].iter().any(|m| b.starts_with(m)) {
        return None;
    }
    let t = thumbs::from_memory(&b, w.max(h))?;
    if t.h <= h && t.w <= w {
        return Some(t);
    }
    let k = (w as f32 / t.w as f32).min(h as f32 / t.h as f32);
    thumbs::from_memory(&b, ((t.w.max(t.h)) as f32 * k) as i32)
}
/// The icon of the app itself.
fn app_picture(id: &str, asset: &str, px: i32) -> Option<Thumb> {
    if let Some(i) = crate::appicons::packaged(id) {
        if let Some(t) = thumbs::from_icon(crate::appicons::packaged_icon(i, px)) {
            return Some(t);
        }
    }
    if let Some(t) = picture(id, asset, px, px) {
        return Some(t);
    }
    let of = |i: i32| {
        let h = crate::icons::icon_handle(i, crate::icons::Size::Large);
        let t = thumbs::from_icon(h);
        if h != 0 {
            unsafe { DestroyIcon(h) };
        }
        t
    };
    if let Some(p) = notify::path_of_id(id).filter(|p| path_exists(p)) {
        return of(crate::icons::path_icon_sync(&p));
    }
    let pidls = crate::fileops::parse_pidls(&[format!("shell:AppsFolder\\{id}")]);
    of(crate::icons::pidl_icon(*pidls.0.first()?))
}

// ------------------------------------------------------------------ the database
type Obj = *mut c_void;
struct Sql {
    open: unsafe extern "system" fn(*const u8, *mut Obj, i32, *const u8) -> i32,
    close: unsafe extern "system" fn(Obj) -> i32,
    wait: unsafe extern "system" fn(Obj, i32) -> i32,
    prepare: unsafe extern "system" fn(Obj, *const u8, i32, *mut Obj, *mut *const u8) -> i32,
    step: unsafe extern "system" fn(Obj) -> i32,
    finalize: unsafe extern "system" fn(Obj) -> i32,
    int: unsafe extern "system" fn(Obj, i32) -> i64,
    text: unsafe extern "system" fn(Obj, i32) -> *const u8,
    blob: unsafe extern "system" fn(Obj, i32) -> *const u8,
    bytes: unsafe extern "system" fn(Obj, i32) -> i32,
}
fn sql() -> Option<&'static Sql> {
    static SQL: std::sync::OnceLock<Option<Sql>> = std::sync::OnceLock::new();
    SQL.get_or_init(|| unsafe {
        const DLL: &str = "winsqlite3.dll";
        use std::mem::transmute as t;
        Some(Sql {
            open: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_open_v2\0")?),
            close: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_close\0")?),
            wait: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_busy_timeout\0")?),
            prepare: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_prepare_v2\0")?),
            step: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_step\0")?),
            finalize: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_finalize\0")?),
            int: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_column_int64\0")?),
            text: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_column_text\0")?),
            blob: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_column_blob\0")?),
            bytes: t::<*const c_void, _>(dynproc(DLL, b"sqlite3_column_bytes\0")?),
        })
    })
    .as_ref()
}
struct Db(&'static Sql, Obj);
impl Drop for Db {
    fn drop(&mut self) {
        unsafe { (self.0.close)(self.1) };
    }
}
/// A line of an answer.
struct Line(&'static Sql, Obj);
impl Line {
    fn int(&self, i: i32) -> i64 {
        unsafe { (self.0.int)(self.1, i) }
    }
    fn string(&self, i: i32, p: *const u8) -> String {
        let n = unsafe { (self.0.bytes)(self.1, i) };
        if p.is_null() || n <= 0 { String::new() } else { String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p, n as usize) }).into_owned() }
    }
    fn text(&self, i: i32) -> String {
        self.string(i, unsafe { (self.0.text)(self.1, i) })
    }
    fn blob(&self, i: i32) -> String {
        self.string(i, unsafe { (self.0.blob)(self.1, i) })
    }
}
impl Db {
    fn open(path: &str) -> Option<Db> {
        const READ_ONLY: i32 = 1;
        let sql = sql()?;
        let mut db = std::ptr::null_mut();
        let ok = unsafe { (sql.open)(format!("{path}\0").as_ptr(), &mut db, READ_ONLY, std::ptr::null()) };
        if db.is_null() {
            return None;
        }
        // (also one that didn't open has to be closed)
        let db = Db(sql, db);
        unsafe { (sql.wait)(db.1, 500) };
        (ok == 0).then_some(db)
    }
    /// None: it couldn't be asked, or not to the end.
    fn ask<T>(&self, question: &str, mut line: impl FnMut(&Line) -> T) -> Option<Vec<T>> {
        const ROW: i32 = 100;
        const DONE: i32 = 101;
        let mut st = std::ptr::null_mut();
        unsafe {
            if (self.0.prepare)(self.1, format!("{question}\0").as_ptr(), -1, &mut st, std::ptr::null_mut()) != 0 || st.is_null() {
                return None;
            }
            let mut v = vec![];
            let end = loop {
                match (self.0.step)(st) {
                    ROW => v.push(line(&Line(self.0, st))),
                    r => break r,
                }
            };
            (self.0.finalize)(st);
            (end == DONE).then_some(v)
        }
    }
    /// A number that is another one after any program wrote to it.
    fn version(&self) -> Option<i64> {
        self.ask("PRAGMA data_version", |l| l.int(0))?.first().copied()
    }
    fn badges(&self) -> Option<HashMap<String, Badge>> {
        const ALL: &str = "SELECT h.PrimaryId, n.Payload FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Type = 'badge'";
        const OFF: &str = " AND NOT EXISTS (SELECT 1 FROM HandlerSettings s WHERE s.HandlerId = h.RecordId AND s.SettingKey = 's:badge' AND s.Value = 0)";
        let line = |l: &Line| (l.text(0).to_lowercase(), l.blob(1));
        let v = self.ask(&format!("{ALL}{OFF}"), line).or_else(|| self.ask(ALL, line))?;
        Some(v.into_iter().filter_map(|(id, xml)| Some((id, badge_of(&xml)?))).collect())
    }
    fn toasts(&self) -> Option<Vec<Row>> {
        let mut v = self.ask(
            "SELECT n.Id, h.PrimaryId, n.Payload, n.Tag, n.[Group], n.ArrivalTime, n.ExpiryTime FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Type = 'toast' ORDER BY n.ArrivalTime, n.[Order]",
            |l| Row { id: l.int(0), app: l.text(1), xml: l.blob(2), tag: l.text(3), group: l.text(4), arrived: l.int(5) as u64, expires: l.int(6), data: vec![] },
        )?;
        // (not in every version of Windows)
        for (id, k, x) in self.ask("SELECT NotificationId, Key, Value FROM NotificationData", |l| (l.int(0), l.text(1), l.text(2))).unwrap_or_default() {
            if let Some(r) = v.iter_mut().find(|r| r.id == id) {
                r.data.push((k, x));
            }
        }
        let now = now_filetime() as i64;
        v.retain(|r| r.expires <= 0 || r.expires > now);
        Some(v)
    }
    /// What a desktop program registered: its name and icon.
    fn asset(&self, app: &str, key: &str) -> String {
        let q = |s: &str| s.replace('\'', "''");
        let ask = format!("SELECT a.AssetValue FROM HandlerAssets a JOIN NotificationHandler h ON h.RecordId = a.HandlerId WHERE h.PrimaryId = '{}' AND a.AssetKey = '{}'", q(app), q(key));
        self.ask(&ask, |l| l.text(0)).and_then(|v| v.into_iter().next()).unwrap_or_default()
    }
}
struct Row {
    id: i64,
    app: String,
    xml: String,
    tag: String,
    group: String,
    arrived: u64,
    expires: i64,
    data: Vec<(String, String)>,
}
impl Row {
    fn stamp(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&self.xml, &self.data).hash(&mut h);
        h.finish()
    }
}

/// A notification for our own pop-ups and center. None: there is nothing in it to show.
fn make(db: &Db, r: &Row, dpi: u32) -> Option<Notification> {
    let s = |v: i32| v * dpi as i32 / 96;
    let t = understand(&r.xml, &r.data);
    if t.texts.is_empty() && t.progress.is_none() && t.picture.is_empty() {
        return None;
    }
    let source = Some(db.asset(&r.app, "DisplayName"))
        .filter(|n| !n.is_empty() && !n.starts_with('@') && !n.starts_with("ms-resource"))
        .or_else(|| crate::cpanel::sender_name(&r.app))
        .unwrap_or_else(|| r.app.split('!').next().unwrap_or(&r.app).to_string());
    let logo = match picture(&r.app, &t.logo, s(48), s(48)) {
        Some(p) if t.round => Some(p.round()),
        Some(p) => Some(p),
        None => app_picture(&r.app, &db.asset(&r.app, "IconUri"), s(32)),
    };
    let mut texts = t.texts.into_iter();
    let title = texts.next().unwrap_or_default();
    let body = texts.collect::<Vec<_>>().join("\n");
    let word = |text: String, args: &str| match (text.is_empty(), args) {
        (true, "snooze") => tr!("Snooze").to_string(),
        (true, "dismiss") => tr!("Dismiss").to_string(),
        _ => text,
    };
    let toast = Toast {
        app: r.app.clone(),
        id: r.id,
        tag: r.tag.clone(),
        group: r.group.clone(),
        args: t.args,
        how: how(&t.how),
        logo,
        picture: picture(&r.app, &t.picture, s(336), s(170)),
        from: t.from,
        progress: t.progress,
        buttons: t.buttons.into_iter().map(|(text, args, h, field)| Button { text: word(text, &args), how: how(&h), args, field }).filter(|b| !b.text.is_empty()).take(5).collect(),
        fields: t.fields.into_iter().take(5).collect(),
        sound: t.sound,
        stays: matches!(t.scenario.as_str(), "reminder" | "alarm" | "incomingcall"),
        long: t.long,
        urgent: matches!(t.scenario.as_str(), "alarm" | "incomingcall"),
    };
    let time = iso_time(&t.when).unwrap_or(r.arrived);
    Some(Notification { title, body, source, time, level: 0, id: r.app.clone(), silent: t.silent, rank: 0, action: Action::App(Arc::new(toast)) })
}

// ------------------------------------------------------------------ the thread
/// From here on the taskbar hears about badges and notifications. Only for the shell of the session: another one has
/// Windows' own.
pub fn start() {
    let _ = std::thread::Builder::new().name("windows notifications".into()).spawn(run);
    let _ = std::thread::Builder::new().name("windows pop-ups".into()).spawn(hide_popups);
}
fn run() {
    com_init();
    if sql().is_none() {
        info!("no winsqlite3.dll: Store apps won't have badges and notifications");
        return;
    }
    let dir = expand_env("%LOCALAPPDATA%\\Microsoft\\Windows\\Notifications");
    let file = join_path(&dir, "wpndatabase.db");
    let dpi = unsafe { GetDpiForSystem() };
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
    let watch = unsafe { FindFirstChangeNotificationW(wz(&dir).as_ptr(), 0, filter) };
    let mut db: Option<(Db, Instant)> = None;
    let mut version = -1;
    let mut read_at = Instant::now();
    // what was there the last time: when it came, and what it said
    let mut seen: HashMap<i64, (u64, u64)> = HashMap::new();
    let mut first = true;
    loop {
        // (opened again now and then, in case Windows made a new file)
        if db.as_ref().is_some_and(|d| d.1.elapsed() > Duration::from_secs(600)) {
            db = None;
        }
        if db.is_none() {
            db = Db::open(&file).map(|d| (d, Instant::now()));
            version = -1;
        }
        let Some((d, _)) = &db else {
            OURS.store(false, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(30));
            continue;
        };
        let v = d.version();
        if v.is_none() {
            db = None;
            OURS.store(false, Ordering::Relaxed);
            std::thread::sleep(Duration::from_secs(5));
            continue;
        }
        // also without a change: the time of some of them may be over
        if v != Some(version) || read_at.elapsed() > Duration::from_secs(60) {
            read_at = Instant::now();
            if read(d, &mut seen, &mut first, dpi) {
                version = v.unwrap_or(-1);
                OURS.store(true, Ordering::Relaxed);
            }
        }
        // Windows says when a file changes, but not always at once while a program has it open
        const TIMEOUT: u32 = 0x102;
        if watch == -1 || watch == 0 {
            std::thread::sleep(Duration::from_millis(1500));
        } else if unsafe { WaitForSingleObject(watch, 1500) } != TIMEOUT {
            unsafe { FindNextChangeNotification(watch) };
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}
/// Compare with the last time and tell the taskbar. False: it couldn't be read.
fn read(db: &Db, seen: &mut HashMap<i64, (u64, u64)>, first: &mut bool, dpi: u32) -> bool {
    let (Some(badges), Some(rows)) = (db.badges(), db.toasts()) else { return false };
    let mut news = News::default();
    let repaint = {
        let mut b = BADGES.lock().unwrap_or_else(|e| e.into_inner());
        let other = b.as_ref() != Some(&badges);
        *b = Some(badges);
        other
    };
    let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    let dismissed = forget_old(&ids);
    let there: HashSet<i64> = ids.into_iter().collect();
    for r in &rows {
        let stamp = (r.arrived, r.stamp());
        let last = seen.insert(r.id, stamp);
        if last == Some(stamp) || dismissed.contains(&(r.id, r.arrived)) {
            continue;
        }
        let Some(n) = make(db, r, dpi) else { continue };
        match last {
            _ if *first => news.old.push(n),
            Some((arrived, _)) if arrived == r.arrived => news.changed.push(n),
            _ => news.new.push(n),
        }
    }
    news.gone = seen.keys().filter(|k| !there.contains(k)).copied().collect();
    seen.retain(|k, _| there.contains(k));
    if *first {
        info!("Windows' notifications: {} badges, {} notifications there", BADGES.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map_or(0, |b| b.len()), news.old.len());
        *first = false;
    }
    let nothing = news.old.is_empty() && news.new.is_empty() && news.changed.is_empty() && news.gone.is_empty();
    if nothing && !repaint {
        return true;
    }
    let h = crate::app::shell_hwnd();
    if h != 0 {
        post_box(h, WM_APP_WPN, 0, news);
    }
    true
}

// ------------------------------------------------------------------ Windows' own pop-ups
/// The notifications can be read, so ours are shown.
static OURS: AtomicBool = AtomicBool::new(false);

/// The window with Windows' pop-ups, which ShellExperienceHost.exe has also without Windows Explorer: the one of its
/// windows on the layer of notifications.
fn popups() -> Option<HWND> {
    const NOTIFICATIONS: u32 = 4;
    type GetWindowBand = unsafe extern "system" fn(HWND, *mut u32) -> BOOL;
    let band: GetWindowBand = unsafe { std::mem::transmute(dynproc("user32.dll", b"GetWindowBand\0")?) };
    let class = wz("Windows.UI.Core.CoreWindow");
    let mut h = 0;
    // (EnumWindows leaves these windows out. The number is only against a list that changes meanwhile.)
    for _ in 0..500 {
        h = unsafe { FindWindowExW(0, h, class.as_ptr(), std::ptr::null()) };
        if h == 0 {
            return None;
        }
        let mut on = 0u32;
        if unsafe { band(h, &mut on) } != 0 && on == NOTIFICATIONS && process_path(window_pid(h)).is_some_and(|p| file_name(&p).eq_ignore_ascii_case("ShellExperienceHost.exe")) {
            return Some(h);
        }
    }
    None
}
/// Windows plays the sound of the notifications that apps give it, also while its pop-ups are hidden (`hide_popups`), and
/// follows the same settings: ours would be heard on top of it. Without that window nobody plays it but us.
pub fn windows_plays() -> bool {
    popups().is_some()
}
/// Hides them while ours are shown, or each notification would be on screen twice, Windows' over ours. Windows shows
/// the window again for the next one, a tenth of a second before there is something in it, and tells nobody: so this
/// looks. Nothing has to be undone for Windows Explorer.
fn hide_popups() {
    const LOOK: Duration = Duration::from_millis(30);
    const FIND: Duration = Duration::from_secs(2);
    let mut window = 0;
    let mut told = false;
    loop {
        if !OURS.load(Ordering::Relaxed) {
            std::thread::sleep(FIND);
            continue;
        }
        if window == 0 || unsafe { IsWindow(window) } == 0 {
            window = popups().unwrap_or(0);
            if window == 0 {
                std::thread::sleep(FIND);
                continue;
            }
        }
        if unsafe { IsWindowVisible(window) } != 0 {
            // (its number may be another window's by now)
            window = popups().unwrap_or(0);
            if window != 0 {
                unsafe { ShowWindowAsync(window, SW_HIDE) };
                if !std::mem::replace(&mut told, true) {
                    info!("Windows shows pop-ups of its own: they are hidden, ours are shown");
                }
            }
        }
        std::thread::sleep(LOOK);
    }
}

// ------------------------------------------------------------------ dismissed ones
/// The ones the user cleared that Windows still has (its number and when it came): they don't come back with the next
/// start.
static DISMISSED: Mutex<Option<Vec<(i64, u64)>>> = Mutex::new(None);
fn dismissed_file() -> String {
    join_path(&crate::config::config_dir(), "dismissed-notifications.txt")
}
fn with_dismissed<R>(f: impl FnOnce(&mut Vec<(i64, u64)>) -> R) -> R {
    let mut d = DISMISSED.lock().unwrap_or_else(|e| e.into_inner());
    let list = d.get_or_insert_with(|| {
        let s = std::fs::read_to_string(dismissed_file()).unwrap_or_default();
        s.lines().filter_map(|l| l.split_once(' ')).filter_map(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).collect()
    });
    let before = list.clone();
    let r = f(list);
    if *list != before {
        let text: String = list.iter().map(|(a, b)| format!("{a} {b}\n")).collect();
        if let Err(e) = std::fs::write(dismissed_file(), text) {
            warn!("the dismissed notifications couldn't be saved: {e}");
        }
    }
    r
}
/// Only the ones that are still there matter.
fn forget_old(there: &[i64]) -> Vec<(i64, u64)> {
    with_dismissed(|d| {
        d.retain(|x| there.contains(&x.0));
        d.clone()
    })
}
/// The user cleared these: Windows can forget them too.
pub fn dismiss(list: Vec<Arc<Toast>>) {
    if list.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        com_init();
        let file = join_path(&expand_env("%LOCALAPPDATA%\\Microsoft\\Windows\\Notifications"), "wpndatabase.db");
        let there: Vec<(i64, u64)> = Db::open(&file).and_then(|d| d.toasts()).unwrap_or_default().iter().map(|r| (r.id, r.arrived)).collect();
        with_dismissed(|d| d.extend(there.into_iter().filter(|x| list.iter().any(|t| t.id == x.0))));
        // ToastNotificationManager.History.Remove(tag, group, app)
        let history = winrt::factory("Windows.UI.Notifications.ToastNotificationManager", &iid("7ab93c52-0e48-4750-ba9d-1a4113981847")).and_then(|f| winrt::get_obj(&f, 6));
        let Some(h) = history else { return };
        for t in list.iter().filter(|t| !t.tag.is_empty()) {
            let (tag, group, app) = (winrt::HStr::new(&t.tag), winrt::HStr::new(&t.group), winrt::HStr::new(&t.app));
            let remove: unsafe extern "system" fn(*mut c_void, HSTRING, HSTRING, HSTRING) -> HRESULT = unsafe { h.f(8) };
            unsafe { remove(h.0, tag.0, group.0, app.0) };
        }
    });
}
// ------------------------------------------------------------------ clicks
/// It was clicked, or one of its buttons; `answers`: what is in its fields. Returns at once.
pub fn activate(t: &Arc<Toast>, button: Option<usize>, answers: Vec<(String, String)>) {
    let t = t.clone();
    std::thread::spawn(move || {
        com_init();
        let (args, how) = match button.and_then(|b| t.buttons.get(b)) {
            Some(b) => (b.args.as_str(), b.how),
            None => (t.args.as_str(), t.how),
        };
        match how {
            How::Shell => {}
            How::Address => open_address(args),
            _ => {
                let done = clsid(&t.app).is_some_and(|c| tell(&c, &t.app, args, &answers));
                if !done {
                    open_app(&t.app, args);
                }
            }
        }
    });
}
fn open_address(s: &str) {
    // an address, never a file: a letter and a colon would be a drive
    let scheme = s.split(':').next().unwrap_or("");
    let good = scheme.len() > 1 && scheme.len() < s.len() && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    if good && !scheme.eq_ignore_ascii_case("file") {
        shell_exec(0, s, "", None, None);
    }
}
/// The COM class an app registered to be told about its notifications.
fn clsid(app: &str) -> Option<GUID> {
    let parse = |s: &str| -> Option<GUID> {
        let s = s.trim().trim_matches(['{', '}']);
        let good = s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() });
        good.then(|| iid(s))
    };
    if let Some(c) = reg_get_string(HKEY_CLASSES_ROOT, &format!("AppUserModelId\\{app}"), "CustomActivator").and_then(|s| parse(&s)) {
        return Some(c);
    }
    // a packaged program says it in its manifest
    if let Some((_, name)) = package(app) {
        let xml = String::from_utf8_lossy(&std::fs::read(join_path(&package_dir(app)?, "AppxManifest.xml")).ok()?).into_owned();
        let low = xml.to_ascii_lowercase();
        let from = low.find(&format!("id=\"{}\"", name.to_ascii_lowercase())).unwrap_or(0);
        let end = low[from..].find("</application>").map_or(low.len(), |e| from + e);
        const KEY: &str = "toastactivatorclsid=\"";
        let at = from + low[from..end].find(KEY)? + KEY.len();
        return parse(xml[at..].split('"').next()?);
    }
    // the others in their shortcut in the Start menu
    #[link(name = "shell32")]
    extern "system" {
        fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    }
    #[repr(C)]
    struct Key(GUID, u32);
    const ITEM2: GUID = iid("7e9fb0d3-919f-4307-ab2e-9b1860310c93");
    let key = Key(iid("9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3"), 26); // System.AppUserModel.ToastActivatorCLSID
    unsafe {
        let mut p = std::ptr::null_mut();
        if SHCreateItemFromParsingName(wz(&format!("shell:AppsFolder\\{app}")).as_ptr(), std::ptr::null_mut(), &ITEM2, &mut p) != 0 || p.is_null() {
            return None;
        }
        let item = Com(p);
        let get: unsafe extern "system" fn(*mut c_void, *const Key, *mut GUID) -> HRESULT = item.f(14);
        let mut c: GUID = zeroed();
        (get(item.0, &key, &mut c) == 0).then_some(c)
    }
}
/// INotificationActivationCallback::Activate: starts the program if it isn't running.
fn tell(class: &GUID, app: &str, args: &str, answers: &[(String, String)]) -> bool {
    const LOCAL_SERVER: u32 = 4;
    const CALLBACK: GUID = iid("53e31837-6600-4a81-9395-75cffe746f94");
    let words: Vec<(Vec<u16>, Vec<u16>)> = answers.iter().map(|(k, v)| (wz(k), wz(v))).collect();
    let data: Vec<[*const u16; 2]> = words.iter().map(|(k, v)| [k.as_ptr(), v.as_ptr()]).collect();
    unsafe {
        AllowSetForegroundWindow(u32::MAX);
        let mut p = std::ptr::null_mut();
        let hr = CoCreateInstance(class, std::ptr::null_mut(), LOCAL_SERVER, &CALLBACK, &mut p);
        if hr < 0 || p.is_null() {
            warn!("{app} can't be told about a click on its notification: {}", error_text(hr as u32));
            return false;
        }
        let c = Com(p);
        let activate: unsafe extern "system" fn(*mut c_void, *const u16, *const u16, *const [*const u16; 2], u32) -> HRESULT = c.f(3);
        activate(c.0, wz(app).as_ptr(), wz(args).as_ptr(), if data.is_empty() { std::ptr::null() } else { data.as_ptr() }, data.len() as u32) >= 0
    }
}
/// For the ones that can't be told: their window, or start them.
pub fn open_app(app: &str, args: &str) {
    if package(app).is_some() {
        // IApplicationActivationManager::ActivateApplication
        const CLSID: GUID = iid("45ba127d-10a8-46ea-8ab7-56ea9078943c");
        const IID: GUID = iid("2e941141-7f97-4756-ba1d-9decde894a3d");
        unsafe {
            AllowSetForegroundWindow(u32::MAX);
            let mut p = std::ptr::null_mut();
            if CoCreateInstance(&CLSID, std::ptr::null_mut(), 4 /*CLSCTX_LOCAL_SERVER*/, &IID, &mut p) == 0 && !p.is_null() {
                let m = Com(p);
                let open: unsafe extern "system" fn(*mut c_void, *const u16, *const u16, i32, *mut u32) -> HRESULT = m.f(3);
                let mut pid = 0;
                if open(m.0, wz(app).as_ptr(), wz(args).as_ptr(), 0, &mut pid) >= 0 {
                    return;
                }
            }
        }
    }
    struct Find<'a>(&'a str, Option<String>, HWND);
    unsafe extern "system" fn look(h: HWND, f: LPARAM) -> BOOL {
        let f = &mut *(f as *mut Find);
        if !crate::taskbar::is_task_window(h) {
            return 1;
        }
        let id = crate::taskbar::window_aumid(h).or_else(|| crate::taskbar::process_aumid(window_pid(h)));
        let same = match (id, &f.1) {
            (Some(id), _) => id.eq_ignore_ascii_case(f.0),
            (None, Some(exe)) => process_path(window_pid(h)).is_some_and(|p| p.eq_ignore_ascii_case(exe)),
            _ => false,
        };
        if same {
            f.2 = h;
        }
        !same as BOOL
    }
    let exe = notify::path_of_id(app);
    let mut f = Find(app, exe.clone(), 0);
    unsafe { EnumWindows(look, &mut f as *mut Find as LPARAM) };
    if f.2 != 0 {
        unsafe {
            if IsIconic(f.2) != 0 {
                ShowWindowAsync(f.2, SW_RESTORE);
            }
        }
        force_foreground(f.2);
        return;
    }
    shell_exec(0, &exe.unwrap_or_else(|| format!("shell:AppsFolder\\{app}")), "", None, None);
}
/// The minutes until a snoozed one is shown again: what was chosen, or Windows' 9.
pub fn snooze_minutes(t: &Toast, button: usize, answers: &[(String, String)]) -> u64 {
    let field = t.buttons.get(button).map_or("", |b| b.field.as_str());
    answers.iter().find(|a| a.0 == field).and_then(|a| a.1.trim().parse().ok()).filter(|&m| m > 0 && m <= 7 * 24 * 60).unwrap_or(9)
}
