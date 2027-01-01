//! A plugin for the devices of one maker (`logitech`, `aula`, `steelseries`, `focusrite`): one panel, which shows what
//! the device has and changes it. The plugin implements [`Gear`]; the rest is here: the thread that is the only one to talk
//! with the device, the row of colors, copies of what was there before a change, and what to say when something fails.
//!
//! Nothing is asked of a device while the panel is closed.
//!
//! Needs `json`, `rpc` and `panel` beside it.
#![allow(dead_code)]

use crate::json::Json;
use crate::panel::{Area, Canvas, Content, Event, Font, Item, What};
use crate::rpc::{Host, Plugin};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PANEL: &str = "main";
/// The room a drawing has in the panel.
pub const WIDTH: f32 = 336.0;
/// After the last change, before it goes to a device that keeps it for good (`Gear::settle`).
const SETTLE: Duration = Duration::from_millis(600);
const METERS: Duration = Duration::from_millis(50);

pub type Rgb = [u8; 3];
pub fn hex(c: Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}
fn unhex(s: &str) -> Option<Rgb> {
    let n = u32::from_str_radix(s, 16).ok().filter(|_| s.len() == 6)?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// Why something didn't work. The name goes to the log, `text` to the user.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fail {
    Gone,
    Silent,
    Refused,
    Different,
    Changed,
    NoCopy,
    NoClick,
}
impl Fail {
    fn text(self) -> &'static str {
        match self {
            Fail::Gone => tr!("The device isn't connected, or another program has it."),
            Fail::Silent => tr!("It doesn't answer. It may be asleep or off."),
            Fail::Refused => tr!("The device didn't accept it."),
            Fail::Different => tr!("The device kept something else."),
            Fail::Changed => tr!("Another program changed it. It was read again."),
            Fail::NoCopy => tr!("No copy could be saved, so nothing changed."),
            Fail::NoClick => tr!("One button has to stay the left click."),
        }
    }
}

pub trait Gear: Send + 'static {
    /// Looks for the device and reads it. `all`: from the start. Without it, what the user changed and isn't saved stays.
    fn read(&mut self, all: bool) -> Result<(), Fail>;
    /// Is there a device to show? Without one there is a message instead of `show`.
    fn there(&self) -> bool;
    /// What to say while there isn't: what to do about it.
    fn missing(&self) -> String;
    fn show(&self, c: Content) -> Content;
    fn act(&mut self, item: &str, what: &What) -> Result<(), Fail>;
    /// This takes seconds: say so first.
    fn slow(&self, _item: &str, _what: &What) -> bool {
        false
    }
    fn set_color(&mut self, c: Rgb) -> Result<(), Fail>;
    /// The one in use.
    fn color(&self) -> Option<Rgb>;
    /// There are changes that wait for the user to finish, for `settle` to send them.
    fn unsettled(&self) -> bool {
        false
    }
    fn settle(&mut self) -> Result<(), Fail> {
        Ok(())
    }
    /// Read it again this often while the panel is open.
    fn every(&self) -> Option<Duration> {
        None
    }
    /// Its items with a meter have levels to show now.
    fn meters(&self) -> bool {
        false
    }
    /// Asked some 20 times a second while the panel is open: item, 0..1.
    fn levels(&mut self) -> Vec<(String, f32)> {
        vec![]
    }
    /// The panel was closed: let go of what other programs may want.
    fn rest(&mut self) {}
    /// The plugin ends: give back to the device what was only being tried.
    fn leave(&mut self) {}
    /// For the tip of the icon and the list of plugins: "G903 · 80%".
    fn state(&self) -> String;
}

pub struct Brand {
    pub name: &'static str,
    /// Icon 1 is in color, icon 2 without it.
    pub exe: &'static str,
    pub make: fn(&Arc<Host>) -> Box<dyn Gear>,
}

enum Msg {
    Open,
    Close,
    Event(Event),
    Settings,
    Color(Rgb),
    Stop(Sender<()>),
}

pub struct Frame {
    brand: Brand,
    tx: Mutex<Option<Sender<Msg>>>,
}
impl Frame {
    pub fn new(brand: Brand) -> Frame {
        Frame { brand, tx: Mutex::new(None) }
    }
    fn send(&self, m: Msg) -> bool {
        self.tx.lock().unwrap().as_ref().is_some_and(|tx| tx.send(m).is_ok())
    }
}

