//! The window of the tray icon: what is being synced and how fast, what was synced last, and the
//! tree of OneDrive where the user checks what is always kept on this PC (the rest is only in the
//! cloud until it's opened).
//!
//! One window, kept hidden between uses, on the thread of the tray icon. Nothing that waits (the
//! disk, OneDrive, Rusty Explorer) runs on that thread: `go` does it elsewhere and posts the answer.
#![allow(non_snake_case)]

use crate::gui::{self, ellipse, fill, rgb, round_rect, text, text_width, wz, HANDLE, HDC, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use crate::live::{Check, Row, Work};
use crate::tray::{self, instance};
use crate::{lk, time, Mood, Now, Shared};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[repr(C)]
struct PAINTSTRUCT {
    hdc: HDC,
    fErase: i32,
    rcPaint: RECT,
    fRestore: i32,
    fIncUpdate: i32,
    rgbReserved: [u8; 32],
}
#[repr(C)]
struct MONITORINFO {
    cbSize: u32,
    rcMonitor: RECT,
    rcWork: RECT,
    dwFlags: u32,
}
#[repr(C)]
struct SHFILEINFOW {
    hIcon: HANDLE,
    iIcon: i32,
    dwAttributes: u32,
    szDisplayName: [u16; 260],
    szTypeName: [u16; 80],
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn CreateWindowExW(ex: u32, cls: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HANDLE, inst: HANDLE, param: *mut c_void) -> HWND;
    fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> i32;
    fn GetClientRect(h: HWND, r: *mut RECT) -> i32;
    fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, cy: i32, flags: u32) -> i32;
    fn ShowWindow(h: HWND, cmd: i32) -> i32;
    fn IsWindowVisible(h: HWND) -> i32;
    fn AnimateWindow(h: HWND, ms: u32, flags: u32) -> i32;
    fn SystemParametersInfoW(a: u32, n: u32, p: *mut c_void, f: u32) -> i32;
    fn SetForegroundWindow(h: HWND) -> i32;
    fn GetDpiForWindow(h: HWND) -> u32;
    fn MonitorFromPoint(p: POINT, f: u32) -> HANDLE;
    fn GetMonitorInfoW(m: HANDLE, i: *mut MONITORINFO) -> i32;
    fn DrawIconEx(dc: HDC, x: i32, y: i32, icon: HANDLE, w: i32, h: i32, step: u32, brush: HANDLE, flags: u32) -> i32;
    fn DestroyIcon(icon: HANDLE) -> i32;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateCompatibleDC(dc: HDC) -> HDC;
    fn CreateCompatibleBitmap(dc: HDC, w: i32, h: i32) -> HANDLE;
    fn SelectObject(dc: HDC, o: HANDLE) -> HANDLE;
    fn BitBlt(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> i32;
    fn DeleteObject(o: HANDLE) -> i32;
    fn DeleteDC(dc: HDC) -> i32;
    fn SaveDC(dc: HDC) -> i32;
    fn RestoreDC(dc: HDC, n: i32) -> i32;
    fn IntersectClipRect(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> i32;
}
#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmSetWindowAttribute(h: HWND, attr: u32, value: *const c_void, size: u32) -> i32;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHGetFileInfoW(path: *const u16, attrs: u32, i: *mut SHFILEINFOW, n: u32, flags: u32) -> usize;
}

const WM_ACTIVATE: u32 = 0x0006;
const WM_PRINTCLIENT: u32 = 0x0318;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
/// Something `go` did is in `EVENTS`.
const WM_NEWS: u32 = gui::WM_APP + 2;
const W: i32 = 388;
const H: i32 = 620;
const LINE: u32 = gui::DT_VCENTER | gui::DT_SINGLELINE | gui::DT_END_ELLIPSIS;
const TOP: u32 = gui::DT_SINGLELINE | gui::DT_END_ELLIPSIS;

/// A command of the menus and buttons.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Folder,
    Web,
    Sync,
    Pause,
    Settings,
    SignIn,
    Allow,
    PutBack,
}
#[derive(Clone, PartialEq, Debug)]
enum Hot {
    Gear,
    Tab(Tab),
    Act(Act),
    /// Show a file or folder in Rusty Explorer.
    Show(String),
    /// Lines of the tree, by path.
    Open(String),
    Check(String),
    Thumb,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Activity,
    Files,
    Problems,
}
enum Event {
    Rows(String, Option<Vec<Row>>),
    Said(String),
}
/// What to do once the window's state isn't borrowed any more (menus run a message loop).
enum After {
    Nothing,
    Default,
    Main(i32, i32),
    Line(Row, i32, i32),
}

struct Panel {
    sh: Arc<Shared>,
    hwnd: HWND,
    look: gui::Look,
    tab: Tab,
    scroll: i32,
    hits: Vec<(RECT, Hot)>,
    hover: Option<Hot>,
    /// The part that scrolls, and how tall its content is.
    body: RECT,
    content: i32,
    /// Dragging the scroll bar: where it was taken, and the scroll then.
    drag: Option<(i32, i32)>,
    closed: Option<Instant>,
    /// Folders of the tree that were read (None: OneDrive's list hasn't come to them), and the open ones.
    tree: HashMap<String, Option<Vec<Row>>>,
    open: HashSet<String>,
    checked: Instant,
    icons: HashMap<String, HANDLE>,
    cloud: (i32, HANDLE),
    /// The answer to the last command.
    said: Option<(String, Instant)>,
    /// Bytes moved, and the speed from it.
    meter: (Instant, u64, f64),
}

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}
static SH: OnceLock<Arc<Shared>> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static EVENTS: Mutex<Vec<Event>> = Mutex::new(Vec::new());
/// The tree is being looked at again.
static LOOKING: AtomicBool = AtomicBool::new(false);

// ------------------------------------------------------------------ texts

