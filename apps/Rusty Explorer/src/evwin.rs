//! The window of an event: title, dates, calendar, tags, notes with format and pictures, attachments,
//! guests and the link of the meeting. New events, changes, and a look at those that can't be changed.
//!
//! The notes are Windows' RichEdit (msftedit.dll, loaded here; without it, a plain box). What only the
//! plugin has (the format, the attachments) comes from `calendar.details` on a thread, and until it's
//! here the notes can't be typed in: saving them would lose what we don't have.
//!
//! An event that repeats is opened as one of its days or as the whole series (`Mode`). Of a plugin's
//! series we only have the days, so the window waits for the plugin before anything can be changed.
use crate::calendar::{self, civil_from_days, days_from_civil, local_to_unix, parse_clock, parse_date, unix_to_local, Attach, Calendar, Event, FileOp, Which, LOCAL};
use crate::dialogs;
use crate::gfx::{self, g, sc, Fonts};
use crate::json::Json;
use crate::recur::{self, By, End, Freq, Rule};
use crate::richtext::{self, Doc, Image};
use crate::sys::*;
use crate::util::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const CLASS: &str = "BS_Event";
const WM_NOTIFY: u32 = 0x4E;
const WM_DETAILS: u32 = WM_APP + 940;
const WM_OPENED: u32 = WM_APP + 941;
/// Pixels of a picture put in the notes, at most.
const PICTURE: u32 = 1400;

const ID_TITLE: usize = 100;
const ID_NOTES: usize = 107;
const ID_ACCOUNT: usize = 114;

// ---- RichEdit
const EM_GETMODIFY: u32 = 0xB8;
const EM_SETMODIFY: u32 = 0xB9;
const EM_SETREADONLY: u32 = 0xCF;
const EM_EXLIMITTEXT: u32 = 0x435;
const EM_EXGETSEL: u32 = 0x434;
const EM_EXSETSEL: u32 = 0x437;
const EM_GETCHARFORMAT: u32 = 0x43A;
const EM_SETCHARFORMAT: u32 = 0x444;
const EM_GETPARAFORMAT: u32 = 0x43D;
const EM_SETPARAFORMAT: u32 = 0x447;
const EM_SETBKGNDCOLOR: u32 = 0x443;
const EM_SETEVENTMASK: u32 = 0x445;
const EM_STREAMIN: u32 = 0x449;
const EM_STREAMOUT: u32 = 0x44A;
const EM_AUTOURLDETECT: u32 = 0x45B;
const EN_SELCHANGE: u32 = 0x702;
const EN_LINK: u32 = 0x70B;
const SF_RTF: usize = 2;
const SFF_SELECTION: usize = 0x8000;
/// SF_USECODEPAGE with UTF-8
const UTF8: usize = 65001 << 16 | 0x20;
const CFM_BOLD: u32 = 1;
const CFM_ITALIC: u32 = 2;
const CFM_UNDERLINE: u32 = 4;
const CFM_STRIKEOUT: u32 = 8;
const CFM_COLOR: u32 = 0x4000_0000;
const CFM_SIZE: u32 = 0x8000_0000;
const CFM_FACE: u32 = 0x2000_0000;

#[repr(C)]
#[derive(Clone, Copy)]
struct CharFormat {
    size: u32,
    mask: u32,
    effects: u32,
    height: i32,
    offset: i32,
    color: COLORREF,
    charset: u8,
    pitch: u8,
    face: [u16; 32],
}
/// PARAFORMAT
#[repr(C)]
#[derive(Clone, Copy)]
struct ParaFormat {
    size: u32,
    mask: u32,
    numbering: u16,
    effects: u16,
    start: i32,
    right: i32,
    offset: i32,
    align: u16,
    tabs: i16,
    tab: [i32; 32],
}
#[repr(C, packed(4))]
struct EditStream {
    cookie: usize,
    error: u32,
    call: unsafe extern "system" fn(usize, *mut u8, i32, *mut i32) -> u32,
}
unsafe extern "system" fn feed(c: usize, buf: *mut u8, n: i32, got: *mut i32) -> u32 {
    let s = &mut *(c as *mut &[u8]);
    let k = s.len().min(n.max(0) as usize);
    std::ptr::copy_nonoverlapping(s.as_ptr(), buf, k);
    *s = &s[k..];
    *got = k as i32;
    0
}
unsafe extern "system" fn take(c: usize, buf: *mut u8, n: i32, got: *mut i32) -> u32 {
    (*(c as *mut Vec<u8>)).extend_from_slice(std::slice::from_raw_parts(buf, n.max(0) as usize));
    *got = n;
    0
}
fn stream_in(h: HWND, rtf: &str, selection: bool) {
    let mut s = rtf.as_bytes();
    let mut e = EditStream { cookie: &mut s as *mut &[u8] as usize, error: 0, call: feed };
    unsafe { SendMessageW(h, EM_STREAMIN, SF_RTF | if selection { SFF_SELECTION } else { 0 }, &mut e as *mut _ as isize) };
}
fn stream_out(h: HWND, selection: bool) -> Vec<u8> {
    let mut out: Vec<u8> = vec![];
    let mut e = EditStream { cookie: &mut out as *mut Vec<u8> as usize, error: 0, call: take };
    unsafe { SendMessageW(h, EM_STREAMOUT, SF_RTF | UTF8 | if selection { SFF_SELECTION } else { 0 }, &mut e as *mut _ as isize) };
    out
}
fn has_richedit() -> bool {
    use std::sync::OnceLock;
    static LIB: OnceLock<bool> = OnceLock::new();
    *LIB.get_or_init(|| unsafe { LoadLibraryW(wz("msftedit.dll").as_ptr()) } != 0)
}
/// COLORREF <-> 0xRRGGBB
fn swap(c: u32) -> u32 {
    (c & 0xFF) << 16 | c & 0xFF00 | c >> 16 & 0xFF
}

// ---- what the plugin tells about an event
#[derive(Clone, Debug, Default)]
struct Att {
    /// The plugin's id; empty for one the user just added.
    id: String,
    name: String,
    size: u64,
    cid: String,
    inline: bool,
    /// A link instead of a file.
    url: String,
    /// The file, when it's here.
    path: String,
}
#[derive(Default)]
struct Details {
    /// The event itself: the way to get a whole series.
    event: Option<Json>,
    html: Option<String>,
    files: Vec<Att>,
    people: String,
    join: String,
    web: String,
    /// The files of the pictures in the notes: src, bytes.
    pictures: Vec<(String, Vec<u8>)>,
}