fn capabilities(host: &Host, name: &str, exe: &str) -> Json {
    let color = host.setting("icon") == "In color";
    let mut p = vec![("id", PANEL.into()), ("title", name.into()), ("tip", name.into()), ("place", "taskbar".into()), ("pinnable", true.into())];
    if color {
        p.push(("icon", exe.into()));
    } else {
        p.extend([("icon", format!("{exe},1").as_str().into()), ("tint", true.into())]);
    }
    Json::obj(vec![("panels", Json::Arr(vec![Json::obj(p)]))])
}

impl Plugin for Frame {
    fn initialize(&self, host: &Arc<Host>, params: &Json) -> Result<Json, String> {
        // only the taskbar shows it
        if params.str("role") != Some("shell") {
            return Ok(Json::obj(vec![("capabilities", Json::obj(vec![("panels", Json::Arr(vec![]))]))]));
        }
        let (tx, rx) = channel();
        *self.tx.lock().unwrap() = Some(tx.clone());
        let (name, exe, make, h) = (self.brand.name, self.brand.exe, self.brand.make, host.clone());
        std::thread::spawn(move || Work { gear: make(&h), host: h, name, exe, tx, open: false, trouble: None, busy: false, sent: Json::Null, state: String::new(), read: None, touched: Instant::now() }.run(rx));
        Ok(Json::obj(vec![("capabilities", capabilities(host, name, exe))]))
    }
    fn request(&self, _host: &Arc<Host>, method: &str, _params: &Json) -> Result<Json, String> {
        Err(format!("unknown method {method}"))
    }
    fn notification(&self, _host: &Arc<Host>, method: &str, params: &Json) {
        let msg = match method {
            "panel.open" => Msg::Open,
            "panel.close" => Msg::Close,
            "panel.event" => match Event::read(params) {
                Some(e) => Msg::Event(e),
                None => return,
            },
            "settings.changed" => Msg::Settings,
            // the process ends after this
            "shutdown" => {
                let (tx, rx) = channel();
                if self.send(Msg::Stop(tx)) {
                    let _ = rx.recv_timeout(Duration::from_secs(3));
                }
                return;
            }
            _ => return,
        };
        self.send(msg);
    }
}

struct Work {
    host: Arc<Host>,
    gear: Box<dyn Gear>,
    name: &'static str,
    exe: &'static str,
    tx: Sender<Msg>,
    open: bool,
    trouble: Option<Fail>,
    busy: bool,
    sent: Json,
    state: String,
    /// The last reading.
    read: Option<Instant>,
    /// The last thing the user did.
    touched: Instant,
}

impl Work {
    fn run(mut self, rx: Receiver<Msg>) {
        loop {
            let mut list = match rx.recv_timeout(self.wait()) {
                Ok(m) => vec![m],
                Err(RecvTimeoutError::Timeout) => vec![],
                Err(RecvTimeoutError::Disconnected) => return,
            };
            list.extend(rx.try_iter());
            let mut look = !list.is_empty();
            // of a slider being dragged only the last place matters: a device takes 100 ms for each
            let slid = |m: &Msg| if let Msg::Event(Event { item, event: What::Slide(_), .. }) = m { Some(item.clone()) } else { None };
            let mut force = false;
            for i in 0..list.len() {
                if slid(&list[i]).is_some_and(|s| list[i + 1..].iter().any(|l| slid(l).as_ref() == Some(&s))) {
                    continue;
                }
                force |= slid(&list[i]).is_none();
                let m = std::mem::replace(&mut list[i], Msg::Close);
                match m {
                    Msg::Stop(done) => {
                        self.settle();
                        self.gear.leave();
                        let _ = done.send(());
                        return;
                    }
                    m => self.message(m),
                }
            }
            if self.gear.unsettled() && self.touched.elapsed() >= SETTLE {
                self.settle();
                force = true;
            }
            if self.open && self.due().is_some_and(|d| d.is_zero()) {
                let r = self.gear.read(false);
                self.done(r);
                self.read = Some(Instant::now());
                look = true;
            }
            // (not for each of the levels)
            if look || force {
                self.show(force);
            }
            if self.open && self.gear.meters() {
                let l = self.gear.levels();
                if !l.is_empty() {
                    self.host.panel_levels(PANEL, l);
                }
            }
        }
    }
    /// How long until it has to be read again.
    fn due(&self) -> Option<Duration> {
        let every = self.gear.every()?;
        Some(self.read.map_or(Duration::ZERO, |t| every.saturating_sub(t.elapsed())))
    }
    fn wait(&self) -> Duration {
        let mut w = Duration::from_secs(3600);
        if self.gear.unsettled() {
            w = SETTLE.saturating_sub(self.touched.elapsed());
        }
        if self.open {
            w = w.min(self.due().unwrap_or(w));
            if self.gear.meters() {
                w = w.min(METERS);
            }
        }
        w.max(Duration::from_millis(10))
    }
    fn done(&mut self, r: Result<(), Fail>) {
        if let Err(e) = r {
            self.host.log("warn", &format!("{}: {e:?}", self.name));
        }
        self.trouble = r.err();
    }
    fn settle(&mut self) {
        if self.gear.unsettled() {
            let r = self.gear.settle();
            self.done(r);
        }
    }
    /// It takes a while: show what there is meanwhile.
    fn working(&mut self) {
        self.busy = true;
        self.show(true);
        self.busy = false;
    }