/// "3.4 MB"
pub fn size(n: u64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    let (mut v, mut u) = (n as f64, 0);
    while v >= 1000.0 && u < 4 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 { format!("{v:.0} {}", units[u]) } else { format!("{v:.1} {}", units[u]) }
}
/// "176,000"
fn count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
fn ago(when: i64) -> String {
    let s = (time::now() - when).max(0);
    let (n, unit) = match s {
        0..=4 => return tr!("Just now").into(),
        5..=59 => (s, "second"),
        60..=3599 => (s / 60, "minute"),
        3600..=86399 => (s / 3600, "hour"),
        _ => (s / 86400, "day"),
    };
    tn!(n, "{0} {1} ago", "{0} {1}s ago", n, unit)
}

// ------------------------------------------------------------------ work on other threads

fn go(f: impl FnOnce(&Arc<Shared>) -> Vec<Event> + Send + 'static) {
    let Some(sh) = SH.get().cloned() else { return };
    std::thread::spawn(move || {
        let v = f(&sh);
        if !v.is_empty() {
            lk(&EVENTS).extend(v);
            unsafe { gui::PostMessageW(WINDOW.load(SeqCst), WM_NEWS, 0, 0) };
        }
    });
}
fn act(a: Act) {
    go(move |sh| {
        let key = |k: &str| sh.action(k);
        let r = match a {
            Act::Folder if sh.root().is_empty() => Err(tr!("There is no folder yet: sign in first.").into()),
            Act::Folder => sh.host.open_path(&sh.root()).map(|_| String::new()),
            Act::Web => sh.host.open_url(&sh.web()).map(|_| String::new()),
            Act::Settings => sh.host.open_settings().map(|_| String::new()),
            Act::Sync => key("sync_now"),
            Act::Pause => key("pause").map(|_| String::new()),
            // the folder is asked for there
            Act::SignIn if sh.settings().folder.is_empty() => sh.host.open_settings().map(|_| tr!("Use Sign in to OneDrive there to choose the folder first").into()),
            Act::SignIn => key("sign_in"),
            Act::Allow => key("confirm"),
            Act::PutBack => key("reset"),
        };
        let t = r.unwrap_or_else(|e| {
            // whole, and also when the window is closed
            sh.host.toast("OneDrive", &e, "");
            e
        });
        if t.is_empty() { vec![] } else { vec![Event::Said(t)] }
    });
}
/// Read folders of the tree.
fn read(dirs: Vec<String>) {
    go(move |sh| dirs.into_iter().map(|d| (sh.rows(&d), d)).map(|(r, d)| Event::Rows(d, r)).collect());
}
/// Read the open folders of the tree again, unless that is still going on.
fn read_again(dirs: Vec<String>) {
    if LOOKING.swap(true, SeqCst) {
        return;
    }
    go(move |sh| {
        let v = dirs.into_iter().map(|d| (sh.rows(&d), d)).map(|(r, d)| Event::Rows(d, r)).collect();
        LOOKING.store(false, SeqCst);
        v
    });
}
/// Change what is kept on this PC, then show it.
fn choose(path: String, dirs: Vec<String>, what: impl FnOnce(&Arc<Shared>, &str) + Send + 'static) {
    go(move |sh| {
        what(sh, &path);
        dirs.into_iter().map(|d| (sh.rows(&d), d)).map(|(r, d)| Event::Rows(d, r)).collect()
    });
}

// ------------------------------------------------------------------ menus

/// The menu of the tray icon and of the gear, at a client point of `hwnd`.
pub fn main_menu(hwnd: HWND, x: i32, y: i32) {
    let Some(sh) = SH.get() else { return };
    let now = sh.now();
    let item = |s: &str, a: Act| ((s.to_string(), false), Some(a));
    let mut v = vec![];
    if now.mood == Mood::SignedOut {
        v.push(item(tr!("Sign in"), Act::SignIn));
    } else {
        v.push(item(tr!("Open the OneDrive folder"), Act::Folder));
        v.push(item(tr!("View online"), Act::Web));
        v.push(((String::new(), false), None));
        v.push(item(tr!("Sync now"), Act::Sync));
        v.push(item(if now.mood == Mood::Paused { tr!("Resume syncing") } else { tr!("Pause syncing") }, Act::Pause));
    }
    v.push(((String::new(), false), None));
    v.push(item(tr!("Settings"), Act::Settings));
    let (items, acts): (Vec<_>, Vec<_>) = v.into_iter().unzip();
    if let Some(Some(a)) = gui::menu(hwnd, x, y, &items).map(|i| acts[i]) {
        act(a);
    }
}

/// The menu of a line of the tree.
fn line_menu(hwnd: HWND, r: Row, x: i32, y: i32, cloudy: bool) {
    let mut items: Vec<(String, bool)> = vec![];
    if r.check == Check::Out {
        items.push((tr!("Show it on this PC again").into(), false));
    } else {
        items.push((tr!("Show in the folder").into(), false));
        items.push((String::new(), false));
        if cloudy {
            items.push((tr!("Always keep on this device").into(), r.check == Check::On));
            items.push((tr!("Online-only").into(), r.check == Check::Off));
            items.push((String::new(), false));
        }
        items.push((tr!("Don't show it on this PC").into(), false));
    }
    let Some(i) = gui::menu(hwnd, x, y, &items) else { return };
    let dirs = PANEL.with(|c| c.try_borrow().ok().and_then(|p| p.as_ref().map(|p| p.shown_dirs()))).unwrap_or_default();
    match items[i].0.as_str() {
        s if s == tr!("Show in the folder") => show(r.path),
        s if s == tr!("Always keep on this device") => choose(r.path, dirs, |sh, p| sh.keep(p, true)),
        s if s == tr!("Online-only") => choose(r.path, dirs, |sh, p| sh.keep(p, false)),
        s if s == tr!("Don't show it on this PC") => choose(r.path, dirs, |sh, p| sh.leave_out(p, true)),
        _ => choose(r.path, dirs, |sh, p| sh.leave_out(p, false)),
    }
}
fn show(path: String) {
    go(move |sh| match sh.host.open_path(&format!("{}\\{path}", sh.root())) {
        Err(e) => vec![Event::Said(e)],
        Ok(()) => vec![],
    });
}