/// A name that is safe as a file's.
fn file_safe(n: &str) -> String {
    let s: String = n.chars().map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).take(120).collect();
    let s = s.trim_matches([' ', '.']).to_string();
    if s.is_empty() {
        "attachment".into()
    } else {
        s
    }
}
fn scratch() -> String {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let d = format!(r"{}\RustyExplorer-calendar\{}-{}", temp_dir(), unsafe { GetCurrentProcessId() }, N.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// The plugin and calendar of a calendar's key.
fn split_key(key: &str) -> Option<(&str, &str)> {
    key.split_once('/')
}

fn fetch(e: &Event) -> Result<Details, String> {
    let (plugin, cal) = split_key(&e.cal).ok_or(tr!("no plugin"))?;
    let ids = || vec![("calendar", Json::from(cal)), ("event", e.remote.clone().into())];
    let j = crate::plugins::call(plugin, "calendar.details", Json::obj(ids()), Duration::from_secs(60))?;
    let mut d = Details { event: j.get("event").cloned(), html: j.str("notes_html").map(str::to_string), join: j.str("join_url").unwrap_or("").into(), web: j.str("web_url").unwrap_or("").into(), ..Default::default() };
    for a in j.at("attachments").arr() {
        let s = |k: &str| a.str(k).unwrap_or("").to_string();
        d.files.push(Att { id: s("id"), name: s("name"), size: a.num("size").unwrap_or(0.0) as u64, cid: s("cid"), inline: a.bool("inline"), url: s("url"), path: String::new() });
    }
    let people: Vec<String> = j
        .at("people")
        .arr()
        .iter()
        .map(|p| {
            let who = p.str("name").filter(|n| !n.is_empty()).or(p.str("email")).unwrap_or("?");
            match p.str("answer").unwrap_or("") {
                "" => who.to_string(),
                a => format!("{who} ({a})"),
            }
        })
        .collect();
    d.people = people.join(", ");
    let html = if e.html.is_empty() { d.html.clone().unwrap_or_default() } else { e.html.clone() };
    let dir = scratch();
    for (i, a) in d.files.iter().enumerate().filter(|(_, a)| !a.cid.is_empty() && html.contains(&format!("cid:{0}", a.cid))) {
        let path = format!(r"{dir}\{i}");
        let mut p = ids();
        p.extend([("id", a.id.clone().into()), ("path", path.clone().into())]);
        match crate::plugins::call(plugin, "calendar.attachment", Json::obj(p), Duration::from_secs(120)) {
            Ok(_) => d.pictures.push((format!("cid:{0}", a.cid), std::fs::read(&path).unwrap_or_default())),
            Err(e) => warn!("calendar: picture {}: {e}", a.name),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(d)
}

/// A picture as the edit box takes it (PNG or JPEG, not huge), and its size.
fn usable(data: Vec<u8>) -> Option<(Vec<u8>, i32, i32)> {
    let dir = scratch();
    let r = (|| {
        let path = format!(r"{dir}\p");
        std::fs::write(&path, &data).ok()?;
        let (mut w, mut h, mut px) = crate::capture::load_picture(&path).ok()?;
        let png = data.starts_with(b"\x89PNG");
        if (png || data.starts_with(&[0xFF, 0xD8])) && w <= PICTURE && h <= PICTURE * 2 {
            return Some((data, w as i32, h as i32));
        }
        // half the size until it fits: each pixel is the middle of four
        while w > PICTURE || h > PICTURE * 2 {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut out = Vec::with_capacity((nw * nh * 4) as usize);
            for y in 0..nh {
                for x in 0..nw {
                    for c in 0..4 {
                        let at = |x: u32, y: u32| px[((y.min(h - 1) * w + x.min(w - 1)) * 4 + c) as usize] as u32;
                        out.push(((at(x * 2, y * 2) + at(x * 2 + 1, y * 2) + at(x * 2, y * 2 + 1) + at(x * 2 + 1, y * 2 + 1)) / 4) as u8);
                    }
                }
            }
            (w, h, px) = (nw, nh, out);
        }
        let out = format!(r"{dir}\o.png");
        crate::capture::save_picture(&out, w, h, &px).ok()?;
        Some((std::fs::read(&out).ok()?, w as i32, h as i32))
    })();
    let _ = std::fs::remove_dir_all(&dir);
    r
}

/// A picture in the clipboard, when there is no text in it: the bytes of a file.
fn clipboard_picture(hwnd: HWND) -> Option<Vec<u8>> {
    const CF_DIB: u32 = 8;
    const CF_UNICODE: u32 = 13;
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODE) != 0 || OpenClipboard(hwnd) == 0 {
            return None;
        }
        let get = |f: u32| -> Option<Vec<u8>> {
            let h = GetClipboardData(f);
            if h == 0 {
                return None;
            }
            let (p, n) = (GlobalLock(h as _) as *const u8, GlobalSize(h as _));
            let v = (!p.is_null()).then(|| std::slice::from_raw_parts(p, n).to_vec());
            GlobalUnlock(h as _);
            v
        };
        let png = RegisterClipboardFormatW(wz("PNG").as_ptr());
        let r = get(png).filter(|b| b.starts_with(b"\x89PNG")).or_else(|| {
            // a bitmap file is this with a header in front
            let d = get(CF_DIB).filter(|d| d.len() > 40)?;
            let n = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
            let (bits, comp, used) = (n(12) >> 16, n(16), n(32));
            let table = if used > 0 { used * 4 } else if bits <= 8 { 4 << bits } else { 0 } + if comp == 3 && n(0) == 40 { 12 } else { 0 };
            let mut f = b"BM".to_vec();
            f.extend((14 + d.len() as u32).to_le_bytes());
            f.extend([0; 4]);
            f.extend((14 + n(0) + table).to_le_bytes());
            f.extend(d);
            Some(f)
        });
        CloseClipboard();
        r
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Hot {
    None,
    AllDay,
    /// A weekday it repeats on.
    Day(usize),
    Tags,
    Untag(usize),
    Bold,
    Italic,
    Underline,
    Strike,
    Bullets,
    Numbers,
    Color,
    Link,
    Picture,
    Attach,
    File(usize),
    Drop(usize),
    Join,
    Web,
    Delete,
    Save,
    Cancel,
}
#[derive(PartialEq)]
enum Load {
    /// Everything is here.
    Done,
    Waiting,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// An event, or a whole series that is kept here.
    Whole,
    /// One day of a series.
    Day,
    /// A whole series of a plugin.
    Series,
}
/// What the window works on: a day or the series, as something of its own.
fn prepare(e: &Event, which: Which) -> (Event, Mode) {
    if !e.series.is_empty() {
        return match which {
            Which::One => (e.clone(), Mode::Day),
            Which::All => (Event { uid: calendar::new_uid(), remote: e.series.clone(), series: String::new(), etag: String::new(), html: String::new(), edited: vec![], files: vec![], ..e.clone() }, Mode::Series),
        };
    }
    if e.repeat.is_empty() {
        return (e.clone(), Mode::Whole);
    }
    if which == Which::All || !e.can_one() {
        return (calendar::kept(&e.uid).unwrap_or_else(|| e.clone()), Mode::Whole);
    }
    // a day of a series of this PC becomes an event, with its files
    let uid = calendar::new_uid();
    let to = calendar::files_dir(&uid);
    for f in std::fs::read_dir(calendar::files_dir(&e.uid)).into_iter().flatten().flatten() {
        let _ = std::fs::create_dir_all(&to);
        let _ = std::fs::copy(f.path(), std::path::Path::new(&to).join(f.file_name()));
    }
    (Event { uid, repeat: String::new(), skip: vec![], day: 0, ..e.clone() }, Mode::Day)
}

/// Ways to repeat, as the list shows them.
const FREQS: [(&str, Option<Freq>); 5] = [("Doesn't repeat", None), ("Daily", Some(Freq::Day)), ("Weekly", Some(Freq::Week)), ("Monthly", Some(Freq::Month)), ("Yearly", Some(Freq::Year))];
/// The place in that list of a rule that isn't one of them.
const OTHER: usize = FREQS.len();
const CB_RESETCONTENT: u32 = 0x14B;

struct Win {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    brush: HBRUSH,
    brush_input: HBRUSH,
    e: Event,
    /// The event as the calendar shows it, and what of it was opened.
    from: Event,
    mode: Mode,
    new: bool,
    readonly: bool,
    cals: Vec<Calendar>,
    cal: usize,
    all_day: bool,
    tags: Vec<String>,
    /// Title, first day, its time, last day, its time, calendar, place, notes.
    c: [HWND; 8],
    /// The account, whose calendars are in the list of the calendar.
    account: HWND,
    /// Repeats: how, every how many, how it ends, last day, times, which day of the month.
    r: [HWND; 6],
    /// The first day, which decides what can be chosen.
    first: i64,
    days: [bool; 7],
    /// The user chose the weekdays: they don't follow the first day any more.
    days_set: bool,
    ways: Vec<By>,
    rich: bool,
    known: Vec<Image>,
    lost: Vec<&'static str>,
    files: Vec<Att>,
    removed: Vec<Att>,
    people: String,
    join: String,
    web: String,
    load: Load,
    hot: Hot,
    rects: Vec<(RECT, Hot)>,
    r_notes: RECT,
    result: Rc<RefCell<Option<bool>>>,
}

/// Show the window and wait until it's closed. True when the event was saved or deleted.
pub fn open(owner: HWND, e: Event, which: Which) -> bool {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Win>(CLASS, 0, IDC_ARROW));
    let dpi = if owner != 0 { dpi_of(owner) } else { unsafe { GetDpiForSystem() } };
    let result = Rc::new(RefCell::new(None));
    let w = Win::new(e, which, dpi, result.clone());
    let made = (w.mode == Mode::Day && w.e.uid != w.from.uid).then(|| w.e.uid.clone());
    let title = if w.readonly { tr!("Event") } else if w.new { tr!("New event") } else if w.mode == Mode::Series || !w.e.repeat.is_empty() { tr!("Edit the series") } else { tr!("Edit event") };
    let wa = if owner != 0 { monitor_info_of(owner) } else { monitor_info_at(cursor_pos()) }.rcWork;
    let (cw, ch) = (sc(680, dpi).min(wa.right - wa.left - 20), sc(720, dpi).min(wa.bottom - wa.top - 20));
    let mid = if owner != 0 { window_rect(owner) } else { wa };
    let x = ((mid.left + mid.right - cw) / 2).clamp(wa.left, (wa.right - cw).max(wa.left));
    let y = ((mid.top + mid.bottom - ch) / 2).clamp(wa.top, (wa.bottom - ch).max(wa.top));
    let ex = WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT | if on_top(owner) { WS_EX_TOPMOST } else { 0 };
    let hwnd = create_window(w, CLASS, title, WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_CLIPCHILDREN, ex, x, y, cw, ch, owner);
    if hwnd == 0 {
        return false;
    }
    unsafe {
        if owner != 0 {
            EnableWindow(owner, 0);
        }
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while result.borrow().is_none() {
            if GetMessageW(&mut msg, 0, 0, 0) <= 0 {
                PostQuitMessage(msg.wParam as i32);
                break;
            }
            // Ctrl+V and Shift+Insert of a picture: the box would keep it as an object of its own
            let paste = msg.message == WM_KEYDOWN && (msg.wParam == b'V' as usize && key_down(VK_CONTROL as i32) || msg.wParam == 0x2D && key_down(VK_SHIFT as i32));
            if paste && SendMessageW(hwnd, WM_APP + 942, msg.hwnd as usize, 0) != 0 {
                continue;
            }
            if IsDialogMessageW(hwnd, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if owner != 0 {
            EnableWindow(owner, 1);
            SetForegroundWindow(owner);
        }
        if IsWindow(hwnd) != 0 {
            DestroyWindow(hwnd);
        }
    }
    // the copy of a day's files, when it stayed in its series
    if let Some(uid) = made.filter(|u| calendar::kept(u).is_none()) {
        let _ = std::fs::remove_dir_all(calendar::files_dir(&uid));
    }
    let r = result.borrow().unwrap_or(false);
    r
}

/// Development: the window as a picture, never shown.
pub fn screenshot(path: &str, e: Event) {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Win>(CLASS, 0, IDC_ARROW));
    let dpi = unsafe { GetDpiForSystem() };
    let hwnd = create_window(Win::new(e, Which::All, dpi, Default::default()), CLASS, tr!("Event"), WS_POPUP, 0, 0, 0, sc(670, dpi), sc(690, dpi), 0);
    let r = client_rect(hwnd);
    // WM_PRINT: PRF_CLIENT, PRF_ERASEBKGND, PRF_CHILDREN
    gfx::draw_to_png(path, r.right, r.bottom, |dc, _| unsafe {
        SendMessageW(hwnd, 0x317, dc as usize, 4 | 8 | 16);
    });
    unsafe { DestroyWindow(hwnd) };
}

impl Win {
    fn new(from: Event, which: Which, dpi: u32, result: Rc<RefCell<Option<bool>>>) -> Win {
        let (e, mode) = prepare(&from, which);
        let hide = crate::config::get().cal_hidden.clone();
        let all = calendar::calendars();
        let new = e.uid.is_empty();
        let readonly = !new && all.iter().any(|c| c.key == e.cal && c.readonly);
        // a birthday can be added to the calendar that has them, which is read-only otherwise
        let cals: Vec<Calendar> = all.into_iter().filter(|c| c.key == e.cal || !readonly && (!c.readonly || new && c.birthdays) && !hide.contains(&c.key)).collect();
        let cal = cals.iter().position(|c| c.key == e.cal).unwrap_or(0);
        let t = gfx::theme();
        let mut w = Win {
            hwnd: 0,
            dpi,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            brush: unsafe { CreateSolidBrush(t.surface) },
            brush_input: unsafe { CreateSolidBrush(t.input) },
            from,
            mode,
            new,
            readonly,
            cals,
            cal,
            all_day: e.all_day,
            tags: e.tags.clone(),
            c: [0; 8],
            account: 0,
            r: [0; 6],
            first: 0,
            days: [false; 7],
            days_set: false,
            ways: vec![],
            rich: false,
            known: vec![],
            lost: vec![],
            files: vec![],
            removed: vec![],
            people: String::new(),
            join: String::new(),
            web: String::new(),
            load: Load::Done,
            hot: Hot::None,
            rects: vec![],
            r_notes: RECT::default(),
            result,
            e,
        };
        w.queued();
        w
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn calendar(&self) -> Calendar {
        self.cals.get(self.cal).cloned().unwrap_or_default()
    }
    /// The accounts there are to choose from (the id of the plugin of each), in the order of their calendars.
    fn accounts(&self) -> Vec<&str> {
        let mut v: Vec<&str> = vec![];
        for c in &self.cals {
            let id = calendar::plugin_of(&c.key);
            if !v.contains(&id) {
                v.push(id);
            }
        }
        v
    }
    /// The calendars of an account: their places in `cals`.
    fn cals_of(&self, account: &str) -> Vec<usize> {
        (0..self.cals.len()).filter(|&i| calendar::plugin_of(&self.cals[i].key) == account).collect()
    }
    /// Those in the list of the calendar.
    fn listed(&self) -> Vec<usize> {
        self.cals_of(calendar::plugin_of(&self.calendar().key))
    }
    fn list_calendars(&self) {
        let list = self.listed();
        unsafe {
            SendMessageW(self.c[5], CB_RESETCONTENT, 0, 0);
            for &i in &list {
                SendMessageW(self.c[5], CB_ADDSTRING, 0, wz(&self.cals[i].name).as_ptr() as isize);
            }
            SendMessageW(self.c[5], CB_SETCURSEL, list.iter().position(|&i| i == self.cal).unwrap_or(0), 0);
        }
    }
    /// Another account was chosen: the calendar the event is in, the one for new events, the main one, or the first.
    fn choose_account(&mut self, n: usize) {
        let Some(list) = self.accounts().get(n).map(|a| self.cals_of(a)) else { return };
        if list.contains(&self.cal) {
            return;
        }
        let find = |f: &dyn Fn(&Calendar) -> bool| list.iter().copied().find(|&i| f(&self.cals[i]));
        let usual = calendar::default_calendar();
        let main = list.first().map(|&i| calendar::owner(&self.cals[i].key).account).unwrap_or_default();
        let cal = find(&|c| c.key == self.e.cal).or_else(|| find(&|c| c.key == usual)).or_else(|| find(&|c| c.name == main)).or_else(|| find(&|c| !c.birthdays)).or(list.first().copied());
        self.cal = cal.unwrap_or(self.cal);
        self.list_calendars();
        self.calendar_changed();
    }
    fn calendar_changed(&mut self) {
        let cue = if self.birthday() { NAME } else { tr!("Title") };
        unsafe { SendMessageW(self.c[0], EM_SETCUEBANNER, 1, wz(cue).as_ptr() as isize) };
        self.layout();
        invalidate(self.hwnd);
    }
    /// Where the list of the calendar is and how wide, and where the tags begin (without scaling). With one account
    /// there is nothing to choose before it.
    fn columns(&self) -> (i32, i32, i32) {
        if self.accounts().len() > 1 { (212, 180, 404) } else { (0, 230, 246) }
    }
    /// A birthday is being added: only a name and a day.
    fn birthday(&self) -> bool {
        self.new && self.calendar().birthdays
    }
    fn can_repeat(&self) -> bool {
        !self.readonly && self.mode != Mode::Day && !self.birthday() && (self.calendar().repeat || !self.e.repeat.is_empty())
    }
    /// Why there is nothing to choose about repeating.
    fn repeat_note(&self) -> Option<&'static str> {
        if !self.from.repeats() || self.can_repeat() {
            return None;
        }
        Some(if self.readonly { tr!("This event repeats.") } else { tr!("One day of an event that repeats: the changes are only for this day.") })
    }
    /// The way it repeats: its place in `FREQS`, or `OTHER`.
    fn freq(&self) -> usize {
        if !self.can_repeat() {
            return 0;
        }
        unsafe { SendMessageW(self.r[0], CB_GETCURSEL, 0, 0) }.max(0) as usize
    }
    /// How much lower the calendar and what follows are, for the lines about repeating (without scaling).
    fn lower(&self) -> i32 {
        match self.freq() {
            _ if self.repeat_note().is_some() => 30,
            _ if !self.can_repeat() => 0,
            0 | 1 => 58,
            _ => 98,
        }
    }
    /// The attachments we have ourselves: of an event of this PC, and those not sent yet.
    fn queued(&mut self) {
        if self.e.cal == LOCAL && !self.new {
            for f in std::fs::read_dir(calendar::files_dir(&self.e.uid)).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                let inline = self.e.html.contains(&format!("cid:{name}\""));
                self.files.push(Att { cid: if inline { name.clone() } else { String::new() }, inline, size: f.metadata().map_or(0, |m| m.len()), path: f.path().display().to_string(), id: name.clone(), name, url: String::new() });
            }
        }
        for op in &self.e.files {
            match op {
                FileOp::Add { path, name, cid } => self.files.push(Att { name: name.clone(), path: path.clone(), size: std::fs::metadata(path).map_or(0, |m| m.len()), cid: cid.clone(), inline: !cid.is_empty(), ..Default::default() }),
                FileOp::Link { url, name } => self.files.push(Att { name: name.clone(), url: url.clone(), ..Default::default() }),
                FileOp::Remove(_) => {}
            }
        }
    }

    // ------------------------------------------------------------------ the controls
    fn build(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        let t = gfx::theme();
        let ro = if self.readonly { 0x800 /*ES_READONLY*/ } else { 0 };
        let mk = |class: &str, text: &str, style: u32, id: usize, font: HFONT| -> HWND {
            unsafe {
                let h = CreateWindowExW(0, wz(class).as_ptr(), wz(text).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | style, 0, 0, 10, 10, hwnd, id as isize, hinst(), std::ptr::null_mut());
                SendMessageW(h, WM_SETFONT, font as usize, 1);
                if class == "EDIT" {
                    crate::coloremoji::edit(h);
                }
                if t.dark {
                    SetWindowTheme(h, wz(if class == "RICHEDIT50W" { "DarkMode_Explorer" } else { "DarkMode_CFD" }).as_ptr(), std::ptr::null());
                }
                h
            }
        };
        let e = &self.e;
        let when = when_texts(e);
        let (ui, title) = (self.fonts.ui, self.fonts.title);
        let line = ES_AUTOHSCROLL | ro;
        self.c[0] = mk("EDIT", &e.title, line, ID_TITLE, title);
        self.c[1] = mk("EDIT", &when[0], line, 101, ui);
        self.c[2] = mk("EDIT", &when[1], line, 102, ui);
        self.c[3] = mk("EDIT", &when[2], line, 103, ui);
        self.c[4] = mk("EDIT", &when[3], line, 104, ui);
        let combo = CBS_DROPDOWNLIST | WS_VSCROLL;
        self.r[0] = mk("COMBOBOX", "", combo, 108, ui);
        self.r[1] = mk("EDIT", "1", line | ES_NUMBER, 109, ui);
        self.r[2] = mk("COMBOBOX", "", combo, 110, ui);
        self.r[3] = mk("EDIT", "", line, 111, ui);
        self.r[4] = mk("EDIT", "10", line | ES_NUMBER, 112, ui);
        self.r[5] = mk("COMBOBOX", "", combo, 113, ui);
        for n in [tr!("Never"), tr!("On a day"), tr!("After")] {
            unsafe { SendMessageW(self.r[2], CB_ADDSTRING, 0, wz(n).as_ptr() as isize) };
        }
        self.account = mk("COMBOBOX", "", combo, ID_ACCOUNT, ui);
        self.c[5] = mk("COMBOBOX", "", combo, 105, ui);
        self.list_calendars();
        let accounts = self.accounts();
        unsafe {
            for a in &accounts {
                let Some(&i) = self.cals_of(a).first() else { continue };
                SendMessageW(self.account, CB_ADDSTRING, 0, wz(&calendar::owner(&self.cals[i].key).title()).as_ptr() as isize);
            }
            let now = self.calendar();
            SendMessageW(self.account, CB_SETCURSEL, accounts.iter().position(|a| *a == calendar::plugin_of(&now.key)).unwrap_or(0), 0);
            // the names can be longer than the boxes: CB_SETDROPPEDWIDTH
            SendMessageW(self.account, 0x160, self.s(340) as usize, 0);
            SendMessageW(self.c[5], 0x160, self.s(300) as usize, 0);
            if self.readonly {
                EnableWindow(self.account, 0);
                EnableWindow(self.c[5], 0);
            }
        }
        self.c[6] = mk("EDIT", &e.location, line, 106, ui);
        for (i, cue) in [(0, if self.new && self.cals.get(self.cal).is_some_and(|c| c.birthdays) { NAME } else { tr!("Title") }), (6, tr!("Location"))] {
            unsafe { SendMessageW(self.c[i], EM_SETCUEBANNER, 1, wz(cue).as_ptr() as isize) };
        }
        // ES_WANTRETURN: Enter is a new line, not Save
        let style = ES_MULTILINE | 0x1000 | 0x40 /*ES_AUTOVSCROLL*/ | WS_VSCROLL;
        self.rich = has_richedit();
        if self.rich {
            self.c[7] = mk("RICHEDIT50W", "", style, ID_NOTES, ui);
            self.rich = self.c[7] != 0;
        }
        if self.rich {
            let h = self.c[7];
            unsafe {
                SendMessageW(h, EM_EXLIMITTEXT, 0, 256 << 20);
                SendMessageW(h, EM_AUTOURLDETECT, 1, 0);
                // ENM_SELCHANGE, ENM_LINK
                SendMessageW(h, EM_SETEVENTMASK, 0, 0x80000 | 0x0400_0000);
                // room at the edges: EC_LEFTMARGIN | EC_RIGHTMARGIN
                SendMessageW(h, 0xD3, 3, makelong(self.s(8), self.s(8)));
            }
            self.colors();
        } else {
            self.c[7] = mk("EDIT", "", style, ID_NOTES, ui);
        }
        // the notes: ours, or the plugin's
        let cal = self.calendar();
        // (a birthday just sent isn't an event yet)
        let ask = cal.details && self.e.cal != LOCAL && !self.e.remote.is_empty() && !(cal.birthdays && !self.e.repeat.is_empty());
        let doc = if self.e.html.is_empty() { Doc::plain(&self.e.notes) } else { richtext::from_html(&self.e.html) };
        let pictures = self.files.iter().filter(|f| !f.cid.is_empty()).filter_map(|f| Some((format!("cid:{0}", f.cid), std::fs::read(&f.path).ok()?))).collect();
        self.show_notes(doc, pictures);
        if ask {
            self.load = Load::Waiting;
            let e = self.e.clone();
            std::thread::spawn(move || {
                com_init();
                post_box(hwnd, WM_DETAILS, 0, fetch(&e));
            });
        }
        if self.mode == Mode::Series && !ask {
            self.load = Load::Failed(tr!("its calendar isn't there").into());
        }
        self.show_rule();
        self.lock_notes();
        self.layout();
        unsafe {
            SetFocus(self.c[0]);
            if self.new {
                SendMessageW(self.c[0], EM_SETSEL, 0, -1);
            }
        }
    }
    fn lock_notes(&self) {
        let lock = self.readonly || self.load != Load::Done;
        unsafe { SendMessageW(self.c[7], EM_SETREADONLY, lock as usize, 0) };
        if self.mode == Mode::Series {
            for h in self.c[..7].iter().chain(&self.r).chain([&self.account]) {
                unsafe { EnableWindow(*h, !lock as BOOL) };
            }
        }
    }

    // ------------------------------------------------------------------ repeating
    /// Put the rule of the event in the controls.
    fn show_rule(&mut self) {
        self.first = self.e.first_day();
        let rule = Rule::parse(&self.e.repeat, self.first);
        let other = rule.is_none() && !self.e.repeat.is_empty();
        let r = rule.unwrap_or_else(|| Rule::new(Freq::Week, self.first));
        let at = if other { OTHER } else { rule.map_or(0, |r| FREQS.iter().position(|f| f.1 == Some(r.freq)).unwrap_or(0)) };
        self.days = r.days;
        self.days_set = rule.is_some_and(|r| r.freq == Freq::Week && r != Rule { every: r.every, end: r.end, week_start: r.week_start, ..Rule::new(Freq::Week, self.first) });
        let (end, until, times) = match r.end {
            End::Never => (0, None, 10),
            End::Until(d) => (1, Some(d), 10),
            End::Times(n) => (2, None, n),
        };
        unsafe {
            SendMessageW(self.r[0], CB_RESETCONTENT, 0, 0);
            for n in FREQS.iter().map(|f| f.0).chain(other.then_some(tr!("Its own pattern"))) {
                SendMessageW(self.r[0], CB_ADDSTRING, 0, wz(n).as_ptr() as isize);
            }
            SendMessageW(self.r[0], CB_SETCURSEL, at, 0);
            SendMessageW(self.r[2], CB_SETCURSEL, end, 0);
        }
        set_text(self.r[1], &r.every.to_string());
        set_text(self.r[4], &times.to_string());
        set_text(self.r[3], &until.map_or(String::new(), date_text));
        self.show_ways(rule.filter(|r| matches!(r.freq, Freq::Month | Freq::Year)).map(|r| r.by));
    }
    /// The ways to say the first day in its month; `by` is the one to choose.
    fn show_ways(&mut self, by: Option<By>) {
        self.ways = recur::ways(self.first);
        if let Some(b) = by.filter(|b| !self.ways.contains(b)) {
            self.ways.push(b);
        }
        let at = by.and_then(|b| self.ways.iter().position(|w| *w == b)).unwrap_or(0);
        unsafe {
            SendMessageW(self.r[5], CB_RESETCONTENT, 0, 0);
            for w in &self.ways {
                let s = w.words();
                let s = s[..1].to_uppercase() + &s[1..];
                SendMessageW(self.r[5], CB_ADDSTRING, 0, wz(&s).as_ptr() as isize);
            }
            SendMessageW(self.r[5], CB_SETCURSEL, at, 0);
        }
    }
    fn way(&self) -> Option<By> {
        self.ways.get(unsafe { SendMessageW(self.r[5], CB_GETCURSEL, 0, 0) }.max(0) as usize).copied()
    }
    /// The first day was changed: the weekday and the day of the month go with it.
    fn first_changed(&mut self) {
        let Some((y, m, d)) = parse_date(&get_text(self.c[1])) else { return };
        let day = days_from_civil(y, m, d);
        if day == self.first {
            return;
        }
        let kind = |b: &By| match b {
            By::Day(_) => 0,
            By::Nth(-1, _) => 2,
            By::Nth(..) => 1,
        };
        let was = self.way().map(|b| kind(&b));
        self.first = day;
        if !self.days_set {
            self.days = [false; 7];
            self.days[recur::weekday(day)] = true;
        }
        let by = recur::ways(day).into_iter().find(|b| Some(kind(b)) == was);
        self.show_ways(by);
        invalidate(self.hwnd);
    }
    /// The rule in the controls for an event whose first day is `start`: its text, empty when it doesn't repeat.
    fn rule(&self, start: i64) -> Result<String, &'static str> {
        let freq = match self.freq() {
            0 => return Ok(String::new()),
            OTHER => return Ok(self.e.repeat.clone()),
            n => FREQS[n].1.unwrap_or(Freq::Day),
        };
        let every = get_text(self.r[1]).trim().parse::<i64>().ok().filter(|n| (1..=999).contains(n)).ok_or(tr!("Write every how many days, weeks, months or years it repeats: a number from 1 to 999."))?;
        let end = match unsafe { SendMessageW(self.r[2], CB_GETCURSEL, 0, 0) } {
            1 => {
                let (y, m, d) = parse_date(&get_text(self.r[3])).ok_or(tr!("Write the last day it can repeat as year-month-day, like 2027-06-30."))?;
                End::Until(days_from_civil(y, m, d))
            }
            2 => End::Times(get_text(self.r[4]).trim().parse::<i64>().ok().filter(|n| (1..=999).contains(n)).ok_or(tr!("Write how many times it takes place: a number from 1 to 999."))?),
            _ => End::Never,
        };
        if freq == Freq::Week && !self.days.contains(&true) {
            return Err(tr!("Choose at least one day of the week."));
        }
        let mut r = Rule { every, days: self.days, end, ..Rule::new(freq, start) };
        if let Some(by) = self.way().filter(|_| matches!(freq, Freq::Month | Freq::Year)) {
            r.by = by;
        }
        // what the window doesn't show stays as it was
        let old = Rule::parse(&self.e.repeat, self.e.first_day());
        r.week_start = old.map_or((crate::flyouts::first_weekday() as usize + 6) % 7, |o| o.week_start);
        Ok(if old == Some(r) { self.e.repeat.clone() } else { r.text() })
    }
    /// The whole series is here: put it in the window.
    fn show_series(&mut self, e: Event) {
        self.e = Event { uid: self.e.uid.clone(), ..e };
        let e = self.e.clone();
        self.all_day = e.all_day;
        self.tags = e.tags.clone();
        set_text(self.c[0], &e.title);
        set_text(self.c[6], &e.location);
        for (i, t) in when_texts(&e).iter().enumerate() {
            set_text(self.c[i + 1], t);
        }
        self.show_rule();
    }
    fn colors(&self) {
        let t = gfx::theme();
        let mut f = format(CFM_COLOR | CFM_SIZE | CFM_FACE);
        f.color = t.text;
        f.height = 200;
        for (d, s) in f.face.iter_mut().zip("Segoe UI".encode_utf16()) {
            *d = s;
        }
        unsafe {
            SendMessageW(self.c[7], EM_SETBKGNDCOLOR, 0, t.input as isize);
            // SCF_DEFAULT
            SendMessageW(self.c[7], EM_SETCHARFORMAT, 0, &f as *const _ as isize);
        }
    }
    fn show_notes(&mut self, mut d: Doc, pictures: Vec<(String, Vec<u8>)>) {
        if !self.rich {
            if d != Doc::plain(&d.to_plain()) {
                self.lost = vec![tr!("the format of the text")];
            }
            set_text(self.c[7], &d.to_plain().replace('\n', "\r\n"));
            unsafe { SendMessageW(self.c[7], EM_SETMODIFY, 0, 0) };
            return;
        }
        let mut missing = false;
        for im in d.images_mut() {
            let data = richtext::data_uri(&im.src).or_else(|| pictures.iter().find(|p| p.0 == im.src).map(|p| p.1.clone()));
            match data.and_then(usable) {
                Some((data, w, h)) => {
                    im.data = data;
                    if im.w <= 0 || im.h <= 0 {
                        (im.w, im.h) = if im.w > 0 { (im.w, h * im.w / w.max(1)) } else if im.h > 0 { (w * im.h / h.max(1), im.h) } else { (w, h) };
                    }
                }
                // one on the web isn't asked for: that tells its owner who read this, and when
                None => missing = true,
            }
        }
        if missing {
            d.lost.push(tr!("pictures that aren't shown here"));
        }
        let (t, a) = self.rgb();
        let rtf = richtext::to_rtf(&d, t, a, 560);
        stream_in(self.c[7], &rtf, false);
        // the box writes the pictures' bytes in its own way: these are the ones to look for later
        let mut known: Vec<Image> = d.images().filter(|i| !i.data.is_empty()).cloned().collect();
        let back = richtext::from_rtf(&stream_out(self.c[7], false), &[], t, a);
        let seen: Vec<&Image> = back.images().collect();
        if seen.len() == known.len() {
            for (k, s) in known.iter_mut().zip(seen) {
                k.data = s.data.clone();
            }
        }
        self.known = known;
        self.lost = d.lost;
        unsafe { SendMessageW(self.c[7], EM_SETMODIFY, 0, 0) };
    }
    fn rgb(&self) -> (u32, u32) {
        let t = gfx::theme();
        (swap(t.text), swap(t.accent))
    }
    fn modified(&self) -> bool {
        unsafe { SendMessageW(self.c[7], EM_GETMODIFY, 0, 0) != 0 }
    }
    fn arrived(&mut self, mut r: Result<Details, String>) {
        if self.mode == Mode::Series {
            // without the series itself there is nothing to change
            let e = r.as_ref().ok().and_then(|d| Event::from_json(&self.e.cal, d.event.as_ref()?));
            match e {
                Some(e) => self.show_series(e),
                None if r.is_ok() => r = Err(tr!("the plugin didn't give the series").into()),
                None => {}
            }
        }
        match r {
            Ok(d) => {
                self.load = Load::Done;
                let mine = self.e.files.clone();
                let kept = d.files.into_iter().filter(|f| !mine.contains(&FileOp::Remove(f.id.clone()))).collect::<Vec<_>>();
                self.files.splice(0..0, kept);
                self.people = d.people;
                self.join = d.join;
                self.web = d.web;
                // changes not sent yet are newer than what the plugin has
                let html = if self.e.html.is_empty() { d.html } else { Some(self.e.html.clone()) };
                if let Some(h) = html {
                    let mut pictures = d.pictures;
                    pictures.extend(self.files.iter().filter(|f| !f.cid.is_empty() && !f.path.is_empty()).filter_map(|f| Some((format!("cid:{0}", f.cid), std::fs::read(&f.path).ok()?))));
                    self.show_notes(richtext::from_html(&h), pictures);
                }
            }
            Err(e) => {
                warn!("calendar: details of an event: {e}");
                self.load = Load::Failed(e);
            }
        }
        self.lock_notes();
        self.layout();
    }
    fn shown_files(&self) -> Vec<usize> {
        self.files.iter().enumerate().filter(|(_, f)| !(f.inline && !f.cid.is_empty())).map(|x| x.0).collect()
    }
    fn can_attach(&self) -> bool {
        !self.readonly && self.load == Load::Done && self.calendar().attach != Attach::Nothing
    }

    // ------------------------------------------------------------------ places
    fn layout(&mut self) {
        let r = client_rect(self.hwnd);
        let s = |v| sc(v, self.dpi);
        let m = s(18);
        let put = |h: HWND, x: i32, y: i32, w: i32, hh: i32, show: bool| unsafe {
            SetWindowPos(h, 0, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
            ShowWindow(h, if show { SW_SHOWNA } else { SW_HIDE });
        };
        let edge = s(8);
        // inside of the frames that draw() makes: (left, top) of each is this minus the edge
        put(self.c[0], m + edge, s(22), r.right - 2 * (m + edge), s(26), true);
        let y = s(92);
        put(self.c[1], m + edge, y, s(84), s(20), true);
        put(self.c[2], m + s(108) + edge, y, s(50), s(20), !self.all_day);
        let x = m + s(200);
        let bday = self.birthday();
        put(self.c[3], x + edge, y, s(84), s(20), !bday);
        put(self.c[4], x + s(108) + edge, y, s(50), s(20), !self.all_day && !bday);
        if bday {
            put(self.c[2], 0, 0, 0, 0, false);
        }
        // how it repeats
        let on = self.can_repeat();
        let freq = self.freq();
        let some = on && freq > 0 && freq != OTHER;
        let end = unsafe { SendMessageW(self.r[2], CB_GETCURSEL, 0, 0) };
        put(self.r[0], m, s(150), s(130), s(300), on);
        put(self.r[1], m + s(180) + edge, s(153), s(28), s(17), some);
        put(self.r[2], m + s(290), s(150), s(132), s(300), some);
        put(self.r[3], m + s(430) + edge, s(153), s(84), s(17), some && end == 1);
        put(self.r[4], m + s(430) + edge, s(153), s(34), s(17), some && end == 2);
        put(self.r[5], m, s(190), s(230), s(300), some && FREQS[freq].1.is_some_and(|f| matches!(f, Freq::Month | Freq::Year)));
        let dy = s(self.lower());
        let (at, wide, _) = self.columns();
        put(self.account, m, s(150) + dy, s(200), s(300), at > 0);
        put(self.c[5], m + s(at), s(150) + dy, s(wide), s(300), true);
        put(self.c[6], m + edge, s(195) + dy, r.right - 2 * (m + edge), s(20), !bday);
        let mut foot = r.bottom - s(62);
        if !self.people.is_empty() {
            foot -= s(26);
        }
        if self.can_attach() || !self.shown_files().is_empty() {
            foot -= s(40);
        }
        let top = s(272) + dy;
        self.r_notes = gfx::rc(m, top, r.right - m, foot.max(top + s(60)));
        let n = gfx::inflate(&self.r_notes, -1, -1);
        put(self.c[7], n.left, n.top, gfx::width(&n), gfx::height(&n), !bday);
        invalidate(self.hwnd);
    }

    // ------------------------------------------------------------------ drawing
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        let m = s(18);
        self.rects.clear();
        gfx::fill(dc, r, t.surface);
        let frame = |r: &RECT| {
            gfx::round_fill(dc, r, s(4), t.input);
            gfx::round_frame(dc, r, s(4), t.border);
        };
        let field = |h: HWND| {
            let mut q = window_rect(h);
            unsafe {
                let mut p = POINT { x: q.left, y: q.top };
                ScreenToClient(self.hwnd, &mut p);
                let (w, hh) = (gfx::width(&q), gfx::height(&q));
                q = gfx::rcw(p.x, p.y, w, hh);
            }
            gfx::rc(q.left - s(8), q.top - s(6), q.right + s(8), q.bottom + s(6))
        };
        frame(&field(self.c[0]));
        let bday = self.birthday();
        for (i, n) in [(1, if bday { tr!("Day of birth") } else { tr!("Starts") }), (3, tr!("Ends"))] {
            if bday && i == 3 {
                break;
            }
            let f = field(self.c[i]);
            gfx::label(dc, n, &gfx::rc(f.left, f.top - s(20), f.right, f.top - s(2)), t.dim, self.fonts.small);
            frame(&f);
            if !self.all_day && !bday {
                frame(&field(self.c[i + 1]));
            }
        }
        let (at, wide, tags_at) = self.columns();
        let small = self.fonts.small;
        let account_label = |dy: i32| {
            if at > 0 {
                gfx::label(dc, tr!("Account"), &gfx::rcw(m, s(128) + dy, s(200), s(18)), t.dim, small);
            }
        };
        if bday {
            account_label(0);
            gfx::label(dc, tr!("Calendar"), &gfx::rc(m + s(at), s(128), r.right - m, s(146)), t.dim, self.fonts.small);
            let about = tr!("The birthday goes to your contacts, which is where this calendar takes them from: the person is added, or gets the birthday if they are there already. It repeats every year. If you don't know the year of birth, any year will do.\n\nIt can take the calendar a while to show it. To change or delete it later, edit the contact.");
            gfx::text(dc, about, &gfx::rc(m, s(194), r.right - m, r.bottom - s(60)), t.dim, self.fonts.ui, DT_WORDBREAK);
            return self.draw_ends(dc, r);
        }
        frame(&field(self.c[6]));
        frame(&self.r_notes);
        let icons = self.fonts.icon_sm;
        // all day
        let f = field(self.c[3]);
        self.draw_repeat(dc, r, &t);
        let dy = s(self.lower());
        let b = gfx::rcw(m + s(400), f.top, s(110), f.bottom - f.top);
        self.hover(dc, &b, Hot::AllDay, &t);
        let k = gfx::rcw(b.left + s(8), (b.top + b.bottom) / 2 - s(8), s(16), s(16));
        if self.all_day {
            gfx::round_fill(dc, &k, s(3), t.accent);
            gfx::glyph(dc, icons, g::CHECK, &k, t.accent_text);
        } else {
            gfx::round_frame(dc, &k, s(3), t.dim);
        }
        gfx::label(dc, tr!("All day"), &gfx::rc(k.right + s(8), b.top, b.right, b.bottom), t.text, self.fonts.ui);
        // calendar and tags
        let cal = self.calendar();
        // which account the event is of, or goes to
        let who = calendar::owner(&cal.key).account;
        let head = if who.is_empty() || at > 0 { tr!("Calendar").to_string() } else { tf!("Calendar of {0}", who) };
        account_label(dy);
        gfx::label(dc, &head, &gfx::rcw(m + s(at), s(128) + dy, s(wide), s(18)), t.dim, self.fonts.small);
        if !cal.tags.is_empty() || !self.tags.is_empty() {
            let x0 = m + s(tags_at);
            gfx::label(dc, if cal.one_tag { tr!("Color") } else { tr!("Tags") }, &gfx::rc(x0, s(128) + dy, r.right, s(146) + dy), t.dim, self.fonts.small);
            let mut x = x0;
            for (i, name) in self.tags.clone().iter().enumerate() {
                let col = cal.tags.iter().find(|x| x.0 == *name).and_then(|x| calendar::parse_color(&x.1)).unwrap_or(t.dim);
                let w = gfx::measure(dc, self.fonts.small, name) + s(if self.readonly { 32 } else { 50 });
                if x + w > r.right - m - s(40) {
                    gfx::label(dc, &format!("+{}", self.tags.len() - i), &gfx::rcw(x, s(150) + dy, s(30), s(28)), t.dim, self.fonts.small);
                    x += s(32);
                    break;
                }
                let b = gfx::rcw(x, s(151) + dy, w, s(26));
                gfx::round_fill(dc, &b, s(13), gfx::blend(col, t.surface, 0.3));
                gfx::round_fill(dc, &gfx::rcw(b.left + s(10), b.top + s(8), s(10), s(10)), s(5), col);
                gfx::label(dc, name, &gfx::rc(b.left + s(25), b.top, b.right - s(4), b.bottom), t.text, self.fonts.small);
                if !self.readonly {
                    let k = gfx::rcw(b.right - s(24), b.top + s(3), s(20), s(20));
                    self.hover(dc, &k, Hot::Untag(i), &t);
                    gfx::glyph(dc, icons, g::CLOSE, &k, t.dim);
                }
                x += w + s(6);
            }
            if !self.readonly {
                let b = gfx::rcw(x, s(150) + dy, s(28), s(28));
                self.hover(dc, &b, Hot::Tags, &t);
                gfx::glyph(dc, icons, if cal.one_tag && !self.tags.is_empty() { g::CHEVRON_DOWN } else { g::ADD }, &b, t.accent);
            }
        }
        // the buttons of the notes
        let y = s(234) + dy;
        let live = !self.readonly && self.load == Load::Done;
        let mut x = m;
        if self.rich && live && cal.details {
            let (cf, pf) = self.at_caret();
            let on = |b: u32| cf.effects & b != 0;
            let items = [(Hot::Bold, "B", on(CFM_BOLD)), (Hot::Italic, "I", on(CFM_ITALIC)), (Hot::Underline, "U", on(CFM_UNDERLINE)), (Hot::Strike, "S", on(CFM_STRIKEOUT)), (Hot::Bullets, "\u{E8FD}", pf == 1), (Hot::Numbers, "1.", pf == 2), (Hot::Color, "\u{E790}", false), (Hot::Link, "\u{E71B}", false), (Hot::Picture, "\u{EB9F}", false)];
            for (hot, ch, down) in items {
                if hot == Hot::Picture && !cal.pictures {
                    continue;
                }
                let b = gfx::rcw(x, y, s(32), s(30));
                if down {
                    gfx::round_fill(dc, &b, s(4), t.press);
                }
                self.hover(dc, &b, hot, &t);
                let c = ch.chars().next().unwrap_or(' ');
                if c as u32 > 0xE000 {
                    gfx::glyph(dc, self.fonts.icon, c, &b, t.text);
                } else {
                    let font = if matches!(hot, Hot::Bold) { self.fonts.bold } else { self.fonts.ui };
                    gfx::text(dc, ch, &b, t.text, font, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                    // a line under U and through S; I leans by its own line
                    let mid = (b.left + b.right) / 2;
                    match hot {
                        Hot::Underline => gfx::hline(dc, mid - s(5), mid + s(5), b.bottom - s(7), t.text),
                        Hot::Strike => gfx::hline(dc, mid - s(6), mid + s(6), (b.top + b.bottom) / 2 + 1, t.text),
                        _ => {}
                    }
                }
                x += s(34);
            }
        } else {
            let note = match &self.load {
                Load::Waiting if self.mode == Mode::Series => tr!("Getting the whole series...").into(),
                Load::Failed(e) if self.mode == Mode::Series => tf!("The series can't be changed now: {0}", e),
                Load::Waiting => tr!("Getting the notes and attachments...").into(),
                Load::Failed(e) => tf!("The notes can't be changed now: {0}", e),
                Load::Done => tr!("Notes").to_string(),
            };
            gfx::label(dc, &note, &gfx::rc(m, y, r.right - m - s(150), y + s(30)), t.dim, self.fonts.small);
        }
        // the meeting, at the right of them
        let mut x = r.right - m;
        for (url, hot, name) in [(&self.join, Hot::Join, tr!("Join the meeting")), (&self.web, Hot::Web, tr!("Open in browser"))] {
            if !url.is_empty() {
                let w = gfx::measure(dc, self.fonts.ui, name) + s(20);
                let b = gfx::rcw(x - w, y, w, s(30));
                if self.hot == hot {
                    gfx::round_fill(dc, &b, s(4), t.hover);
                }
                gfx::text(dc, name, &b, t.accent, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                self.rects.push((b, hot));
                x -= w + s(4);
            }
        }
        // attachments
        let mut y = self.r_notes.bottom + s(8);
        let list = self.shown_files();
        if self.can_attach() || !list.is_empty() {
            let mut x = m;
            if self.can_attach() {
                let name = if cal.attach == Attach::Links { tr!("Attach a link") } else { tr!("Attach a file") };
                let w = gfx::measure(dc, self.fonts.ui, name) + s(42);
                let b = gfx::rcw(x, y, w, s(30));
                self.hover(dc, &b, Hot::Attach, &t);
                gfx::glyph(dc, icons, '\u{E723}', &gfx::rcw(b.left + s(8), b.top, s(20), s(30)), t.accent);
                gfx::label(dc, name, &gfx::rc(b.left + s(34), b.top, b.right, b.bottom), t.text, self.fonts.ui);
                x += w + s(8);
            }
            for (n, i) in list.iter().enumerate() {
                let a = self.files[*i].clone();
                let text = if a.size > 0 { format!("{}  {}", a.name, fmt_size(a.size)) } else { a.name.clone() };
                let drop = self.can_attach();
                let w = (gfx::measure(dc, self.fonts.small, &text) + s(if drop { 46 } else { 24 })).min(s(230));
                if x + w > r.right - m - if n + 1 < list.len() { s(40) } else { 0 } {
                    gfx::label(dc, &format!("+{}", list.len() - n), &gfx::rcw(x, y, s(40), s(30)), t.dim, self.fonts.small);
                    break;
                }
                let b = gfx::rcw(x, y, w, s(30));
                gfx::round_fill(dc, &b, s(4), if self.hot == Hot::File(*i) { t.hover } else { t.input });
                gfx::round_frame(dc, &b, s(4), t.border);
                self.rects.push((b, Hot::File(*i)));
                gfx::label(dc, &text, &gfx::rc(b.left + s(10), b.top, b.right - s(if drop { 30 } else { 8 }), b.bottom), t.text, self.fonts.small);
                if drop {
                    let k = gfx::rcw(b.right - s(27), b.top + s(4), s(22), s(22));
                    self.hover(dc, &k, Hot::Drop(*i), &t);
                    gfx::glyph(dc, icons, g::CLOSE, &k, t.dim);
                }
                x += w + s(6);
            }
            y += s(40);
        }
        if !self.people.is_empty() {
            gfx::glyph(dc, icons, g::USER, &gfx::rcw(m, y - s(4), s(20), s(26)), t.dim);
            gfx::label(dc, &self.people, &gfx::rc(m + s(26), y - s(4), r.right - m, y + s(22)), t.dim, self.fonts.small);
        }
        self.draw_ends(dc, r);
    }
    /// The lines about repeating.
    fn draw_repeat(&mut self, dc: HDC, r: &RECT, t: &gfx::Theme) {
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        let m = s(18);
        if let Some(n) = self.repeat_note() {
            return gfx::label(dc, n, &gfx::rc(m, s(126), r.right - m, s(148)), t.dim, self.fonts.small);
        }
        if !self.can_repeat() {
            return;
        }
        let small = self.fonts.small;
        gfx::label(dc, tr!("Repeats"), &gfx::rc(m, s(128), m + s(130), s(146)), t.dim, small);
        let freq = self.freq();
        if freq == OTHER {
            return gfx::label(dc, tr!("It repeats in a way that can't be shown here, and that stays as it is."), &gfx::rc(m, s(188), r.right - m, s(216)), t.dim, small);
        }
        let Some(f) = FREQS.get(freq).and_then(|f| f.1) else { return };
        let ui = self.fonts.ui;
        let frame = |r: RECT| {
            gfx::round_fill(dc, &r, s(4), t.input);
            gfx::round_frame(dc, &r, s(4), t.border);
        };
        let (a, b) = (s(147), s(176));
        gfx::label(dc, "every", &gfx::rc(m + s(140), a, m + s(178), b), t.text, ui);
        frame(gfx::rcw(m + s(180), a, s(44), b - a));
        let many = get_text(self.r[1]).trim() != "1";
        let unit = match f { Freq::Day => "day", Freq::Week => "week", Freq::Month => "month", Freq::Year => "year" };
        gfx::label(dc, &format!("{unit}{}", if many { "s" } else { "" }), &gfx::rc(m + s(231), a, m + s(288), b), t.text, ui);
        gfx::label(dc, tr!("Stops"), &gfx::rc(m + s(290), s(128), r.right, s(146)), t.dim, small);
        match unsafe { SendMessageW(self.r[2], CB_GETCURSEL, 0, 0) } {
            1 => frame(gfx::rcw(m + s(430), a, s(100), b - a)),
            2 => {
                frame(gfx::rcw(m + s(430), a, s(50), b - a));
                gfx::label(dc, "times", &gfx::rc(m + s(487), a, r.right - m, b), t.text, ui);
            }
            _ => {}
        }
        if f == Freq::Day {
            return;
        }
        if f == Freq::Week {
            // from the first day of the week here (0 = Sunday there, Monday in our rules)
            let first = crate::flyouts::first_weekday();
            for i in 0..7 {
                let dow = (first + i) % 7;
                let k = (dow as usize + 6) % 7;
                let b = gfx::rcw(m + i * s(34), s(188), s(30), s(28));
                let on = self.days[k];
                if on {
                    gfx::round_fill(dc, &b, s(4), t.accent);
                    self.rects.push((b, Hot::Day(k)));
                } else {
                    gfx::round_frame(dc, &b, s(4), t.border);
                    self.hover(dc, &b, Hot::Day(k), t);
                }
                gfx::text(dc, &crate::flyouts::day_abbrev(dow), &b, if on { t.accent_text } else { t.text }, small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            }
        }
        // what all of it means
        let words = match self.rule(self.first) {
            Ok(text) => Rule::parse(&text, self.first).map(|r| r.words()).unwrap_or_default(),
            Err(_) => String::new(),
        };
        gfx::text(dc, &words, &gfx::rc(m + s(246), s(186), r.right - m, s(220)), t.dim, small, DT_WORDBREAK);
    }
    /// Save, Cancel, Delete
    fn draw_ends(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        let dpi = self.dpi;
        let s = |v| sc(v, dpi);
        let m = s(18);
        let icons = self.fonts.icon_sm;
        let y = r.bottom - s(48);
        let mut x = r.right - m;
        let ends: &[(Hot, &str)] = if self.readonly { &[(Hot::Cancel, tr!("Close"))] } else { &[(Hot::Cancel, tr!("Cancel")), (Hot::Save, tr!("Save"))] };
        for &(hot, name) in ends {
            let b = gfx::rcw(x - s(100), y, s(100), s(32));
            let main = hot == Hot::Save;
            gfx::round_fill(dc, &b, s(4), if main { if self.hot == hot { gfx::blend(t.accent, t.text, 0.88) } else { t.accent } } else if self.hot == hot { t.hover } else { t.input });
            if !main {
                gfx::round_frame(dc, &b, s(4), t.border);
            }
            gfx::text(dc, name, &b, if main { t.accent_text } else { t.text }, if main { self.fonts.bold } else { self.fonts.ui }, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            self.rects.push((b, hot));
            x -= s(108);
        }
        if !self.new && !self.readonly {
            let b = gfx::rcw(m, y, s(90), s(32));
            self.hover(dc, &b, Hot::Delete, &t);
            gfx::glyph(dc, icons, g::DELETE, &gfx::rcw(b.left + s(8), y, s(20), s(32)), t.danger);
            gfx::label(dc, tr!("Delete"), &gfx::rc(b.left + s(34), y, b.right, y + s(32)), t.danger, self.fonts.ui);
        }
    }
    fn hover(&mut self, dc: HDC, b: &RECT, hot: Hot, t: &gfx::Theme) {
        if self.readonly {
            return;
        }
        if self.hot == hot {
            gfx::round_fill(dc, b, self.s(4), t.hover);
        }
        self.rects.push((*b, hot));
    }

    // ------------------------------------------------------------------ the notes
    fn at_caret(&self) -> (CharFormat, u16) {
        let mut f = format(0);
        let mut p: ParaFormat = unsafe { std::mem::zeroed() };
        p.size = std::mem::size_of::<ParaFormat>() as u32;
        unsafe {
            SendMessageW(self.c[7], EM_GETCHARFORMAT, 1, &mut f as *mut _ as isize);
            SendMessageW(self.c[7], EM_GETPARAFORMAT, 0, &mut p as *mut _ as isize);
        }
        f.effects &= f.mask;
        (f, p.numbering)
    }
    fn toggle(&self, bit: u32) {
        let mut f = format(bit);
        f.effects = if self.at_caret().0.effects & bit != 0 { 0 } else { bit };
        // SCF_SELECTION
        unsafe { SendMessageW(self.c[7], EM_SETCHARFORMAT, 1, &f as *const _ as isize) };
    }
    fn number(&self, n: u16) {
        let mut p: ParaFormat = unsafe { std::mem::zeroed() };
        p.size = std::mem::size_of::<ParaFormat>() as u32;
        // PFM_NUMBERING | PFM_OFFSET | PFM_STARTINDENT
        p.mask = 0x20 | 4 | 1;
        if self.at_caret().1 != n {
            p.numbering = n;
            p.offset = 300;
        }
        unsafe { SendMessageW(self.c[7], EM_SETPARAFORMAT, 0, &p as *const _ as isize) };
    }
    fn insert(&self, d: &Doc) {
        let (t, a) = self.rgb();
        stream_in(self.c[7], &richtext::to_rtf(d, t, a, 560), true);
        unsafe {
            SendMessageW(self.c[7], EM_SETMODIFY, 1, 0);
            SetFocus(self.c[7]);
        }
    }
    fn insert_picture(&self, data: Vec<u8>, name: &str) {
        let Some((data, w, h)) = usable(data) else { return dialogs::error(self.hwnd, tr!("This picture can't be read.")) };
        let im = Image { alt: name.into(), w, h, data, ..Default::default() };
        self.insert(&Doc { blocks: vec![richtext::Block { pieces: vec![richtext::Piece::Image(im)], ..Default::default() }], lost: vec![] });
    }
    fn read_notes(&self) -> Doc {
        if !self.rich {
            return Doc::plain(&get_text(self.c[7]));
        }
        let (t, a) = self.rgb();
        richtext::from_rtf(&stream_out(self.c[7], false), &self.known, t, a)
    }
    /// The address of the link in these characters.
    fn link_at(&self, range: [i32; 2]) -> Option<String> {
        let h = self.c[7];
        let mut old = [0i32; 2];
        let rtf = unsafe {
            SendMessageW(h, EM_EXGETSEL, 0, old.as_mut_ptr() as isize);
            SendMessageW(h, EM_EXSETSEL, 0, range.as_ptr() as isize);
            let r = stream_out(h, true);
            SendMessageW(h, EM_EXSETSEL, 0, old.as_ptr() as isize);
            r
        };
        let d = richtext::from_rtf(&rtf, &[], 0, 0);
        let found = d.blocks.iter().flat_map(|b| &b.pieces).find_map(|p| match p {
            richtext::Piece::Text(_, s) if !s.link.is_empty() => Some(s.link.clone()),
            _ => None,
        });
        found.or_else(|| Some(d.to_plain()))
    }

    // ------------------------------------------------------------------ actions
    fn click(&mut self, hot: Hot) {
        let hwnd = self.hwnd;
        match hot {
            Hot::None => {}
            Hot::AllDay => {
                self.all_day = !self.all_day;
                self.layout();
            }
            Hot::Day(i) => {
                if self.mode != Mode::Series || self.load == Load::Done {
                    self.days[i] = !self.days[i];
                    self.days_set = true;
                }
            }
            Hot::Untag(i) => {
                if i < self.tags.len() {
                    self.tags.remove(i);
                }
            }
            Hot::Tags => {
                let cal = self.calendar();
                let mut names: Vec<String> = cal.tags.iter().map(|t| t.0.clone()).collect();
                names.extend(self.tags.iter().filter(|t| !cal.tags.iter().any(|x| x.0 == **t)).cloned());
                let menu = Menu::new();
                for (i, n) in names.iter().enumerate() {
                    menu.check(i + 1, &n.replace('&', "&&"), self.tags.contains(n));
                }
                let p = cursor_pos();
                if let Some(n) = menu.show(hwnd, p.x, p.y).checked_sub(1).and_then(|i| names.get(i)) {
                    if self.tags.contains(n) {
                        self.tags.retain(|t| t != n);
                    } else {
                        if cal.one_tag {
                            self.tags.clear();
                        }
                        self.tags.push(n.clone());
                    }
                }
            }
            Hot::Bold => self.toggle(CFM_BOLD),
            Hot::Italic => self.toggle(CFM_ITALIC),
            Hot::Underline => self.toggle(CFM_UNDERLINE),
            Hot::Strike => self.toggle(CFM_STRIKEOUT),
            Hot::Bullets => self.number(1),
            Hot::Numbers => self.number(2),
            Hot::Color => {
                const COLORS: [(&str, u32); 8] = [("Normal", 0), ("Red", 0xD13438), ("Orange", 0xCA5010), ("Yellow", 0xC19C00), ("Green", 0x10893E), ("Blue", 0x2B88D8), ("Purple", 0x8764B8), ("Gray", 0x7A7574)];
                let menu = Menu::new();
                COLORS.iter().enumerate().for_each(|(i, c)| _ = menu.item(i + 1, c.0));
                let p = cursor_pos();
                if let Some(c) = menu.show(hwnd, p.x, p.y).checked_sub(1).and_then(|i| COLORS.get(i)) {
                    let mut f = format(CFM_COLOR);
                    f.color = if c.1 == 0 { gfx::theme().text } else { swap(c.1) };
                    unsafe { SendMessageW(self.c[7], EM_SETCHARFORMAT, 1, &f as *const _ as isize) };
                }
            }
            Hot::Link => {
                let (t, a) = self.rgb();
                let picked = richtext::from_rtf(&stream_out(self.c[7], true), &[], t, a).to_plain();
                let fields = vec![dialogs::Field::text(tr!("Address"), "https://"), dialogs::Field::text(tr!("Text"), picked.lines().next().unwrap_or(""))];
                let Some(v) = dialogs::form(hwnd, tr!("Link"), "", fields, tr!("Insert")) else { return };
                let (mut url, text) = (v[0].text().trim().to_string(), v[1].text());
                if url.is_empty() || url == "https://" {
                    return;
                }
                if url.contains('@') && !url.contains(':') {
                    url = format!("mailto:{0}", url);
                } else if !url.contains(':') {
                    url = format!("https://{url}");
                }
                let shown = if text.trim().is_empty() { url.clone() } else { text };
                let st = richtext::Style { link: url, ..Default::default() };
                self.insert(&Doc { blocks: vec![richtext::Block { pieces: vec![richtext::Piece::Text(shown, st)], ..Default::default() }], lost: vec![] });
            }
            Hot::Picture => {
                for f in crate::cpanel::pick_files(hwnd, tr!("Picture"), Some(crate::cpanel::IMAGES), true) {
                    match std::fs::read(&f) {
                        Ok(b) => self.insert_picture(b, file_name(&f)),
                        Err(e) => dialogs::error(hwnd, &format!("{}: {e}", file_name(&f))),
                    }
                }
            }
            Hot::Attach if self.calendar().attach == Attach::Links => {
                let fields = vec![dialogs::Field::text(tr!("Address (a file in Google Drive: its Share > Copy link)"), "https://"), dialogs::Field::text(tr!("Name"), "")];
                let Some(v) = dialogs::form(hwnd, tr!("Attach a link"), "", fields, tr!("Attach")) else { return };
                let url = v[0].text().trim().to_string();
                if !url.starts_with("https://") || url.len() < 12 {
                    return dialogs::error(hwnd, tr!("The address has to start with https://"));
                }
                let name = Some(v[1].text().trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| url[8..].chars().take(40).collect());
                self.files.push(Att { name, url, ..Default::default() });
                self.layout();
            }
            Hot::Attach => {
                for f in crate::cpanel::pick_files(hwnd, tr!("Attach a file"), Some((tr!("All files"), "*.*")), true) {
                    let size = std::fs::metadata(&f).map_or(0, |m| m.len());
                    if size > 150 << 20 {
                        dialogs::error(hwnd, &tf!("{0} is too big: 150 MB at most.", file_name(&f)));
                        continue;
                    }
                    self.files.push(Att { name: file_name(&f).into(), size, path: f, ..Default::default() });
                }
                self.layout();
            }
            Hot::Drop(i) => {
                if i < self.files.len() {
                    let f = self.files.remove(i);
                    self.removed.push(f);
                }
                self.layout();
            }
            Hot::File(i) => self.open_file(i),
            Hot::Join => _ = shell_exec(hwnd, &self.join, "", None, None),
            Hot::Web => _ = shell_exec(hwnd, &self.web, "", None, None),
            Hot::Delete => {
                let all = self.mode == Mode::Series || self.mode == Mode::Whole && !self.from.repeat.is_empty();
                let what = if all { tr!("Delete all the days of ") } else if self.mode == Mode::Day { tr!("Delete only this day of ") } else { "Delete " };
                if dialogs::confirm(hwnd, tr!("Delete event"), &format!("{what}\u{201c}{}\u{201d}?", if self.e.title.is_empty() { tr!("(No title)") } else { &self.e.title })) {
                    calendar::delete(&self.from, if all { Which::All } else { Which::One });
                    *self.result.borrow_mut() = Some(true);
                }
            }
            Hot::Save => self.save(),
            Hot::Cancel => {
                let changed = !self.readonly && (self.modified() || get_text(self.c[0]) != self.e.title);
                if !changed || dialogs::confirm(hwnd, tr!("Event"), tr!("Close without saving the changes?")) {
                    *self.result.borrow_mut() = Some(false);
                }
            }
        }
        invalidate(hwnd);
    }
    fn open_file(&self, i: usize) {
        let Some(f) = self.files.get(i).cloned() else { return };
        let hwnd = self.hwnd;
        if !f.url.is_empty() {
            if f.url.starts_with("https://") || f.url.starts_with("http://") {
                shell_exec(hwnd, &f.url, "", None, None);
            }
            return;
        }
        if !f.path.is_empty() {
            crate::fileops::open_file(hwnd, &f.path);
            return;
        }
        let e = self.e.clone();
        std::thread::spawn(move || {
            let r = (|| {
                let (plugin, cal) = split_key(&e.cal).ok_or(tr!("no plugin"))?;
                let path = format!(r"{}\{}", scratch(), file_safe(&f.name));
                let p = Json::obj(vec![("calendar", cal.into()), ("event", e.remote.clone().into()), ("id", f.id.clone().into()), ("path", path.clone().into())]);
                crate::plugins::call(plugin, "calendar.attachment", p, Duration::from_secs(600))?;
                // it came from someone else: Windows checks it before a program in it runs
                let _ = std::fs::write(format!("{path}:Zone.Identifier"), "[ZoneTransfer]\r\nZoneId=3\r\n");
                Ok::<_, String>(path)
            })();
            post_box(hwnd, WM_OPENED, 0, r);
        });
    }
    fn save(&mut self) {
        let hwnd = self.hwnd;
        let v: Vec<String> = self.c[..7].iter().map(|&h| get_text(h)).collect();
        let warn = |t: &str| _ = message_box(hwnd, t, tr!("Calendar"), MB_ICONWARNING);
        if self.mode == Mode::Series && self.load != Load::Done {
            return warn(if self.load == Load::Waiting { tr!("Wait a moment: the series is still being read.") } else { tr!("The series couldn't be read, so it can't be changed now. Close this window and try again.") });
        }
        if self.birthday() {
            return self.save_birthday(&v[0], &v[1]);
        }
        let start_d = parse_date(&v[1]);
        let end_d = if v[3].trim().is_empty() { start_d } else { parse_date(&v[3]) };
        let (Some((y, m, d)), Some((y2, m2, d2))) = (start_d, end_d) else { return warn(tr!("Write the dates as year-month-day, like 2026-12-24.")) };
        // the first day it repeats on, which can be later than the one written
        let day = days_from_civil(y, m, d);
        let repeat = match self.rule(day) {
            Ok(r) => r,
            Err(why) => return warn(why),
        };
        let wait = match Rule::parse(&repeat, day) {
            Some(r) => match r.first(day) {
                Some(f) => f - day,
                None => return warn(tr!("It would never take place: the last day is before the first one.")),
            },
            None => 0,
        };
        let later = |(y, m, d)| civil_from_days(days_from_civil(y, m, d) + wait);
        let ((y, m, d), (y2, m2, d2)) = (later((y, m, d)), later((y2, m2, d2)));
        let mut e = self.e.clone();
        e.repeat = repeat;
        if self.all_day {
            e.start = days_from_civil(y, m, d) * 86400;
            e.end = (days_from_civil(y2, m2, d2) + 1) * 86400;
        } else {
            let (Some((h, mi)), Some((h2, mi2))) = (parse_clock(&v[2]), parse_clock(&v[4])) else { return warn(tr!("Write the times as hours:minutes, like 09:30 or 17:00.")) };
            e.start = local_to_unix(y, m, d, h, mi);
            e.end = local_to_unix(y2, m2, d2, h2, mi2);
        }
        if e.end < e.start {
            return warn(tr!("The event ends before it starts."));
        }
        e.all_day = self.all_day;
        e.title = v[0].trim().to_string();
        e.location = v[6].trim().to_string();
        let cal = self.calendar();
        let moved = !self.new && cal.key != self.e.cal;
        if moved {
            if self.load == Load::Waiting {
                return warn(tr!("Wait a moment: the notes and attachments of this event are still being read."));
            }
        }
        let mut stays = vec![];
        if !e.repeat.is_empty() && !cal.repeat && (moved || self.new) {
            stays.push(tr!("its repetition"));
            e.repeat.clear();
        }
        if moved && !e.skip.is_empty() {
            stays.push(tr!("which days were deleted or changed on their own"));
            e.skip.clear();
        }
        if moved || self.new {
            // a moved event is made again in the other calendar, with what we can send there
            let goes = |f: &Att| if f.url.is_empty() { !f.path.is_empty() && cal.attach == Attach::Files } else { cal.attach == Attach::Links };
            if self.shown_files().iter().any(|&i| !goes(&self.files[i])) {
                stays.push(tr!("its attachments"));
            }
            if self.rich && !cal.pictures && self.read_notes().images().next().is_some() {
                stays.push(tr!("the pictures in its notes"));
            }
        }
        if moved {
            if !self.people.is_empty() || !self.join.is_empty() {
                stays.push(tr!("its guests and meeting link"));
            }
            if matches!(self.load, Load::Failed(_)) {
                stays.push(tr!("the format and pictures of its notes, and any attachments and guests"));
            }
        }
        if !stays.is_empty() && !dialogs::confirm(hwnd, tr!("Calendar"), &tf!("“{0}” can't take everything in this event. Saving it there loses {1}. Save it anyway?", cal.name, stays.join(" and "))) {
            return;
        }
        e.cal = cal.key.clone();
        let edit = |e: &mut Event, what: &str| {
            if !e.edited.iter().any(|x| x == what) {
                e.edited.push(what.into());
            }
        };
        let repeats = !e.repeat.is_empty() || !self.e.repeat.is_empty();
        if repeats && (self.new || moved || (e.start, e.end, e.all_day, &e.repeat) != (self.e.start, self.e.end, self.e.all_day, &self.e.repeat)) {
            // sending the times of a series again undoes what was changed on single days
            edit(&mut e, "when");
        }
        if self.tags != self.e.tags || moved {
            // another calendar has other tags
            e.tags = if moved && cal.one_tag { self.tags.iter().filter(|t| cal.tags.iter().any(|x| x.0 == **t)).take(1).cloned().collect() } else { self.tags.clone() };
            e.color = e.tags.iter().find_map(|t| cal.tags.iter().find(|x| x.0 == *t)).map(|x| x.1.clone()).unwrap_or_default();
            edit(&mut e, "tags");
        }
        if e.uid.is_empty() {
            e.uid = calendar::new_uid();
        }
        let local = cal.key == LOCAL;
        let dir = calendar::files_dir(&e.uid);
        let mut ops: Vec<FileOp> = if moved || self.new {
            vec![]
        } else {
            // without those that were sent while this window was open
            let left = calendar::files_to_send(&self.e.uid);
            self.e.files.iter().filter(|f| left.contains(f)).cloned().collect()
        };
        let changed = self.modified();
        if changed || self.new || moved {
            let mut doc = self.read_notes();
            for l in &self.lost {
                if !doc.lost.contains(l) {
                    doc.lost.push(l);
                }
            }
            if changed && !doc.lost.is_empty() && !dialogs::confirm(hwnd, tr!("Notes"), &tf!("The notes have something this window can't keep: {0}. Saving your changes to the notes removes it.\n\nSave them?", doc.lost.join(", "))) {
                return;
            }
            e.notes = doc.to_plain();
            // the pictures: new ones become files next to the event
            for (i, im) in doc.images_mut().enumerate() {
                let known = !moved && !im.src.is_empty();
                if known || !cal.pictures {
                    continue;
                }
                let ext = if im.data.starts_with(&[0xFF, 0xD8]) { "jpg" } else { "png" };
                let name = format!("picture-{0}-{1}.{2}", format!("{:x}", calendar::now()), i, ext);
                if let Err(why) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(format!(r"{dir}\{name}"), &im.data)) {
                    return dialogs::error(hwnd, &tf!("The picture couldn't be saved: {0}", why));
                }
                im.src = format!("cid:{0}", name);
                if !local {
                    ops.push(FileOp::Add { path: format!(r"{dir}\{name}"), name: name.clone(), cid: name });
                }
            }
            if !cal.pictures {
                doc.blocks.iter_mut().for_each(|b| b.pieces.retain(|p| !matches!(p, richtext::Piece::Image(_))));
            }
            e.html = if cal.details && !doc.blocks.is_empty() { richtext::to_html(&doc) } else { String::new() };
            // pictures that were taken out of the notes
            if !moved {
                for f in self.files.iter().filter(|f| f.inline && !f.cid.is_empty() && !e.html.contains(&format!("cid:{}\"", f.cid))) {
                    self.removed.push(f.clone());
                }
            }
            edit(&mut e, "notes");
        }
        // attachments: into our folder now, so that they can be sent later whatever happens to the original
        for f in self.files.iter().filter(|f| moved || f.id.is_empty()) {
            if !f.url.is_empty() {
                if cal.attach == Attach::Links && !ops.iter().any(|o| matches!(o, FileOp::Link { url, .. } if *url == f.url)) {
                    ops.push(FileOp::Link { url: f.url.clone(), name: f.name.clone() });
                }
                continue;
            }
            let ours = !moved && f.path.starts_with(&dir);
            if f.path.is_empty() || f.inline || ours || cal.attach != Attach::Files {
                continue;
            }
            let _ = std::fs::create_dir_all(&dir);
            let safe = file_safe(&f.name);
            let (stem, ext) = split_ext(&safe);
            let dot = if ext.is_empty() || ext.starts_with('.') { "" } else { "." };
            // moved from this PC: it's in our folder already
            let to = if f.path.starts_with(&dir) { f.path.clone() } else { String::new() };
            let to = Some(to).filter(|t| !t.is_empty()).or_else(|| (0..).map(|n| if n == 0 { format!(r"{dir}\{safe}") } else { format!(r"{dir}\{stem} ({n}){dot}{ext}") }).find(|p| !path_exists(p))).unwrap_or_default();
            if !same_path(&f.path, &to) {
                if let Err(why) = std::fs::copy(&f.path, &to) {
                    return dialogs::error(hwnd, &tf!("{0} couldn't be attached: {1}", f.name, why));
                }
            }
            if !local {
                ops.push(FileOp::Add { path: to, name: f.name.clone(), cid: String::new() });
            }
        }
        if !moved {
            for f in &self.removed {
                if !f.path.is_empty() && f.path.starts_with(&dir) {
                    let _ = std::fs::remove_file(&f.path);
                    ops.retain(|o| !matches!(o, FileOp::Add { path, .. } if *path == f.path));
                } else if !f.id.is_empty() && !local {
                    ops.push(FileOp::Remove(f.id.clone()));
                } else {
                    ops.retain(|o| !matches!(o, FileOp::Link { url, .. } if *url == f.url));
                }
            }
        }
        if moved {
            // the pictures of the notes were written again above
            for f in self.files.iter().filter(|f| f.inline && f.path.starts_with(&dir)) {
                let _ = std::fs::remove_file(&f.path);
            }
        }
        e.has_files = self.files.iter().any(|f| !f.inline);
        e.files = ops;
        match self.mode {
            Mode::Series => calendar::put_series(e, &self.e),
            Mode::Day if !self.from.repeat.is_empty() => {
                // it leaves its series and is an event of its own
                calendar::put(e);
                calendar::delete(&self.from, Which::One);
            }
            _ => calendar::put(e),
        }
        *self.result.borrow_mut() = Some(true);
    }
    fn save_birthday(&mut self, name: &str, day: &str) {
        let hwnd = self.hwnd;
        let warn = |t: &str| _ = message_box(hwnd, t, tr!("Calendar"), MB_ICONWARNING);
        let Some((y, m, d)) = parse_date(day) else { return warn(tr!("Write the day as year-month-day, like 1990-12-24.")) };
        if name.trim().is_empty() {
            return warn(tr!("Write the name of the person."));
        }
        let more = self.modified() || !self.files.is_empty() || !self.tags.is_empty() || !get_text(self.c[6]).trim().is_empty();
        if more && !dialogs::confirm(hwnd, tr!("Calendar"), tr!("A birthday keeps only the name and the day, not the notes, place, tags or attachments you added. Save it anyway?")) {
            return;
        }
        calendar::put(calendar::birthday(&self.calendar().key, name.trim(), days_from_civil(y, m, d)));
        *self.result.borrow_mut() = Some(true);
    }
}
const NAME: &str = "Name of the person";
fn date_text(day: i64) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}
/// First day, its time, last day, its time, as they're typed.
fn when_texts(e: &Event) -> [String; 4] {
    if e.all_day {
        let (a, b) = e.days();
        return [date_text(a), "09:00".into(), date_text(b), "10:00".into()];
    }
    let day = |t: i64| {
        let (y, m, d, h, mi) = unix_to_local(t);
        (format!("{y:04}-{m:02}-{d:02}"), format!("{h:02}:{mi:02}"))
    };
    let ((a, b), (c, d)) = (day(e.start), day(e.end));
    [a, b, c, d]
}
fn format(mask: u32) -> CharFormat {
    CharFormat { size: std::mem::size_of::<CharFormat>() as u32, mask, effects: 0, height: 0, offset: 0, color: 0, charset: 1, pitch: 0, face: [0; 32] }
}

impl Wnd for Win {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                set_window_icon(hwnd, ICON_CALENDAR);
                set_dark_titlebar(hwnd, gfx::theme().dark);
                self.build(hwnd);
                Some(0)
            }
            WM_SIZE if self.hwnd != 0 => {
                self.layout();
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let mm = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mm.ptMinTrackSize = POINT { x: self.s(600), y: self.s(600) };
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, rc| self.draw(dc, &rc));
                self.bb = bb;
                Some(0)
            }
            // WM_PRINTCLIENT
            0x318 => {
                self.draw(wp as HDC, &client_rect(hwnd));
                Some(0)
            }
            0x0400 /* DM_GETDEFID */ => Some(((0x534B << 16) | IDOK) as isize),
            m if m == WM_APP + 942 => {
                let here = wp as HWND == self.c[7] && self.rich && !self.readonly && self.load == Load::Done && self.calendar().pictures;
                match here.then(|| clipboard_picture(hwnd)).flatten() {
                    Some(b) => {
                        self.insert_picture(b, "");
                        Some(1)
                    }
                    None => Some(0),
                }
            }
            WM_COMMAND => {
                match loword(wp) as usize {
                    IDOK if !self.readonly => self.click(Hot::Save),
                    IDOK | IDCANCEL => self.click(Hot::Cancel),
                    // CBN_SELCHANGE
                    105 if hiword(wp) == 1 => {
                        let n = unsafe { SendMessageW(self.c[5], CB_GETCURSEL, 0, 0) }.max(0) as usize;
                        self.cal = self.listed().get(n).copied().unwrap_or(self.cal);
                        self.calendar_changed();
                    }
                    ID_ACCOUNT if hiword(wp) == 1 => self.choose_account(unsafe { SendMessageW(self.account, CB_GETCURSEL, 0, 0) }.max(0) as usize),
                    108 | 110 | 113 if hiword(wp) == 1 => {
                        // a last day to begin with: in three months
                        if self.r[3] != 0 && get_text(self.r[3]).trim().is_empty() {
                            set_text(self.r[3], &date_text(self.first + 91));
                        }
                        self.layout();
                    }
                    101 if hiword(wp) as u16 == EN_CHANGE && self.r[5] != 0 => self.first_changed(),
                    109 | 111 | 112 if hiword(wp) as u16 == EN_CHANGE && self.r_notes.right > 0 => invalidate(hwnd),
                    _ => {}
                }
                Some(0)
            }
            WM_NOTIFY => {
                // NMHDR: window, id, code
                let code = unsafe { *((lp as *const u8).add(16) as *const u32) };
                if code == EN_SELCHANGE {
                    let r = client_rect(hwnd);
                    unsafe { InvalidateRect(hwnd, &gfx::rc(0, self.s(230 + self.lower()), r.right, self.r_notes.top), 0) };
                } else if code == EN_LINK {
                    // ENLINK, packed: header (24), message, wParam, lParam, the characters
                    let at = |o: usize| unsafe { ((lp as *const u8).add(o) as *const i32).read_unaligned() };
                    if at(24) as u32 == WM_LBUTTONUP {
                        if let Some(u) = self.link_at([at(44), at(48)]).filter(|u| ["http://", "https://", "mailto:", "tel:"].iter().any(|p| u.starts_with(p))) {
                            shell_exec(hwnd, &u, "", None, None);
                        }
                    }
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                let hot = self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x_of(lp), y_of(lp))).map_or(Hot::None, |x| x.1);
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
            WM_LBUTTONUP => {
                let hot = self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x_of(lp), y_of(lp))).map_or(Hot::None, |x| x.1);
                self.click(hot);
                Some(0)
            }
            WM_DETAILS => {
                let r = unsafe { take_box::<Result<Details, String>>(lp) };
                self.arrived(*r);
                Some(0)
            }
            WM_OPENED => {
                match *unsafe { take_box::<Result<String, String>>(lp) } {
                    Ok(p) => _ = crate::fileops::open_file(hwnd, &p),
                    Err(e) => dialogs::error(hwnd, &tf!("The attachment couldn't be opened.\n{0}", e)),
                }
                Some(0)
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
                let t = gfx::theme();
                unsafe {
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                }
                Some(self.brush_input as isize)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                for (i, h) in self.c.into_iter().take(7).chain(self.r).chain([self.account]).enumerate() {
                    unsafe { SendMessageW(h, WM_SETFONT, if i == 0 { self.fonts.title } else { self.fonts.ui } as usize, 1) };
                }
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                self.layout();
                Some(0)
            }
            WM_CLOSE => {
                self.click(Hot::Cancel);
                Some(0)
            }
            WM_DESTROY => {
                if self.result.borrow().is_none() {
                    *self.result.borrow_mut() = Some(false);
                }
                unsafe {
                    DeleteObject(self.brush);
                    DeleteObject(self.brush_input);
                }
                Some(0)
            }
            _ => None,
        }
    }
}