    fn message(&mut self, m: Msg) {
        match m {
            Msg::Open => {
                self.open = true;
                // (opened again at once: what is known is still so)
                if self.read.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
                    self.working();
                    let r = self.gear.read(false);
                    self.done(r);
                    self.read = Some(Instant::now());
                }
            }
            Msg::Close => {
                self.open = false;
                self.settle();
                self.gear.rest();
            }
            Msg::Settings => {
                self.host.capabilities(capabilities(&self.host, self.name, self.exe));
                // (it forgets the tip then)
                self.state = String::new();
            }
            Msg::Color(c) => {
                self.touched = Instant::now();
                let r = self.gear.set_color(c);
                self.done(r);
            }
            Msg::Event(e) => self.event(e),
            Msg::Stop(_) => {}
        }
    }
    fn event(&mut self, e: Event) {
        self.touched = Instant::now();
        if let (What::Click, Some(c)) = (&e.event, e.item.strip_prefix("color:")) {
            if c == "more" {
                pick(self.gear.color().unwrap_or([255, 255, 255]), self.tx.clone());
            } else if let Some(c) = unhex(c) {
                let r = self.gear.set_color(c);
                self.done(r);
            }
            return;
        }
        if matches!(e.event, What::Link) && e.item == "again" {
            self.settle();
            self.working();
            let r = self.gear.read(true);
            self.done(r);
            self.read = Some(Instant::now());
            return;
        }
        if self.gear.slow(&e.item, &e.event) {
            self.working();
        }
        let r = self.gear.act(&e.item, &e.event);
        self.done(r);
    }

    fn show(&mut self, force: bool) {
        let state = self.gear.state();
        if state != self.state {
            self.host.status(&state);
            self.host.panel_icon(PANEL, None, if state.is_empty() { self.name } else { &state });
            self.state = state;
        }
        if !self.open {
            return;
        }
        let mut c = Content::new(self.name).grid();
        if !self.gear.there() {
            c = if self.busy { c.message(tr!("Looking for the device…"), tr!("This can take some seconds.")) } else { c.message(self.trouble.filter(|f| *f != Fail::Gone).map_or(tr!("No device found"), Fail::text), &self.gear.missing()).link("again", tr!("Look again")) };
        } else {
            if self.busy {
                c = c.badge(tr!("Working…"));
            }
            if let Some(f) = self.trouble {
                c = c.section("", vec![Item::new("trouble", tr!("That didn't work")).glyph("E7BA").detail(f.text())]);
            }
            c = self.gear.show(c);
        }
        let j = c.json();
        // (after something the user did, always: the panel has already moved its button, and it may not be so)
        if force || j != self.sent {
            self.host.panel_update(PANEL, j.clone());
            self.sent = j;
        }
    }
}

// ------------------------------------------------------------------ parts of a panel

/// Buttons of which one is on: id, text.
pub fn choice(list: Vec<(String, String)>, now: &str) -> Vec<(String, String, bool)> {
    list.into_iter().map(|(id, label)| (id.clone(), label, id == now)).collect()
}