// ------------------------------------------------------------------ the window

pub fn init(sh: &Arc<Shared>) {
    let _ = SH.set(sh.clone());
    const CLASS: &str = "RustyOneDriveSyncPanel";
    // redraw when resized, double clicks, shadow
    tray::register(CLASS, 3 | 8 | 0x20000, proc_);
    let hwnd = unsafe { CreateWindowExW(0x80 | 8, wz(CLASS).as_ptr(), wz(tr!("OneDrive Sync")).as_ptr(), 0x8000_0000, 0, 0, 10, 10, 0, 0, instance(), std::ptr::null_mut()) };
    if hwnd == 0 {
        return;
    }
    WINDOW.store(hwnd, SeqCst);
    let round = 2i32; // DWMWA_WINDOW_CORNER_PREFERENCE (Windows 11; ignored on 10)
    unsafe { DwmSetWindowAttribute(hwnd, 33, &round as *const i32 as *const c_void, 4) };
    let p = Panel {
        sh: sh.clone(),
        hwnd,
        look: gui::Look::new(),
        tab: Tab::Activity,
        scroll: 0,
        hits: vec![],
        hover: None,
        body: RECT::default(),
        content: 0,
        drag: None,
        closed: None,
        tree: HashMap::new(),
        open: HashSet::new(),
        checked: Instant::now(),
        icons: HashMap::new(),
        cloud: (0, 0),
        said: None,
        meter: (Instant::now(), 0, 0.0),
    };
    PANEL.with(|c| *c.borrow_mut() = Some(p));
}

/// The tray icon was clicked at `at`: open the window near it, or close it.
pub fn toggle(at: POINT) {
    let hwnd = PANEL.with(|c| {
        let mut c = c.try_borrow_mut().ok()?;
        let p = c.as_mut()?;
        if unsafe { IsWindowVisible(p.hwnd) } != 0 {
            p.close(); // (as a rule it did by itself, when the taskbar was clicked)
            return None;
        }
        // the click that closed it was this one
        if p.closed.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
            return None;
        }
        p.place(at);
        Some(p.hwnd)
    });
    let Some(hwnd) = hwnd else { return };
    // it paints itself while it slides, so nothing may be borrowed here
    unsafe {
        let mut animate = 1i32;
        SystemParametersInfoW(0x1042, 0, &mut animate as *mut i32 as *mut c_void, 0); // SPI_GETCLIENTAREAANIMATION
        if animate == 0 || AnimateWindow(hwnd, 140, 0x4_0000 | 8) == 0 {
            // (slide, upwards)
            ShowWindow(hwnd, 5);
        }
        SetForegroundWindow(hwnd);
        gui::SetTimer(hwnd, 1, 100, std::ptr::null());
    }
    gui::redraw(hwnd);
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let r = std::panic::catch_unwind(|| {
        let after = PANEL.with(|c| match c.try_borrow_mut() {
            Ok(mut c) => c.as_mut().filter(|p| p.hwnd == hwnd).map_or(After::Default, |p| p.message(msg, wp, lp)),
            Err(_) => After::Default,
        });
        match after {
            After::Nothing => return true,
            After::Default => return false,
            After::Main(x, y) => main_menu(hwnd, x, y),
            After::Line(r, x, y) => {
                let cloudy = SH.get().is_some_and(|s| s.cloudy.load(SeqCst));
                line_menu(hwnd, r, x, y, cloudy);
            }
        }
        true
    });
    if r.unwrap_or(false) { 0 } else { DefWindowProcW(hwnd, msg, wp, lp) }
}

impl Panel {
    fn sc(&self, v: i32) -> i32 {
        self.look.sc(v)
    }

    /// Size and place for the monitor it opens on.
    fn place(&mut self, at: POINT) {
        self.look.t = gui::system_theme();
        self.said = None;
        self.hover = None;
        self.drag = None;
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, rcMonitor: RECT::default(), rcWork: RECT::new(0, 0, 1280, 720), dwFlags: 0 };
        unsafe {
            GetMonitorInfoW(MonitorFromPoint(at, 2), &mut mi);
            // on that monitor first: then its DPI is known
            SetWindowPos(self.hwnd, 0, mi.rcWork.left, mi.rcWork.top, 10, 10, 0x14);
            let dpi = GetDpiForWindow(self.hwnd).max(96) as i32;
            if dpi != self.look.dpi {
                self.look.set_dpi(dpi);
            }
        }
        let (wa, gap) = (mi.rcWork, self.sc(12));
        let (w, h) = (self.sc(W).min(wa.w() - 2 * gap), self.sc(H).min(wa.h() - 2 * gap));
        let x = (at.x - w / 2).min(wa.right - w - gap).max(wa.left + gap);
        // at the taskbar's side; under a taskbar at the top
        let y = if at.y < wa.top { wa.top + gap } else { wa.bottom - h - gap };
        unsafe { SetWindowPos(self.hwnd, -1, x, y, w, h, 0x10) };
        self.meter = (Instant::now(), self.sh.live.moved.load(SeqCst), 0.0);
        if self.tab == Tab::Files {
            read_again(self.shown_dirs());
        }
    }
    fn close(&mut self) {
        self.closed = Some(Instant::now());
        unsafe {
            gui::KillTimer(self.hwnd, 1);
            ShowWindow(self.hwnd, 0);
        }
    }

    fn message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> After {
        match msg {
            gui::WM_PAINT => unsafe {
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(self.hwnd, &mut ps);
                self.paint_to(dc);
                EndPaint(self.hwnd, &ps);
            },
            WM_PRINTCLIENT => self.paint_to(wp as HDC),
            gui::WM_ERASEBKGND => {}
            gui::WM_DPICHANGED => {} // `place` knows
            gui::WM_CLOSE => self.close(),
            WM_ACTIVATE if wp & 0xFFFF == 0 => {
                if unsafe { IsWindowVisible(self.hwnd) } != 0 {
                    self.close();
                }
            }
            gui::WM_TIMER => self.tick(),
            WM_NEWS => {
                for e in std::mem::take(&mut *lk(&EVENTS)) {
                    match e {
                        Event::Rows(d, r) => {
                            self.tree.insert(d, r);
                        }
                        Event::Said(s) => self.said = Some((s, Instant::now())),
                    }
                }
                gui::redraw(self.hwnd);
            }
            gui::WM_KEYDOWN => match wp {
                0x1B => self.close(),
                0x26 => self.scroll_by(-self.sc(48)),
                0x28 => self.scroll_by(self.sc(48)),
                0x21 => self.scroll_by(-self.body.h()),
                0x22 => self.scroll_by(self.body.h()),
                0x24 => self.scroll_by(-self.content),
                0x23 => self.scroll_by(self.content),
                _ => return After::Default,
            },
            gui::WM_MOUSEWHEEL => {
                let notches = ((wp >> 16) & 0xFFFF) as i16 as i32;
                self.scroll_by(-notches * self.sc(72) / 120);
            }
            gui::WM_MOUSEMOVE => {
                let (x, y) = gui::mouse(lp);
                if let Some((from, was)) = self.drag {
                    let track = (self.body.h() - self.thumb_h()).max(1);
                    self.scroll = was;
                    self.scroll_by((y - from) * (self.content - self.body.h()).max(0) / track);
                } else {
                    let hot = self.at(x, y);
                    if hot != self.hover {
                        self.hover = hot;
                        gui::redraw(self.hwnd);
                    }
                    gui::track_leave(self.hwnd);
                }
            }
            gui::WM_MOUSELEAVE => {
                if self.hover.take().is_some() {
                    gui::redraw(self.hwnd);
                }
            }
            gui::WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = gui::mouse(lp);
                if self.at(x, y) == Some(Hot::Thumb) {
                    self.drag = Some((y, self.scroll));
                    gui::capture_mouse(self.hwnd, true);
                }
            }
            gui::WM_LBUTTONUP => {
                let (x, y) = gui::mouse(lp);
                if self.drag.take().is_some() {
                    gui::capture_mouse(self.hwnd, false);
                    return After::Nothing;
                }
                return self.click(x, y);
            }
            WM_RBUTTONUP => {
                let (x, y) = gui::mouse(lp);
                if let Some(Hot::Open(p) | Hot::Check(p)) = self.at(x, y) {
                    if let Some(r) = self.row(&p) {
                        return After::Line(r, x, y);
                    }
                }
            }
            _ => return After::Default,
        }
        After::Nothing
    }

    fn at(&self, x: i32, y: i32) -> Option<Hot> {
        self.hits.iter().rev().find(|h| h.0.contains(x, y)).map(|h| h.1.clone())
    }

    fn click(&mut self, x: i32, y: i32) -> After {
        match self.at(x, y) {
            Some(Hot::Gear) => return After::Main(x, y),
            Some(Hot::Tab(t)) => {
                if self.tab != t {
                    self.tab = t;
                    self.scroll = 0;
                    if t == Tab::Files {
                        read_again(self.shown_dirs());
                    }
                }
            }
            Some(Hot::Act(a)) => act(a),
            Some(Hot::Show(p)) => show(p),
            Some(Hot::Open(p)) => {
                if self.row(&p).is_some_and(|r| r.dir && r.check != Check::Out) && !self.open.remove(&p) {
                    self.open.insert(p.clone());
                    read(vec![p]);
                }
            }
            Some(Hot::Check(p)) => {
                if let Some(r) = self.row(&p) {
                    let dirs = self.shown_dirs();
                    match r.check {
                        Check::Out => choose(p, dirs, |sh, p| sh.leave_out(p, false)),
                        Check::On => choose(p, dirs, |sh, p| sh.keep(p, false)),
                        _ => choose(p, dirs, |sh, p| sh.keep(p, true)),
                    }
                }
            }
            _ => {}
        }
        gui::redraw(self.hwnd);
        After::Nothing
    }

    fn scroll_by(&mut self, d: i32) {
        self.scroll = (self.scroll + d).min(self.content - self.body.h()).max(0);
        gui::redraw(self.hwnd);
    }

    fn tick(&mut self) {
        let dt = self.meter.0.elapsed().as_secs_f64();
        if dt >= 1.0 {
            let now = self.sh.live.moved.load(SeqCst);
            let speed = now.saturating_sub(self.meter.1) as f64 / dt;
            // smooth, but quick to say that nothing moves
            let speed = if speed == 0.0 { self.meter.2 * 0.3 } else if self.meter.2 == 0.0 { speed } else { self.meter.2 * 0.6 + speed * 0.4 };
            self.meter = (Instant::now(), now, if speed < 1000.0 { 0.0 } else { speed });
            gui::redraw(self.hwnd);
        } else if self.sh.now().mood == Mood::Busy {
            gui::redraw(self.hwnd);
        }
        if self.tab == Tab::Files && self.checked.elapsed() > Duration::from_secs(3) {
            self.checked = Instant::now();
            read_again(self.shown_dirs());
        }
    }

    // -------------------------------------------------------------- the tree

    /// The folders whose content is shown.
    fn shown_dirs(&self) -> Vec<String> {
        std::iter::once(String::new()).chain(self.open.iter().cloned()).collect()
    }
    fn row(&self, path: &str) -> Option<Row> {
        self.tree.get(crate::disk::parent_of(path))?.as_ref()?.iter().find(|r| r.path == path).cloned()
    }
    /// The lines of the tree: depth and row; without a row, what to say in its place.
    fn lines(&self) -> Vec<(i32, Result<&Row, &'static str>)> {
        fn add<'a>(p: &'a Panel, dir: &str, depth: i32, v: &mut Vec<(i32, Result<&'a Row, &'static str>)>) {
            match p.tree.get(dir) {
                None => v.push((depth, Err("Reading\u{2026}"))),
                Some(None) => v.push((depth, Err(tr!("OneDrive hasn't listed this folder yet")))),
                Some(Some(rows)) if rows.is_empty() => v.push((depth, Err(tr!("Empty")))),
                Some(Some(rows)) => {
                    for r in rows {
                        v.push((depth, Ok(r)));
                        if r.dir && p.open.contains(&r.path) && r.check != Check::Out {
                            add(p, &r.path, depth + 1, v);
                        }
                    }
                }
            }
        }
        let mut v = vec![];
        add(self, "", 0, &mut v);
        v
    }

    // -------------------------------------------------------------- drawing

    fn paint_to(&mut self, dc: HDC) {
        unsafe {
            let mut rc = RECT::default();
            GetClientRect(self.hwnd, &mut rc);
            let (w, h) = (rc.right.max(1), rc.bottom.max(1));
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, w, h);
            let old = SelectObject(mem, bmp);
            self.paint(mem, w, h);
            BitBlt(dc, 0, 0, w, h, mem, 0, 0, 0x00CC_0020);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
        }
    }

    fn blue(&self) -> u32 {
        if self.look.t.bg == gui::DARK.bg { rgb(71, 158, 245) } else { rgb(15, 108, 189) }
    }
    fn hot(&self, h: &Hot) -> bool {
        self.hover.as_ref() == Some(h)
    }
    fn button(&mut self, dc: HDC, r: RECT, label: &str, a: Act, main: bool) {
        let t = self.look.t;
        let hot = self.hot(&Hot::Act(a));
        let (bg, fg) = match (main, hot) {
            (true, true) => (t.accent_hover, t.on_accent),
            (true, false) => (t.accent, t.on_accent),
            (false, true) => (t.hover, t.text),
            (false, false) => (t.card, t.text),
        };
        round_rect(dc, &r, self.sc(4), bg);
        text(dc, &r, label, self.look.font(13, 400), fg, gui::CENTER | gui::DT_END_ELLIPSIS);
        self.hits.push((r, Hot::Act(a)));
    }
    /// `part` of 1; None: it isn't known, something moves.
    fn bar(&self, dc: HDC, r: RECT, part: Option<f64>) {
        fill(dc, &r, self.look.t.press);
        let (a, b) = match part {
            Some(p) => (0.0, p.clamp(0.0, 1.0)),
            None => {
                let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() % 1600) as f64 / 1600.0;
                ((s * 1.3 - 0.3).max(0.0), (s * 1.3).min(1.0))
            }
        };
        let x = |p: f64| r.left + (r.w() as f64 * p) as i32;
        fill(dc, &RECT::new(x(a), r.top, x(b), r.bottom), self.blue());
    }
    /// The icon Windows has for such a file.
    fn file_icon(&mut self, path: &str, dir: bool) -> HANDLE {
        let name = crate::disk::name_of(path);
        let ext = if dir { "\\".to_string() } else { name.rfind('.').map_or(String::new(), |i| name[i..].to_lowercase()) };
        if let Some(h) = self.icons.get(&ext) {
            return *h;
        }
        let mut i: SHFILEINFOW = unsafe { std::mem::zeroed() };
        let like = if dir { "folder".to_string() } else { format!("file{0}", ext) };
        // the large icon, by name alone: the file may not be here
        unsafe { SHGetFileInfoW(wz(&like).as_ptr(), if dir { 0x10 } else { 0x80 }, &mut i, std::mem::size_of::<SHFILEINFOW>() as u32, 0x100 | 0x10) };
        self.icons.insert(ext, i.hIcon);
        i.hIcon
    }
    fn draw_icon(&self, dc: HDC, x: i32, y: i32, px: i32, icon: HANDLE) {
        if icon != 0 {
            unsafe { DrawIconEx(dc, x, y, icon, px, px, 0, 0, 3) };
        }
    }

    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        self.hits.clear();
        let (now, work) = (self.sh.now(), self.sh.live.work());
        let s = |v: i32| v * self.look.dpi / 96;
        let (pad, t) = (s(16), self.look.t);
        let foot = s(56);
        let mid = [s(8), s(14), s(20), s(24), s(32), s(36), s(60)];
        let [s8, s14, s20, s24, s32, s36, s60] = mid;
        fill(dc, &RECT::new(0, 0, w, h), t.bg);

        // ---- the account, its state, the gear
        if self.cloud.0 != s36 {
            if self.cloud.1 != 0 {
                unsafe { DestroyIcon(self.cloud.1) };
            }
            self.cloud = (s36, tray::own_icon(s36));
        }
        self.draw_icon(dc, pad, s14, s36, self.cloud.1);
        let gear = RECT::new(w - pad - s32, s14, w - pad, s14 + s32);
        if self.hot(&Hot::Gear) {
            round_rect(dc, &gear, self.sc(4), t.hover);
        }
        text(dc, &gear, "\u{E713}", self.look.icons(16), t.text, gui::CENTER);
        self.hits.push((gear, Hot::Gear));
        let x = pad + s36 + self.sc(12);
        text(dc, &RECT::new(x, s14 - self.sc(1), gear.left - s8, s14 + s20), &now.name, self.look.font(15, 600), t.text, LINE);
        let (line, glyph, color) = self.state(&now, &work);
        let y = s14 + s20;
        text(dc, &RECT::new(x, y, x + s20, y + s20), &glyph.to_string(), self.look.icons(13), color, LINE);
        text(dc, &RECT::new(x + s20, y, gear.left - s8, y + s20), &line, self.look.font(12, 400), t.muted, LINE);
        let mut y = s14 + s36 + self.sc(14);

        // ---- what it is doing, or what it needs
        let wide = |y: i32, h: i32| RECT::new(pad, y, w - pad, y + h);
        if now.mood == Mood::SignedOut {
            self.button(dc, wide(y, s32), tr!("Sign in"), Act::SignIn, true);
            y += s32 + s14;
        } else if now.mood == Mood::Asking {
            // only the question, without what is around it
            let around = tr!("Waiting for you: {0} Allow the waiting deletions, or Start over to get them back.");
            let (before, after) = around.split_once("{0}").unwrap_or(("", ""));
            let what = now.text.strip_prefix(before).unwrap_or(&now.text);
            let what = what.strip_suffix(after).unwrap_or(what).to_string();
            text(dc, &wide(y, s60), &what, self.look.font(12, 400), t.text, gui::DT_WORDBREAK | gui::DT_END_ELLIPSIS);
            y += s60 + s8;
            let half = (w - 2 * pad - s8) / 2;
            self.button(dc, RECT::new(pad, y, pad + half, y + s32), tr!("Put them back"), Act::PutBack, true);
            self.button(dc, RECT::new(w - pad - half, y, w - pad, y + s32), tr!("Delete them"), Act::Allow, false);
            y += s32 + s14;
        } else if now.mood == Mood::Busy {
            let what = if work.what.is_empty() { tr!("Syncing") } else { work.what };
            let n = match (work.done, work.total) {
                (0, 0) => String::new(),
                (n, 0) => tf!("{0} found", count(n)),
                (n, m) => format!("{} of {}", count(n), count(m)),
            };
            let speed = if self.meter.2 > 0.0 { format!("{}/s", size(self.meter.2 as u64)) } else { String::new() };
            let right = [n, speed].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join("  \u{00b7}  ");
            let r = wide(y, s20);
            let rw = text_width(dc, &right, self.look.font(12, 400));
            text(dc, &RECT { right: r.right - rw - s8, ..r }, what, self.look.font(12, 600), t.text, LINE);
            text(dc, &r, &right, self.look.font(12, 400), t.muted, LINE | gui::DT_RIGHT);
            // with single files, their bytes count too
            let part = match work.total {
                0 => None,
                m => {
                    let bytes: f64 = work.active.iter().filter(|a| a.size > 0).map(|a| a.done as f64 / a.size as f64).sum();
                    Some((work.done as f64 + bytes) / m as f64)
                }
            };
            self.bar(dc, wide(y + s24, self.sc(4)), part);
            y += s24 + self.sc(4) + s14;
        }

        // ---- tabs
        let problems = self.sh.problem_list();
        if problems.is_empty() && self.tab == Tab::Problems {
            self.tab = Tab::Activity;
        }
        let mut tabs = vec![(Tab::Activity, tr!("Activity").to_string()), (Tab::Files, tr!("Choose files").to_string())];
        if !problems.is_empty() {
            tabs.push((Tab::Problems, tf!("Problems ({0})", count(problems.len()))));
        }
        let mut x = pad;
        for (tab, name) in tabs {
            let on = self.tab == tab;
            let f = self.look.font(13, if on { 600 } else { 400 });
            let tw = text_width(dc, &name, f);
            let r = RECT::new(x, y, x + tw, y + s32);
            text(dc, &r, &name, f, if on || self.hot(&Hot::Tab(tab)) { t.text } else { t.muted }, LINE);
            if on {
                fill(dc, &RECT::new(x, r.bottom - self.sc(3), r.right, r.bottom), self.blue());
            }
            self.hits.push((RECT { left: r.left - s8, right: r.right + s8, ..r }, Hot::Tab(tab)));
            x = r.right + s24;
        }
        y += s32;
        fill(dc, &RECT::new(0, y, w, y + 1), t.press);
        y += 1;
        if self.tab == Tab::Files {
            let hint = if self.sh.cloudy.load(SeqCst) {
                tr!("Checked: always kept on this PC. The rest is only in the cloud, and downloads when you open it.")
            } else {
                tr!("Checked: synced with this PC. The rest stays only in OneDrive.")
            };
            text(dc, &wide(y + s8, s36), hint, self.look.font(12, 400), t.muted, gui::DT_WORDBREAK);
            y += s8 + s36;
        }

        // ---- the list
        self.body = RECT::new(0, y, w, h - foot);
        let from = self.hits.len();
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, 0, y, w, h - foot);
            self.content = match self.tab {
                Tab::Activity => self.paint_activity(dc, &work),
                Tab::Files => self.paint_files(dc),
                Tab::Problems => self.paint_problems(dc, &problems),
            } + s8;
            RestoreDC(dc, saved);
        }
        // only what can be seen can be clicked
        let body = self.body;
        for (r, _) in &mut self.hits[from..] {
            r.top = r.top.max(body.top);
            r.bottom = r.bottom.min(body.bottom);
        }
        let most = (self.content - body.h()).max(0);
        if self.scroll > most {
            self.scroll = most;
            gui::redraw(self.hwnd);
        }
        if most > 0 {
            let th = self.thumb_h();
            let top = body.top + ((body.h() - th) as i64 * self.scroll as i64 / most as i64) as i32;
            let hot = self.drag.is_some() || self.hot(&Hot::Thumb);
            let bw = self.sc(if hot { 6 } else { 3 });
            let right = w - self.sc(3);
            round_rect(dc, &RECT::new(right - bw, top, right, top + th), bw / 2, t.muted);
            self.hits.push((RECT::new(w - self.sc(12), top, w, top + th), Hot::Thumb));
        }

        // ---- the buttons below
        let y = h - foot;
        fill(dc, &RECT::new(0, y, w, h), t.bg);
        fill(dc, &RECT::new(0, y, w, y + 1), t.press);
        let items = [("\u{E838}", tr!("Open folder"), Act::Folder), ("\u{E774}", tr!("View online"), Act::Web), if now.mood == Mood::Paused { ("\u{E768}", tr!("Resume"), Act::Pause) } else { ("\u{E769}", tr!("Pause"), Act::Pause) }];
        let cw = (w - 2 * s8) / 3;
        for (i, (glyph, label, a)) in items.into_iter().enumerate() {
            let r = RECT::new(s8 + i as i32 * cw, y + self.sc(5), s8 + (i as i32 + 1) * cw, h - self.sc(5));
            if self.hot(&Hot::Act(a)) {
                round_rect(dc, &r, self.sc(4), t.hover);
            }
            text(dc, &RECT { bottom: r.top + s24 + self.sc(2), ..r }, glyph, self.look.icons(16), t.text, gui::CENTER);
            text(dc, &RECT { top: r.top + s24, ..r }, label, self.look.font(12, 400), t.text, gui::CENTER);
            self.hits.push((r, Hot::Act(a)));
        }
    }

    fn thumb_h(&self) -> i32 {
        let b = self.body.h() as i64;
        ((b * b / (self.content as i64).max(1)) as i32).max(self.sc(28)).min(self.body.h())
    }

    /// The line under the name: text, glyph and its color.
    fn state(&self, now: &Now, work: &Work) -> (String, char, u32) {
        let (green, orange) = (rgb(76, 175, 80), rgb(240, 150, 20));
        if let Some((s, at)) = &self.said {
            if at.elapsed() < Duration::from_secs(8) {
                return (s.lines().next().unwrap_or("").to_string(), '\u{E946}', self.blue());
            }
        }
        match now.mood {
            Mood::Paused => (tr!("Paused").into(), '\u{E769}', orange),
            Mood::SignedOut => (tr!("Not signed in").into(), '\u{E77B}', orange),
            Mood::Asking => (tr!("Waiting for your answer").into(), '\u{E7BA}', orange),
            Mood::Trouble => (now.text.clone(), '\u{E7BA}', orange),
            Mood::Busy if !work.active.is_empty() => {
                let up = work.active.iter().filter(|a| a.up).count();
                let t = match (up, work.active.len() - up) {
                    (u, 0) => tn!(u, "Uploading {0} file", "Uploading {0} files", u),
                    (0, d) => tn!(d, "Downloading {0} file", "Downloading {0} files", d),
                    (u, d) => tf!("Uploading {0}, downloading {1}", u, d),
                };
                (t, '\u{E895}', self.blue())
            }
            Mood::Busy => (tr!("Working on it. You can already use your files").into(), '\u{E895}', self.blue()),
            Mood::Synced if now.problems > 0 => (tn!(now.problems, "Synced, except {0} item", "Synced, except {0} items", count(now.problems)), '\u{E7BA}', orange),
            Mood::Synced => {
                let t = if now.text.starts_with("Up to date") || now.text.is_empty() { tr!("Backed up and synced").to_string() } else { now.text.clone() };
                (if now.space.is_empty() { t } else { format!("{t}  \u{00b7}  {}", now.space) }, '\u{E930}', green)
            }
        }
    }

    /// In the middle of an empty list.
    fn nothing(&self, dc: HDC, s: &str) -> i32 {
        let b = self.body;
        text(dc, &RECT::new(b.left + self.sc(32), b.top + self.sc(40), b.right - self.sc(32), b.bottom), s, self.look.font(13, 400), self.look.t.muted, gui::DT_CENTER | gui::DT_WORDBREAK);
        0
    }

    // Each draws its part of the list that can be seen and answers how tall all of it is.

    fn paint_activity(&mut self, dc: HDC, work: &Work) -> i32 {
        let (rh, pad, t) = (self.sc(64), self.sc(16), self.look.t);
        let n = work.active.len() + work.recent.len();
        if n == 0 {
            return self.nothing(dc, tr!("Nothing was synced lately. Uploads and downloads will be here."));
        }
        let b = self.body;
        let first = (self.scroll / rh) as usize;
        for i in first..n.min(first + (b.h() / rh) as usize + 2) {
            let y = b.top + i as i32 * rh - self.scroll;
            let row = RECT::new(self.sc(4), y + self.sc(2), b.right - self.sc(4), y + rh - self.sc(2));
            let active = work.active.get(i);
            let recent = i.checked_sub(work.active.len()).and_then(|i| work.recent.get(i));
            let Some(path) = active.map(|a| a.path.clone()).or(recent.map(|r| r.path.clone())) else { continue };
            let hot = Hot::Show(path.clone());
            if self.hot(&hot) {
                round_rect(dc, &row, self.sc(4), t.hover);
            }
            let icon = self.file_icon(&path, false);
            self.draw_icon(dc, pad, y + self.sc(18), self.sc(28), icon);
            let x = pad + self.sc(40);
            let at = |top: i32, h: i32| RECT::new(x, y + self.sc(top), b.right - pad, y + self.sc(top + h));
            text(dc, &at(6, 18), crate::disk::name_of(&path), self.look.font(13, 400), t.text, TOP);
            if let Some(a) = active {
                let s = format!("{}  \u{00b7}  {} of {}", if a.up { tr!("Uploading") } else { tr!("Downloading") }, size(a.done), size(a.size));
                text(dc, &at(24, 16), &s, self.look.font(12, 400), t.muted, TOP);
                self.bar(dc, at(46, 3), Some(if a.size == 0 { 1.0 } else { a.done as f64 / a.size as f64 }));
            } else if let Some(r) = recent {
                let did = format!("{} ", r.did.text());
                let f = self.look.font(12, 400);
                let line = at(24, 16);
                text(dc, &line, &did, f, t.muted, TOP);
                let folder = match crate::disk::parent_of(&path) {
                    "" => "OneDrive",
                    p => crate::disk::name_of(p),
                };
                text(dc, &RECT { left: x + text_width(dc, &did, f), ..line }, folder, f, self.blue(), TOP);
                text(dc, &at(41, 16), &ago(r.when), f, t.muted, TOP);
            }
            self.hits.push((row, hot));
        }
        n as i32 * rh
    }

    fn paint_files(&mut self, dc: HDC) -> i32 {
        let (rh, t) = (self.sc(32), self.look.t);
        let b = self.body;
        let (n, seen): (usize, Vec<(usize, i32, Result<Row, &'static str>)>) = {
            let lines = self.lines();
            let first = (self.scroll / rh) as usize;
            let part = lines.iter().enumerate().skip(first).take((b.h() / rh) as usize + 2);
            (lines.len(), part.map(|(i, (d, r))| (i, *d, r.map(|r| r.clone()))).collect())
        };
        for (i, depth, row) in seen {
            let y = b.top + i as i32 * rh - self.scroll;
            let mid = |x: i32, px: i32| RECT::new(x, y + (rh - px) / 2, x + px, y + (rh - px) / 2 + px);
            // so deep that the name would have no room: no further to the right
            let left = self.sc(12) + depth.min(9) * self.sc(18);
            let (box_x, icon_x) = (left + self.sc(20), left + self.sc(46));
            let r = match row {
                Ok(r) => r,
                Err(s) => {
                    text(dc, &RECT::new(box_x, y, b.right, y + rh), s, self.look.font(12, 400), t.muted, LINE);
                    continue;
                }
            };
            let whole = RECT::new(self.sc(4), y + 1, b.right - self.sc(4), y + rh - 1);
            let (open, check) = (Hot::Open(r.path.clone()), Hot::Check(r.path.clone()));
            if self.hot(&open) || self.hot(&check) {
                round_rect(dc, &whole, self.sc(4), t.hover);
            }
            let out = r.check == Check::Out;
            if r.dir && !out {
                let g = if self.open.contains(&r.path) { "\u{E70D}" } else { "\u{E76C}" };
                text(dc, &mid(left, self.sc(16)), g, self.look.icons(10), t.muted, gui::CENTER);
            }
            // the box
            let c = mid(box_x, self.sc(18));
            let on = matches!(r.check, Check::On | Check::Part);
            round_rect(dc, &c, self.sc(3), if on { self.blue() } else { t.muted });
            if !on {
                round_rect(dc, &c.inset(self.sc(1).max(1)), self.sc(2), t.bg);
            }
            match r.check {
                Check::On => text(dc, &c, "\u{E73E}", self.look.icons(12), rgb(255, 255, 255), gui::CENTER),
                Check::Part => {
                    let m = (c.top + c.bottom) / 2;
                    let half = self.sc(1).max(1);
                    fill(dc, &RECT::new(c.left + self.sc(4), m - half, c.right - self.sc(4), m + half), rgb(255, 255, 255));
                }
                _ => {}
            }
            let icon = self.file_icon(&r.path, r.dir);
            self.draw_icon(dc, icon_x, y + (rh - self.sc(18)) / 2, self.sc(18), icon);
            // where it is
            let state = RECT::new(b.right - self.sc(38), y, b.right - self.sc(14), y + rh);
            let (glyph, color) = match (r.check, r.here) {
                (Check::Out, _) => ("\u{E738}", t.muted),
                (_, true) => ("\u{E930}", rgb(76, 175, 80)),
                (Check::On, false) => ("\u{E895}", self.blue()),
                _ => ("\u{E753}", self.blue()),
            };
            text(dc, &state, glyph, self.look.icons(13), color, gui::CENTER);
            let mut right = state.left - self.sc(4);
            let small = self.look.font(12, 400);
            let note = if out { tr!("Not on this PC").to_string() } else if r.dir { String::new() } else { size(r.size) };
            if !note.is_empty() {
                let nr = RECT::new(icon_x, y, right, y + rh);
                text(dc, &nr, &note, small, t.muted, LINE | gui::DT_RIGHT);
                right -= text_width(dc, &note, small) + self.sc(8);
            }
            text(dc, &RECT::new(icon_x + self.sc(25), y, right, y + rh), r.name(), self.look.font(13, 400), if out { t.muted } else { t.text }, LINE);
            self.hits.push((whole, open));
            self.hits.push((RECT::new(box_x - self.sc(4), y, icon_x - self.sc(2), y + rh), check));
        }
        n as i32 * rh
    }

    fn paint_problems(&mut self, dc: HDC, list: &[String]) -> i32 {
        let (rh, pad, t) = (self.sc(68), self.sc(16), self.look.t);
        let b = self.body;
        let first = (self.scroll / rh) as usize;
        for (i, p) in list.iter().enumerate().skip(first).take((b.h() / rh) as usize + 2) {
            let y = b.top + i as i32 * rh - self.scroll;
            // "path: what happened"
            let (path, what) = p.split_once(": ").unwrap_or(("", p));
            let hot = Hot::Show(path.to_string());
            if self.hot(&hot) {
                round_rect(dc, &RECT::new(self.sc(4), y + self.sc(2), b.right - self.sc(4), y + rh - self.sc(2)), self.sc(4), t.hover);
            }
            let dot = RECT::new(pad, y + self.sc(12), pad + self.sc(8), y + self.sc(20));
            ellipse(dc, &dot, rgb(240, 150, 20), rgb(240, 150, 20), 1);
            let x = pad + self.sc(20);
            text(dc, &RECT::new(x, y + self.sc(6), b.right - pad, y + self.sc(25)), if path.is_empty() { "OneDrive" } else { path }, self.look.font(13, 400), t.text, TOP);
            text(dc, &RECT::new(x, y + self.sc(26), b.right - pad, y + rh - self.sc(6)), what, self.look.font(12, 400), t.muted, gui::DT_WORDBREAK | gui::DT_END_ELLIPSIS);
            self.hits.push((RECT::new(0, y, b.right, y + rh), hot));
        }
        list.len() as i32 * rh
    }
}