const COLORS: [Rgb; 12] = [[255, 0, 0], [255, 80, 0], [255, 180, 0], [255, 255, 0], [0, 255, 0], [0, 255, 160], [0, 220, 255], [0, 90, 255], [120, 0, 255], [255, 0, 200], [255, 255, 255], [0, 0, 0]];
pub const PALETTE_H: f32 = 22.0;
/// A row of colors to click, and one more for any other; `WIDTH` wide.
pub fn palette(c: &mut Canvas, (left, y): (f32, f32), now: Option<Rgb>) {
    let step = WIDTH / (COLORS.len() + 1) as f32;
    let side = PALETTE_H;
    for (i, rgb) in COLORS.iter().enumerate() {
        let x = left + i as f32 * step + (step - side) / 2.0;
        c.fill([x, y, side, side], 6.0, &hex(*rgb));
        c.frame([x, y, side, side], 6.0, 1.0, "border");
        if now == Some(*rgb) {
            c.frame([x - 2.0, y - 2.0, side + 4.0, side + 4.0], 8.0, 2.0, "accent");
        }
        c.place(&format!("color:{}", &hex(*rgb)[1..]), [x, y, side, side], true);
    }
    let x = left + COLORS.len() as f32 * step + (step - side) / 2.0;
    match now.filter(|n| !COLORS.contains(n)) {
        Some(n) => {
            c.fill([x, y, side, side], 6.0, &hex(n));
            c.frame([x - 2.0, y - 2.0, side + 4.0, side + 4.0], 8.0, 2.0, "accent");
        }
        None => {
            c.frame([x, y, side, side], 6.0, 1.0, "border");
            c.glyph([x, y, side, side], "E710", 11.0, "text");
        }
    }
    c.place("color:more", [x, y, side, side], true);
}

/// A picture of the plugin for a drawing: written to its folder the first time. (Again when the picture is another one.)
pub fn art(folder: &str, name: &str, data: &[u8]) -> Option<String> {
    let path = std::path::Path::new(folder).join(format!("{name}.png"));
    if std::fs::metadata(&path).map_or(true, |m| m.len() != data.len() as u64) {
        let new = path.with_extension("new");
        std::fs::create_dir_all(folder).and_then(|_| std::fs::write(&new, data)).and_then(|_| std::fs::rename(&new, &path)).ok()?;
    }
    Some(format!("file:{}", path.display()))
}
/// A battery in a card: percent (None: not known), a word about it, and small text under the bar.
pub fn battery(c: &mut Canvas, [x, y, w, h]: Area, name: &str, percent: Option<u8>, state: &str, more: &str) {
    let font = |size, weight, align, color| Font { size, weight, align, color };
    c.fill([x, y, w, h], 6.0, "card");
    c.text([x + 10.0, y + 5.0, w - 80.0, 16.0], name, font(12.0, 600, "left", "text"));
    c.text([x + 10.0, y + 21.0, w - 80.0, 15.0], state, font(11.0, 400, "left", "dim"));
    c.text([x + w - 74.0, y + 5.0, 64.0, 28.0], &percent.map_or("–".to_string(), |p| format!("{p}%")), font(20.0, 600, "right", "text"));
    let bar = [x + 10.0, y + 41.0, w - 20.0, 4.0];
    c.fill(bar, 2.0, "text/15");
    if let Some(p) = percent.filter(|p| *p > 0) {
        c.fill([bar[0], bar[1], (bar[2] * p.min(100) as f32 / 100.0).max(4.0), 4.0], 2.0, if p <= 20 { "danger" } else { "accent" });
    }
    if !more.is_empty() {
        c.text([x + 10.0, y + 49.0, w - 20.0, 15.0], more, font(11.0, 400, "left", "dim"));
    }
}

// ------------------------------------------------------------------ copies

/// Keeps what a device has before it is overwritten: the first one for good, and the last 20.
pub fn keep_copy(folder: &str, name: &str, data: &[u8]) -> Result<(), Fail> {
    let dir = std::path::Path::new(folder).join("backups");
    let write = |file: String| std::fs::write(dir.join(file), data);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let done = std::fs::create_dir_all(&dir).and_then(|_| {
        if !dir.join(format!("{name}-first.bin")).exists() {
            write(format!("{name}-first.bin"))?;
        }
        write(format!("{name}-{now}.bin"))
    });
    done.map_err(|_| Fail::NoCopy)?;
    let start = format!("{name}-1");
    let mut old: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&start))).collect();
    old.sort();
    for p in old.iter().rev().skip(20) {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}
/// What is there now, with only the bytes that were changed here.
pub fn merge(now: &[u8], before: &[u8], wanted: &[u8]) -> Vec<u8> {
    now.iter().enumerate().map(|(i, b)| match (before.get(i), wanted.get(i)) {
        (Some(x), Some(y)) if x != y => *y,
        _ => *b,
    }).collect()
}

// ------------------------------------------------------------------ any color

#[repr(C)]
struct ChooseColor {
    size: u32,
    owner: isize,
    inst: isize,
    result: u32,
    custom: *mut u32,
    flags: u32,
    data: isize,
    hook: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> usize>,
    template: *const u16,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}
#[repr(C)]
struct MonitorInfo {
    size: u32,
    all: Rect,
    work: Rect,
    flags: u32,
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SetWindowPos(h: isize, after: isize, x: i32, y: i32, w: i32, hh: i32, flags: u32) -> i32;
    fn SetForegroundWindow(h: isize) -> i32;
    fn GetWindowRect(h: isize, r: *mut Rect) -> i32;
    fn GetCursorPos(p: *mut [i32; 2]) -> i32;
    fn MonitorFromWindow(h: isize, flags: u32) -> isize;
    fn GetMonitorInfoW(m: isize, i: *mut MonitorInfo) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(m: isize, name: *const u8) -> *const c_void;
}

/// In front of everything and near the mouse: it has no window of ours to be over.
unsafe extern "system" fn placed(h: isize, msg: u32, _: usize, _: isize) -> usize {
    // WM_INITDIALOG
    if msg != 0x110 {
        return 0;
    }
    let (mut r, mut at) = (Rect::default(), [0i32; 2]);
    GetCursorPos(&mut at);
    // (first onto the display of the mouse, which can change its size)
    SetWindowPos(h, -1, at[0], at[1], 0, 0, 1);
    GetWindowRect(h, &mut r);
    let mut m = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, all: r, work: r, flags: 0 };
    GetMonitorInfoW(MonitorFromWindow(h, 2), &mut m);
    let (w, hh) = (r.right - r.left, r.bottom - r.top);
    let x = (at[0] - w / 2).min(m.work.right - w).max(m.work.left);
    let y = (at[1] - hh - 40).min(m.work.bottom - hh).max(m.work.top);
    SetWindowPos(h, -1, x, y, 0, 0, 1);
    SetForegroundWindow(h);
    1
}

/// Windows' window of colors, on a thread of its own; what is chosen comes back as a message.
fn pick(now: Rgb, tx: Sender<Msg>) {
    static OPEN: AtomicBool = AtomicBool::new(false);
    static CUSTOM: Mutex<[u32; 16]> = Mutex::new([0xFFFFFF; 16]);
    if OPEN.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let dll: Vec<u16> = "comdlg32.dll".encode_utf16().chain([0]).collect();
        let mut custom = *CUSTOM.lock().unwrap();
        unsafe {
            let m = LoadLibraryW(dll.as_ptr());
            let f = if m == 0 { std::ptr::null() } else { GetProcAddress(m, c"ChooseColorW".as_ptr().cast()) };
            if !f.is_null() {
                let f: unsafe extern "system" fn(*mut ChooseColor) -> i32 = std::mem::transmute(f);
                let color = u32::from_le_bytes([now[0], now[1], now[2], 0]);
                // CC_RGBINIT, CC_FULLOPEN, CC_ENABLEHOOK, CC_ANYCOLOR
                let mut c = ChooseColor { size: std::mem::size_of::<ChooseColor>() as u32, owner: 0, inst: 0, result: color, custom: custom.as_mut_ptr(), flags: 0x113, data: 0, hook: Some(placed), template: std::ptr::null() };
                if f(&mut c) != 0 {
                    let b = c.result.to_le_bytes();
                    let _ = tx.send(Msg::Color([b[0], b[1], b[2]]));
                }
            }
        }
        *CUSTOM.lock().unwrap() = custom;
        OPEN.store(false, SeqCst);
    });
}
