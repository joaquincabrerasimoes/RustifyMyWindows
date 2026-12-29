//! The sound mixer: a popup that slides in from the right over the Quick
//! Settings card, with two tabs (only when Voicemeeter is installed):
//!
//! * Apps: output and input devices (click to make default), the master and
//!   microphone levels and the Windows Settings style volume mixer: one row
//!   per app (icon, name, mute, volume, slider, live meter) that expands to
//!   the app's output / input device, and "Reset" for every app.
//! * Voicemeeter: its strips (gain, mute, A1..B3 routing, device) and buses;
//!   each virtual input lists the apps playing into it with their own volume.
//!   When Voicemeeter is off, not installed or not running, a short note.
//!
//! The popup never takes activation (the Quick Settings window keeps the
//! focus), so it closes with its owner; it also closes when another window
//! becomes the foreground window, or with the back button.
use super::core::{self, Device, Endpoint, Session, SessionSource, CAPTURE, RENDER};
use super::vm;
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::popmenu::{self, Icon, PItem, Sub};
use crate::sys::*;
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, Ordering};
use std::time::Instant;

static MIXER: AtomicIsize = AtomicIsize::new(0);
/// Standalone test (`--mixer-test`): quit the message loop when closed.
static TEST: AtomicBool = AtomicBool::new(false);
/// The tab chosen last in this session (0 = none yet, 1 = Apps, 2 = Voicemeeter).
static LAST_TAB: AtomicU8 = AtomicU8::new(0);

const T_ANIM: usize = 1;
const T_POLL: usize = 2;
const T_METER: usize = 3;
const T_WATCH: usize = 4;
/// Test hook (BS_TEST_HOOKS): wp = scroll position in pixels.
const WM_TEST_SCROLL: u32 = WM_APP + 42;
/// Test hook (BS_TEST_HOOKS): wp = 0 Apps tab, 1 Voicemeeter tab.
const WM_TEST_TAB: u32 = WM_APP + 43;
/// Test hook (BS_TEST_HOOKS): expand / collapse the app row wp.
const WM_TEST_EXPAND: u32 = WM_APP + 44;
const ANIM_MS: f32 = 150.0;

// Layout, 96-dpi pixels.
const HEADER_H: i32 = 48;
const TABS_H: i32 = 40;
const FOOTER_H: i32 = 44;
const PAD: i32 = 12;
const SECTION_H: i32 = 34;
const DEV_ROW_H: i32 = 36;
const SLIDER_ROW_H: i32 = 42;
const APP_ROW_H: i32 = 66;
const STRIP_ROW_H: i32 = 96;
const BUS_ROW_H: i32 = 66;
const EMPTY_ROW_H: i32 = 34;
/// One device line of an expanded app row.
const EXPAND_LINE_H: i32 = 38;
const RESET_H: i32 = 84;
/// An app inside a Voicemeeter virtual input: name line + slider line.
const VM_APP_H: i32 = 54;
const VM_NO_APPS_H: i32 = 26;
const VM_NOTE_H: i32 = 150;
const SECTION_GAP: i32 = 8;
/// Fader range of Voicemeeter strips and buses in the mixer.
const VM_MAX_DB: f32 = 12.0;

const SECTIONS: [&str; 5] = ["Output", "Input", "Apps", "Voicemeeter inputs", "Voicemeeter buses"];

/// Test mode devices (id, name): Voicemeeter's three virtual inputs.
const FAKE_DEVICES: [(&str, &str); 3] = [
    ("{fake}.vaio", "Voicemeeter Input (VB-Audio Voicemeeter VAIO)"),
    ("{fake}.aux", "Voicemeeter AUX Input (VB-Audio Voicemeeter VAIO)"),
    ("{fake}.vaio3", "Voicemeeter VAIO3 Input (VB-Audio Voicemeeter VAIO)"),
];
/// Test mode apps: (name, exe for the icon, per-app output device, volume, muted).
const FAKE_APPS: [(&str, &str, Option<&str>, f32, bool); 4] = [
    ("Microsoft Edge", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", Some("{fake}.vaio"), 0.8, false),
    ("10.0.0.5 - Remote Desktop Connection", r"C:\Windows\System32\mstsc.exe", None, 1.0, false),
    ("File Explorer", r"C:\Windows\explorer.exe", Some("{fake}.aux"), 0.45, true),
    ("Windows PowerShell", r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe", Some("{fake}.vaio"), 0.6, false),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Apps,
    Vm,
}

impl Tab {
    fn sections(self) -> &'static [usize] {
        match self {
            Tab::Apps => &[0, 1, 2],
            Tab::Vm => &[3, 4],
        }
    }
    fn code(self) -> u8 {
        match self {
            Tab::Apps => 1,
            Tab::Vm => 2,
        }
    }
}

/// The tab the mixer opens on: the one chosen last in this session, else
/// Voicemeeter when it is enabled and running, else Apps.
fn initial_tab(last: u8, vm_available: bool) -> Tab {
    match last {
        1 => Tab::Apps,
        2 => Tab::Vm,
        _ if vm_available => Tab::Vm,
        _ => Tab::Apps,
    }
}

/// The Voicemeeter strip an app plays into: its per-app output device when it
/// has one, else the device its stream is on (the default output for apps that
/// follow the default). None when that device is not a Voicemeeter virtual
/// input of this edition. `hw_strips` / `strips`: `Kind::layout().0` and the
/// strip count.
fn vm_strip_of_app(per_app: Option<&str>, session_dev: Option<&str>, outs: &[Device], hw_strips: usize, strips: usize) -> Option<usize> {
    let id = per_app.or(session_dev).or_else(|| outs.iter().find(|d| d.default).map(|d| d.id.as_str()))?;
    let d = outs.iter().find(|d| d.id.eq_ignore_ascii_case(id))?;
    let si = hw_strips + vm::virtual_input_of_device(&d.name)?;
    (si < strips).then_some(si)
}

pub fn is_open() -> bool {
    let h = MIXER.load(Ordering::SeqCst);
    h != 0 && unsafe { IsWindow(h) } != 0
}

#[allow(dead_code)] // via audio::close_mixer
pub fn hwnd() -> HWND {
    MIXER.load(Ordering::SeqCst)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sl {
    Out,
    In,
    App(usize),
    Strip(usize),
    Bus(usize),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hot {
    None,
    Back,
    More,
    Section(usize),
    OutDev(usize),
    InDev(usize),
    Tab(Tab),
    Mute(Sl),
    Slider(Sl),
    Expand(usize),
    AppOut(usize),
    AppIn(usize),
    Reset,
    Route(usize, usize),
    StripDevice(usize),
    BusDevice(usize),
}

struct App {
    pid: u32,
    name: String,
    exe: String,
    system: bool,
    /// Indices into `Mixer::sessions`.
    sessions: Vec<usize>,
    /// Render device (index into `outs`) of the first session.
    device: usize,
    volume: f32,
    muted: bool,
    peak: f32,
}

struct Mixer {
    owner: HWND,
    alone: bool,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    anim: Instant,
    closing: bool,
    offset: i32,
    /// The foreground window was the owner or us at least once.
    seen_fg: bool,
    in_menu: bool,
    hot: Hot,
    rects: Vec<(RECT, Hot)>,
    tracks: Vec<(Sl, i32, i32)>,
    drag: Option<Sl>,
    scroll: gfx::VScroll,
    scroll_drag: bool,
    collapsed: [bool; 5],
    ticks: u32,
    tab: Tab,
    /// Apps (pid, 0 = system sounds) whose row shows its devices.
    expanded: HashSet<u32>,
    /// Test mode (BS_TEST_HOOKS + BS_MIXER_FAKE_APPS): made-up apps and
    /// Voicemeeter devices, and nothing is ever changed.
    fake: bool,
    vm_installed: bool,
    // ---- data
    outs: Vec<Device>,
    ins: Vec<Device>,
    out_ep: Option<Endpoint>,
    in_ep: Option<Endpoint>,
    out_val: (f32, bool),
    in_val: (f32, bool),
    out_peak: f32,
    in_peak: f32,
    source: SessionSource,
    sessions: Vec<Session>,
    apps: Vec<App>,
    names: HashMap<u32, (String, String)>,
    icons: HashMap<String, HICON>,
    /// Per-app devices (render, capture) from IAudioPolicyConfigFactory.
    app_dev: HashMap<u32, (Option<String>, Option<String>)>,
    vm: Option<vm::Snapshot>,
    strip_lv: Vec<f32>,
    bus_lv: Vec<f32>,
    /// Apps (indices into `apps`) playing into each Voicemeeter strip.
    strip_apps: Vec<Vec<usize>>,
}

fn bg_color(t: &Theme) -> COLORREF {
    if t.dark {
        gfx::rgb(36, 36, 36)
    } else {
        gfx::rgb(249, 249, 249)
    }
}
fn card_color(t: &Theme) -> COLORREF {
    if t.dark {
        gfx::rgb(44, 44, 44)
    } else {
        gfx::rgb(255, 255, 255)
    }
}

fn device_glyph(name: &str, capture: bool) -> char {
    let n = name.to_ascii_lowercase();
    if capture {
        '\u{E720}'
    } else if n.contains("headphone") || n.contains("headset") || n.contains("earphone") {
        '\u{E7F6}'
    } else if n.contains("hdmi") || n.contains("display") || n.contains("nvidia") || n.contains("monitor") {
        '\u{E7F4}'
    } else {
        '\u{E7F5}'
    }
}

fn volume_glyph(v: f32, muted: bool) -> char {
    if muted {
        g::MUTE
    } else if v <= 0.0 {
        g::VOLUME0
    } else if v < 0.34 {
        g::VOLUME1
    } else if v < 0.67 {
        g::VOLUME2
    } else {
        g::VOLUME3
    }
}

/// "Speakers (Focusrite USB Audio)" -> ("Speakers", "Focusrite USB Audio").
fn split_name(name: &str) -> (&str, &str) {
    match (name.find(" ("), name.ends_with(')')) {
        (Some(i), true) if i > 0 => (&name[..i], &name[i + 2..name.len() - 1]),
        _ => (name, ""),
    }
}

/// Linear peak to a 0..1 bar with a 60 dB scale (Voicemeeter levels).
fn level_bar(l: f32) -> f32 {
    if l <= 0.0 {
        return 0.0;
    }
    ((20.0 * l.log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

pub fn open(owner: HWND, area: RECT, alone: bool) {
    if is_open() {
        return;
    }
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Mixer>("BS_Mixer", CS_DBLCLKS, IDC_ARROW));
    let center = POINT { x: (area.left + area.right) / 2, y: (area.top + area.bottom) / 2 };
    let dpi = unsafe {
        let m = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(m, 0, &mut dx, &mut dy) == 0 {
            dx
        } else {
            96
        }
    };
    let work = monitor_info_at(center).rcWork;
    let mut m = Mixer {
        owner,
        alone,
        dpi,
        fonts: Fonts::new(dpi),
        bb: Default::default(),
        anim: Instant::now(),
        closing: false,
        offset: gfx::width(&area),
        seen_fg: false,
        in_menu: false,
        hot: Hot::None,
        rects: vec![],
        tracks: vec![],
        drag: None,
        scroll: Default::default(),
        scroll_drag: false,
        collapsed: [false; 5],
        ticks: 0,
        tab: Tab::Apps,
        expanded: HashSet::new(),
        fake: std::env::var_os("BS_TEST_HOOKS").is_some() && std::env::var_os("BS_MIXER_FAKE_APPS").is_some(),
        vm_installed: vm::installed(),
        outs: vec![],
        ins: vec![],
        out_ep: None,
        in_ep: None,
        out_val: (0.0, false),
        in_val: (0.0, false),
        out_peak: 0.0,
        in_peak: 0.0,
        source: SessionSource::new(),
        sessions: vec![],
        apps: vec![],
        names: HashMap::new(),
        icons: HashMap::new(),
        app_dev: HashMap::new(),
        vm: None,
        strip_lv: vec![],
        bus_lv: vec![],
        strip_apps: vec![],
    };
    m.refresh_devices();
    m.refresh();
    if m.has_tabs() {
        m.tab = initial_tab(LAST_TAB.load(Ordering::SeqCst), m.vm.is_some());
    }
    let s = |v| sc(v, dpi);
    let w = gfx::width(&area).max(s(300));
    // Tall enough for either tab, so switching tabs keeps the size.
    let vm_h = if m.has_tabs() { m.content_height(Tab::Vm) } else { 0 };
    let want = m.top_h() + s(FOOTER_H) + m.content_height(Tab::Apps).max(vm_h);
    // Taller than the card when needed, but not a full-height column.
    let max_h = (gfx::height(&work) - s(24)).min(s(720).max(gfx::height(&area))).max(s(200));
    let h = want.max(gfx::height(&area)).min(max_h);
    // Grow upward when the card sits in the lower half (taskbar at the bottom).
    let grow_up = area.top - work.top > work.bottom - area.bottom;
    let mut y = if grow_up { area.bottom - h } else { area.top };
    y = y.clamp(work.top + s(12).min(gfx::height(&work) - h).max(0), (work.bottom - h).max(work.top));
    let x = area.left.min(work.right - w);
    m.offset = if alone { 0 } else { w };
    let hwnd = create_window(m, "BS_Mixer", "Sound mixer", WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, x, y, w, h, owner);
    if hwnd == 0 {
        return;
    }
    MIXER.store(hwnd, Ordering::SeqCst);
    unsafe {
        if alone {
            let r = sc(16, dpi);
            SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w + 1, h + 1, r, r), 0);
            crate::slide::open(hwnd);
        } else {
            // Fully clipped until the first animation frame.
            SetWindowRgn(hwnd, CreateRectRgn(0, 0, 0, 0), 0);
            SetTimer(hwnd, T_ANIM, 10, std::ptr::null());
        }
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetTimer(hwnd, T_POLL, 500, std::ptr::null());
        SetTimer(hwnd, T_METER, 50, std::ptr::null());
        SetTimer(hwnd, T_WATCH, 100, std::ptr::null());
    }
}

/// `--mixer-test`: the mixer on its own above the bottom-right corner of the
/// primary work area, as Quick Settings would show it. Read-only until clicked.
pub fn run_test() {
    TEST.store(true, Ordering::SeqCst);
    let work = monitor_info_at(POINT { x: 0, y: 0 }).rcWork;
    let dpi = unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let (mut dx, mut dy) = (96u32, 96u32);
        if GetDpiForMonitor(m, 0, &mut dx, &mut dy) == 0 {
            dx
        } else {
            96
        }
    };
    let (w, h) = (sc(360, dpi), sc(380, dpi));
    let area = gfx::rcw(work.right - w - sc(12, dpi), work.bottom - h - sc(12, dpi), w, h);
    // BS_MIXER_OWNER=1: a stand-in for the Quick Settings window owns the
    // mixer (closing it must take the mixer along).
    let owner = if std::env::var_os("BS_MIXER_OWNER").is_some() {
        static REG: std::sync::Once = std::sync::Once::new();
        REG.call_once(|| register_class::<TestOwner>("BS_MixerTestOwner", 0, IDC_ARROW));
        let h = create_window(TestOwner, "BS_MixerTestOwner", "Quick settings (test)", WS_POPUP | WS_VISIBLE, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, area.left, area.top, w, h, 0);
        force_foreground(h);
        h
    } else {
        0
    };
    open(owner, area, false);
    if is_open() {
        message_loop();
    }
}

struct TestOwner;
impl Wnd for TestOwner {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let dc = BeginPaint(hwnd, &mut ps);
                    let t = gfx::theme();
                    let r = client_rect(hwnd);
                    gfx::fill(dc, &r, bg_color(&t));
                    gfx::label(dc, "  Quick Settings stand-in", &gfx::rc(0, 0, r.right, sc(40, dpi_of(hwnd))), t.dim, GetStockObject(17 /*DEFAULT_GUI_FONT*/));
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            _ => None,
        }
    }
}

/// Slide duration; BS_MIXER_ANIM_MS (with BS_TEST_HOOKS) slows it for tests.
fn anim_ms() -> f32 {
    if std::env::var_os("BS_TEST_HOOKS").is_some() {
        if let Some(v) = std::env::var("BS_MIXER_ANIM_MS").ok().and_then(|v| v.parse::<f32>().ok()) {
            return v.max(1.0);
        }
    }
    ANIM_MS
}

/// `--audio-probe <file>`: write what the audio code reads (devices, sessions,
/// per-app devices, Voicemeeter parameters) to a text file. Read-only.
pub fn probe(out: &str) {
    let mut s = String::new();
    for (flow, name) in [(RENDER, "Render"), (CAPTURE, "Capture")] {
        s.push_str(&format!("== {name} devices (default {:?})\n", core::default_id(flow)));
        for d in core::devices(flow) {
            s.push_str(&format!("  {}{} [{}]  vm-strip {:?}\n", if d.default { "* " } else { "  " }, d.name, d.id, vm::virtual_input_of_device(&d.name)));
        }
    }
    if let Some(ep) = Endpoint::default(RENDER) {
        s.push_str(&format!("== Default output volume {:?} peak {:.3} ({})\n", ep.get(), ep.peak(), ep.name));
    }
    if let Some(ep) = Endpoint::default(CAPTURE) {
        s.push_str(&format!("== Default input volume {:?} ({})\n", ep.get(), ep.name));
    }
    s.push_str(&format!("== master() {:?}\n", super::master()));
    s.push_str(&format!("== Per-app device interface available: {}\n", core::per_app_supported()));
    let outs = core::devices(RENDER);
    let mut src = SessionSource::new();
    s.push_str("== Sessions\n");
    for x in src.sessions(&outs) {
        let exe = process_path(x.pid).unwrap_or_default();
        s.push_str(&format!(
            "  pid {} system {} active {} dev {:?} vol {:?} peak {:.3} name {:?} exe {:?} desc {:?} app-out {:?} app-in {:?}\n",
            x.pid,
            x.system,
            x.active,
            outs.get(x.device).map(|d| d.name.as_str()),
            x.get(),
            x.peak(),
            core::indirect_string(&x.display),
            exe,
            core::file_description(&exe),
            core::app_device(x.pid, RENDER),
            core::app_device(x.pid, CAPTURE)
        ));
    }
    s.push_str(&format!("== Voicemeeter installed {}\n", vm::installed()));
    match vm::probe() {
        Some(snap) => {
            s.push_str(&format!("  {:?}\n", snap.kind));
            for (i, st) in snap.strips.iter().enumerate() {
                s.push_str(&format!("  strip {i} {:?}: {st:?} level {:.3}\n", snap.strip_name(i), vm::level(false, snap.kind, i)));
            }
            for (i, b) in snap.buses.iter().enumerate() {
                s.push_str(&format!("  bus {i} {:?}: {b:?} level {:.3}\n", snap.bus_name(i), vm::level(true, snap.kind, i)));
            }
            s.push_str(&format!("  output devices: {:?}\n", vm::devices(true)));
            s.push_str(&format!("  input devices: {:?}\n", vm::devices(false)));
        }
        None => s.push_str("  not connected\n"),
    }
    vm::shutdown();
    let _ = std::fs::write(out, s);
}

impl Drop for Mixer {
    fn drop(&mut self) {
        for (_, i) in self.icons.drain() {
            if i != 0 {
                unsafe { DestroyIcon(i) };
            }
        }
    }
}

impl Mixer {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    // ------------------------------------------------------------ data

    fn refresh_devices(&mut self) {
        self.outs = core::devices(RENDER);
        self.ins = core::devices(CAPTURE);
        if self.fake {
            for (id, name) in FAKE_DEVICES {
                self.outs.push(Device { id: id.to_string(), name: name.to_string(), default: false });
            }
        }
        let out_id = self.outs.iter().find(|d| d.default).map(|d| d.id.clone());
        if self.out_ep.as_ref().map(|e| e.id.clone()) != out_id {
            self.out_ep = Endpoint::default(RENDER);
        }
        let in_id = self.ins.iter().find(|d| d.default).map(|d| d.id.clone());
        if self.in_ep.as_ref().map(|e| e.id.clone()) != in_id {
            self.in_ep = Endpoint::default(CAPTURE);
        }
    }

    /// Volumes, sessions and Voicemeeter parameters.
    fn refresh(&mut self) {
        self.out_val = self.out_ep.as_ref().and_then(|e| e.get()).unwrap_or((0.0, false));
        self.in_val = self.in_ep.as_ref().and_then(|e| e.get()).unwrap_or((0.0, false));
        if self.drag.is_none() {
            self.rebuild_apps();
        } else {
            self.update_app_values();
        }
        vm::poll();
        self.vm = vm::snapshot();
        if let Some(v) = &self.vm {
            self.strip_lv.resize(v.strips.len(), 0.0);
            self.bus_lv.resize(v.buses.len(), 0.0);
        }
        self.map_strip_apps();
    }

    /// Which apps play into which Voicemeeter virtual input.
    fn map_strip_apps(&mut self) {
        let Some(v) = &self.vm else {
            self.strip_apps.clear();
            return;
        };
        let mut map = vec![vec![]; v.strips.len()];
        let hw = v.kind.layout().0;
        for (i, a) in self.apps.iter().enumerate() {
            let per_app = if a.system { None } else { self.app_dev.get(&a.pid).and_then(|x| x.0.as_deref()) };
            let session = self.outs.get(a.device).map(|d| d.id.as_str());
            if let Some(si) = vm_strip_of_app(per_app, session, &self.outs, hw, v.strips.len()) {
                map[si].push(i);
            }
        }
        self.strip_apps = map;
    }

    fn rebuild_apps(&mut self) {
        let old_peaks: HashMap<u32, f32> = self.apps.iter().map(|a| (a.pid, a.peak)).collect();
        self.sessions = self.source.sessions(&self.outs);
        let mut apps: Vec<App> = vec![];
        for (si, x) in self.sessions.iter().enumerate() {
            let key = if x.system { 0 } else { x.pid };
            if let Some(a) = apps.iter_mut().find(|a| a.pid == key) {
                // Show the device the app is actually playing on (an active
                // session wins, then the default device).
                let cur = &self.sessions[a.sessions[0]];
                let better = (x.active && !cur.active) || (x.active == cur.active && self.outs.get(x.device).is_some_and(|d| d.default) && !self.outs.get(a.device).is_some_and(|d| d.default));
                if better {
                    a.device = x.device;
                    a.sessions.insert(0, si);
                } else {
                    a.sessions.push(si);
                }
                continue;
            }
            if !self.names.contains_key(&key) {
                let exe = if x.system { String::new() } else { process_path(x.pid).unwrap_or_default() };
                if !x.system && exe.is_empty() {
                    // The process is gone (or inaccessible): skip dead sessions.
                    if !x.active {
                        continue;
                    }
                }
                let name = if x.system {
                    "System sounds".to_string()
                } else {
                    let d = core::indirect_string(&x.display);
                    if !d.trim().is_empty() {
                        d
                    } else if let Some(desc) = core::file_description(&exe) {
                        desc
                    } else if !exe.is_empty() {
                        split_ext(file_name(&exe)).0.to_string()
                    } else {
                        format!("Process {}", x.pid)
                    }
                };
                self.names.insert(key, (name, exe));
            }
            let (name, exe) = self.names.get(&key).cloned().unwrap_or_default();
            let (volume, muted) = x.get().unwrap_or((1.0, false));
            apps.push(App { pid: key, name, exe, system: x.system, sessions: vec![si], device: x.device, volume, muted, peak: old_peaks.get(&key).copied().unwrap_or(0.0) });
        }
        if self.fake {
            for (k, (name, exe, dev, vol, muted)) in FAKE_APPS.iter().enumerate() {
                let pid = 0x7FFF_0001 + k as u32;
                let id = dev.map(|d| d.to_string());
                let device = id.as_deref().and_then(|id| self.outs.iter().position(|d| d.id == id)).or_else(|| self.outs.iter().position(|d| d.default)).unwrap_or(0);
                self.app_dev.insert(pid, (id, None));
                apps.push(App { pid, name: name.to_string(), exe: exe.to_string(), system: false, sessions: vec![], device, volume: *vol, muted: *muted, peak: 0.0 });
            }
        }
        apps.sort_by(|a, b| b.system.cmp(&a.system).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        for a in &apps {
            if !a.system && !self.app_dev.contains_key(&a.pid) {
                self.app_dev.insert(a.pid, (core::app_device(a.pid, RENDER), core::app_device(a.pid, CAPTURE)));
            }
            if !a.exe.is_empty() && !self.icons.contains_key(&a.exe) {
                let mut sfi: SHFILEINFOW = zeroed();
                // ours show the icon chosen for them
                sfi.hIcon = crate::appicons::of_window(&a.exe, None).map_or(0, |i| unsafe { CopyIcon(crate::appicons::hicon(i, 32)) });
                if sfi.hIcon == 0 {
                    unsafe { SHGetFileInfoW(wz(&a.exe).as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) };
                }
                self.icons.insert(a.exe.clone(), sfi.hIcon);
            }
        }
        self.apps = apps;
    }

    fn update_app_values(&mut self) {
        for a in &mut self.apps {
            if let Some((v, m)) = a.sessions.first().and_then(|&i| self.sessions.get(i)).and_then(|s| s.get()) {
                a.volume = v;
                a.muted = m;
            }
        }
    }

    fn update_meters(&mut self) -> bool {
        let decay = |old: f32, new: f32| if new >= old { new } else { (old * 0.8).max(new) };
        let mut changed = false;
        let mut set = |slot: &mut f32, v: f32| {
            if (*slot - v).abs() > 0.004 {
                changed = true;
            }
            *slot = v;
        };
        let o = decay(self.out_peak, self.out_ep.as_ref().map(|e| e.peak()).unwrap_or(0.0));
        set(&mut self.out_peak, o);
        let i = decay(self.in_peak, self.in_ep.as_ref().map(|e| e.peak()).unwrap_or(0.0));
        set(&mut self.in_peak, i);
        for a in &mut self.apps {
            let p = a.sessions.iter().filter_map(|&i| self.sessions.get(i)).map(|s| s.peak()).fold(0.0f32, f32::max);
            let p = decay(a.peak, p);
            set(&mut a.peak, p);
        }
        if let Some(v) = &self.vm {
            for i in 0..v.strips.len().min(self.strip_lv.len()) {
                let p = decay(self.strip_lv[i], level_bar(vm::level(false, v.kind, i)));
                set(&mut self.strip_lv[i], p);
            }
            for i in 0..v.buses.len().min(self.bus_lv.len()) {
                let p = decay(self.bus_lv[i], level_bar(vm::level(true, v.kind, i)));
                set(&mut self.bus_lv[i], p);
            }
        }
        changed
    }

    fn slider_value(&self, sl: Sl) -> (f32, bool) {
        match sl {
            Sl::Out => self.out_val,
            Sl::In => self.in_val,
            Sl::App(i) => self.apps.get(i).map(|a| (a.volume, a.muted)).unwrap_or((0.0, false)),
            Sl::Strip(i) => self.vm.as_ref().and_then(|v| v.strips.get(i)).map(|s| (super::db_to_slider(s.gain, VM_MAX_DB), s.mute)).unwrap_or((0.0, false)),
            Sl::Bus(i) => self.vm.as_ref().and_then(|v| v.buses.get(i)).map(|s| (super::db_to_slider(s.gain, VM_MAX_DB), s.mute)).unwrap_or((0.0, false)),
        }
    }

    fn set_slider(&mut self, sl: Sl, v: f32) {
        if self.fake {
            return;
        }
        let v = v.clamp(0.0, 1.0);
        match sl {
            Sl::Out => {
                if let Some(e) = &self.out_ep {
                    e.set_level(v);
                    self.out_val = (v, e.get().is_some_and(|x| x.1));
                }
            }
            Sl::In => {
                if let Some(e) = &self.in_ep {
                    e.set_level(v);
                    self.in_val = (v, e.get().is_some_and(|x| x.1));
                }
            }
            Sl::App(i) => {
                if let Some(a) = self.apps.get_mut(i) {
                    for &si in &a.sessions {
                        if let Some(s) = self.sessions.get(si) {
                            s.set_level(v);
                            if v > 0.0 && a.muted {
                                s.set_mute(false);
                            }
                        }
                    }
                    a.volume = v;
                    if v > 0.0 {
                        a.muted = false;
                    }
                }
            }
            Sl::Strip(i) => {
                vm::set_strip_gain(i, super::slider_to_db(v, VM_MAX_DB));
                self.vm = vm::snapshot();
            }
            Sl::Bus(i) => {
                vm::set_bus_gain(i, super::slider_to_db(v, VM_MAX_DB));
                self.vm = vm::snapshot();
            }
        }
    }

    /// Put a Voicemeeter gain at 0 dB. False for the other sliders, where 0 is silence.
    fn reset_gain(&mut self, sl: Sl) -> bool {
        match sl {
            _ if self.fake => return false,
            Sl::Strip(i) => vm::set_strip_gain(i, 0.0),
            Sl::Bus(i) => vm::set_bus_gain(i, 0.0),
            _ => return false,
        }
        self.vm = vm::snapshot();
        true
    }

    fn toggle_mute(&mut self, sl: Sl) {
        if self.fake {
            return;
        }
        let (_, m) = self.slider_value(sl);
        match sl {
            Sl::Out => {
                if let Some(e) = &self.out_ep {
                    e.set_mute(!m);
                    self.out_val = e.get().unwrap_or(self.out_val);
                }
            }
            Sl::In => {
                if let Some(e) = &self.in_ep {
                    e.set_mute(!m);
                    self.in_val = e.get().unwrap_or(self.in_val);
                }
            }
            Sl::App(i) => {
                if let Some(a) = self.apps.get_mut(i) {
                    for &si in &a.sessions {
                        if let Some(s) = self.sessions.get(si) {
                            s.set_mute(!m);
                        }
                    }
                    a.muted = !m;
                }
            }
            Sl::Strip(i) => {
                vm::set_strip_mute(i, !m);
                self.vm = vm::snapshot();
            }
            Sl::Bus(i) => {
                vm::set_bus_mute(i, !m);
                self.vm = vm::snapshot();
            }
        }
    }

    // ------------------------------------------------------------ layout

    fn section_visible(&self, k: usize) -> bool {
        k < 3 || self.vm.is_some()
    }

    fn expandable(&self, a: &App) -> bool {
        !a.system && core::per_app_supported()
    }

    /// Height of the app row `i` in the Apps tab (taller when expanded).
    fn app_row_h(&self, i: usize) -> i32 {
        let open = self.apps.get(i).is_some_and(|a| self.expandable(a) && self.expanded.contains(&a.pid));
        self.s(APP_ROW_H) + if open { self.s(EXPAND_LINE_H) * 2 + self.s(6) } else { 0 }
    }

    /// Height of strip `i` in the Voicemeeter tab: virtual inputs list their apps.
    fn strip_row_h(&self, i: usize) -> i32 {
        let virt = self.vm.as_ref().is_some_and(|v| v.kind.strip_is_virtual(i));
        if !virt {
            return self.s(STRIP_ROW_H);
        }
        let n = self.strip_apps.get(i).map(|a| a.len()).unwrap_or(0) as i32;
        self.s(STRIP_ROW_H) + if n == 0 { self.s(VM_NO_APPS_H) } else { self.s(VM_APP_H) * n + self.s(6) }
    }

    fn content_height(&self, tab: Tab) -> i32 {
        let s = |v| self.s(v);
        let mut y = s(4);
        if tab == Tab::Vm && self.vm.is_none() {
            return y + s(VM_NOTE_H);
        }
        for &k in tab.sections() {
            if !self.section_visible(k) {
                continue;
            }
            y += s(SECTION_H);
            if !self.collapsed[k] {
                y += match k {
                    0 => s(DEV_ROW_H) * (self.outs.len().max(1) as i32) + s(SLIDER_ROW_H),
                    1 => s(DEV_ROW_H) * (self.ins.len().max(1) as i32) + s(SLIDER_ROW_H),
                    2 => {
                        if self.apps.is_empty() {
                            s(EMPTY_ROW_H)
                        } else {
                            (0..self.apps.len()).map(|i| self.app_row_h(i)).sum()
                        }
                    }
                    3 => (0..self.vm.as_ref().map(|v| v.strips.len()).unwrap_or(0)).map(|i| self.strip_row_h(i)).sum(),
                    _ => s(BUS_ROW_H) * self.vm.as_ref().map(|v| v.buses.len()).unwrap_or(0) as i32,
                };
            }
            y += s(SECTION_GAP);
        }
        if tab == Tab::Apps && core::per_app_supported() {
            y += s(RESET_H);
        }
        y
    }

    fn view_rect(&self, w: i32, h: i32) -> RECT {
        gfx::rc(0, self.top_h(), w, h - self.s(FOOTER_H))
    }

    /// Without Voicemeeter (or with its integration turned off) there is only the Apps view, and no tabs.
    fn has_tabs(&self) -> bool {
        self.vm.is_some() || (self.vm_installed && crate::config::get().vm_enabled)
    }
    /// The title, and the tabs when there are any.
    fn top_h(&self) -> i32 {
        self.s(if self.has_tabs() { HEADER_H + TABS_H } else { HEADER_H })
    }

    fn set_tab(&mut self, tab: Tab) {
        LAST_TAB.store(tab.code(), Ordering::SeqCst);
        if self.tab != tab {
            self.tab = tab;
            self.scroll.pos = 0;
            self.drag = None;
        }
    }

    // ------------------------------------------------------------ drawing

    fn draw(&mut self, dc: HDC, w: i32, h: i32) {
        let t = gfx::theme();
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        self.rects.clear();
        self.tracks.clear();
        let full = gfx::rc(0, 0, w, h);
        gfx::fill(dc, &full, bg_color(&t));
        // ---- header
        let back = gfx::rcw(s(8), s(8), s(32), s(32));
        if !self.alone {
            if self.hot == Hot::Back {
                gfx::round_fill(dc, &back, s(4), t.hover);
            }
            gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_LEFT, &back, t.text);
            self.rects.push((back, Hot::Back));
        }
        gfx::label(dc, if self.alone { "Volume" } else { "Sound mixer" }, &gfx::rc(s(if self.alone { 16 } else { 48 }), s(8), w - s(12), s(40)), t.text, self.fonts.title);
        if let Some(v) = &self.vm {
            let tag = v.kind.name();
            let tw = gfx::measure(dc, self.fonts.small, tag) + s(16);
            let tr = gfx::rc(w - s(12) - tw, s(14), w - s(12), s(34));
            gfx::round_fill(dc, &tr, s(10), gfx::blend(t.accent, bg_color(&t), 0.18));
            gfx::text(dc, tag, &tr, t.text, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        }
        // ---- tabs
        if self.has_tabs() {
            self.draw_tabs(dc, w, &t);
        } else {
            self.tab = Tab::Apps;
        }
        // ---- content
        let view = self.view_rect(w, h);
        gfx::hline(dc, 0, w, view.top - 1, t.border);
        self.scroll.set(self.content_height(self.tab), gfx::height(&view));
        unsafe {
            let sv = SaveDC(dc);
            IntersectClipRect(dc, view.left, view.top, view.right, view.bottom);
            self.draw_content(dc, w, view.top - self.scroll.pos, &view, &t);
            let track = gfx::rc(w - s(10), view.top, w, view.bottom);
            self.scroll.draw(dc, &track, &t, self.dpi);
            RestoreDC(dc, sv);
        }
        // ---- footer
        gfx::hline(dc, 0, w, view.bottom, t.border);
        let label = "More volume settings";
        let lw = gfx::measure(dc, self.fonts.ui, label) + s(20);
        let more = gfx::rc(s(8), view.bottom + s(6), s(8) + lw, h - s(6));
        if self.hot == Hot::More {
            gfx::round_fill(dc, &more, s(4), t.hover);
        }
        gfx::text(dc, label, &more, t.accent, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        self.rects.push((more, Hot::More));
        gfx::round_frame(dc, &gfx::rc(0, 0, w, h), s(8), t.border);
    }

    /// The two tabs under the title: a segmented control, the selected half
    /// raised with an accent underline.
    fn draw_tabs(&mut self, dc: HDC, w: i32, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let bar = gfx::rc(s(PAD), s(HEADER_H) + s(2), w - s(PAD), s(HEADER_H + TABS_H) - s(6));
        gfx::round_fill(dc, &bar, s(6), gfx::blend(card_color(t), bg_color(t), 0.5));
        gfx::round_frame(dc, &bar, s(6), t.border);
        let half = gfx::width(&bar) / 2;
        for (k, (tab, label)) in [(Tab::Apps, "Apps"), (Tab::Vm, "Voicemeeter")].into_iter().enumerate() {
            let l = bar.left + half * k as i32;
            let r = if k == 0 { l + half } else { bar.right };
            let cell = gfx::rc(l + s(3), bar.top + s(3), r - s(3), bar.bottom - s(3));
            let sel = self.tab == tab;
            if sel {
                gfx::round_fill(dc, &cell, s(4), card_color(t));
                gfx::round_frame(dc, &cell, s(4), t.border);
                let uw = s(18);
                let cx = (cell.left + cell.right) / 2;
                gfx::round_fill(dc, &gfx::rc(cx - uw / 2, cell.bottom - s(4), cx + uw / 2, cell.bottom - s(1)), s(2), t.accent);
            } else if self.hot == Hot::Tab(tab) {
                gfx::round_fill(dc, &cell, s(4), t.hover);
            }
            let font = if sel { self.fonts.bold } else { self.fonts.ui };
            let gl = if tab == Tab::Apps { g::APPS } else { '\u{E9E9}' };
            let tw = gfx::measure(dc, font, label);
            let gw = s(22);
            let x0 = (cell.left + cell.right - tw - gw) / 2;
            let tr = gfx::rc(cell.left, cell.top, cell.right, cell.bottom - s(2));
            gfx::glyph(dc, self.fonts.icon_sm, gl, &gfx::rc(x0, tr.top, x0 + s(16), tr.bottom), if sel { t.accent } else { t.dim });
            gfx::text(dc, label, &gfx::rc(x0 + gw, tr.top, cell.right, tr.bottom), if sel { t.text } else { t.dim }, font, DT_SINGLELINE | DT_VCENTER);
            self.rects.push((cell, Hot::Tab(tab)));
        }
    }

    fn push(&mut self, r: RECT, h: Hot, view: &RECT) {
        if gfx::intersects(&r, view) {
            let c = gfx::rc(r.left, r.top.max(view.top), r.right, r.bottom.min(view.bottom));
            self.rects.push((c, h));
        }
    }

    fn draw_content(&mut self, dc: HDC, w: i32, mut y: i32, view: &RECT, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        y += s(4);
        if self.tab == Tab::Vm && self.vm.is_none() {
            self.draw_vm_note(dc, w, y, t);
            return;
        }
        for &k in self.tab.sections() {
            if !self.section_visible(k) {
                continue;
            }
            // section header
            let hr = gfx::rc(s(PAD) - s(4), y, w - s(PAD) + s(4), y + s(SECTION_H) - s(2));
            if self.hot == Hot::Section(k) {
                gfx::round_fill(dc, &hr, s(4), t.hover);
            }
            gfx::label(dc, SECTIONS[k], &gfx::rc(hr.left + s(4), hr.top, hr.right - s(32), hr.bottom), t.text, self.fonts.bold);
            gfx::glyph(dc, self.fonts.icon_sm, if self.collapsed[k] { g::CHEVRON_DOWN } else { g::CHEVRON_UP }, &gfx::rc(hr.right - s(30), hr.top, hr.right - s(4), hr.bottom), t.dim);
            self.push(hr, Hot::Section(k), view);
            y += s(SECTION_H);
            if !self.collapsed[k] {
                y = match k {
                    0 | 1 => self.draw_devices(dc, w, y, view, t, k == 1),
                    2 => self.draw_apps(dc, w, y, view, t),
                    3 => self.draw_strips(dc, w, y, view, t),
                    _ => self.draw_buses(dc, w, y, view, t),
                };
            }
            y += s(SECTION_GAP);
        }
        if self.tab == Tab::Apps && core::per_app_supported() {
            self.draw_reset(dc, w, y, view, t);
        }
    }

    /// Word-wrapped text, vertically centred in `r`.
    fn wrapped(&self, dc: HDC, text: &str, r: &RECT, c: COLORREF, font: HFONT) {
        let ws: Vec<u16> = text.encode_utf16().collect();
        let mut m = *r;
        unsafe {
            SelectObject(dc, font);
            DrawTextW(dc, ws.as_ptr(), ws.len() as i32, &mut m, DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
        }
        let th = gfx::height(&m).min(gfx::height(r));
        let top = r.top + (gfx::height(r) - th) / 2;
        gfx::text(dc, text, &gfx::rc(r.left, top, r.right, top + th), c, font, DT_WORDBREAK | DT_END_ELLIPSIS);
    }

    /// The Voicemeeter tab without Voicemeeter: why, and where to go instead.
    fn draw_vm_note(&mut self, dc: HDC, w: i32, y: i32, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let card = gfx::rc(s(PAD), y + s(4), w - s(PAD), y + s(VM_NOTE_H) - s(4));
        gfx::round_fill(dc, &card, s(6), card_color(t));
        gfx::glyph(dc, self.fonts.icon, g::INFO, &gfx::rcw(card.left + s(12), card.top + s(12), s(24), s(24)), t.dim);
        gfx::label(dc, "Voicemeeter isn't available", &gfx::rc(card.left + s(44), card.top + s(12), card.right - s(12), card.top + s(36)), t.text, self.fonts.bold);
        let why = "Voicemeeter is not running. Start Voicemeeter to control its inputs, buses and the apps playing into it here.";
        let body = format!("{why}\n\nThe Apps tab still controls the volume and devices of every app.");
        gfx::text(dc, &body, &gfx::rc(card.left + s(44), card.top + s(40), card.right - s(14), card.bottom - s(8)), t.dim, self.fonts.small, DT_WORDBREAK | DT_END_ELLIPSIS);
    }

    /// "Reset sound devices and volumes for all apps to the recommended defaults".
    fn draw_reset(&mut self, dc: HDC, w: i32, y: i32, view: &RECT, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let r = gfx::rc(s(PAD), y, w - s(PAD), y + s(RESET_H) - s(8));
        if r.bottom < view.top || r.top > view.bottom {
            return;
        }
        gfx::round_fill(dc, &r, s(6), card_color(t));
        let cy = (r.top + r.bottom) / 2;
        let bw = gfx::measure(dc, self.fonts.ui, "Reset") + s(36);
        let br = gfx::rc(r.right - s(12) - bw, cy - s(16), r.right - s(12), cy + s(16));
        gfx::round_fill(dc, &br, s(4), if self.hot == Hot::Reset { t.hover } else { gfx::blend(t.text, card_color(t), 0.08) });
        gfx::round_frame(dc, &br, s(4), t.border);
        gfx::text(dc, "Reset", &br, t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        self.push(br, Hot::Reset, view);
        let tr = gfx::rc(r.left + s(14), r.top + s(6), br.left - s(12), r.bottom - s(6));
        self.wrapped(dc, "Reset sound devices and volumes for all apps to the recommended defaults", &tr, t.text, self.fonts.small);
    }

    fn draw_devices(&mut self, dc: HDC, w: i32, mut y: i32, view: &RECT, t: &Theme, capture: bool) -> i32 {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let devs = if capture { self.ins.clone() } else { self.outs.clone() };
        if devs.is_empty() {
            gfx::label(dc, if capture { "No input devices" } else { "No output devices" }, &gfx::rc(s(PAD + 8), y, w - s(PAD), y + s(DEV_ROW_H)), t.dim, self.fonts.ui);
            y += s(DEV_ROW_H);
        }
        for (i, d) in devs.iter().enumerate() {
            let r = gfx::rc(s(PAD), y + s(1), w - s(PAD), y + s(DEV_ROW_H) - s(1));
            let hot = if capture { Hot::InDev(i) } else { Hot::OutDev(i) };
            if d.default {
                gfx::round_fill(dc, &r, s(5), if self.hot == hot { gfx::blend(t.accent, bg_color(t), 0.26) } else { gfx::blend(t.accent, bg_color(t), 0.16) });
                gfx::round_fill(dc, &gfx::rc(r.left, r.top + s(10), r.left + s(3), r.bottom - s(10)), s(2), t.accent);
            } else if self.hot == hot {
                gfx::round_fill(dc, &r, s(5), t.hover);
            }
            gfx::glyph(dc, self.fonts.icon, device_glyph(&d.name, capture), &gfx::rc(r.left + s(8), r.top, r.left + s(36), r.bottom), t.text);
            let mut right = r.right - s(8);
            if d.default {
                gfx::glyph(dc, self.fonts.icon_sm, g::CHECK, &gfx::rc(r.right - s(30), r.top, r.right - s(6), r.bottom), t.accent);
                right = r.right - s(34);
            }
            // "Speakers" then the adapter dimmed; a Voicemeeter virtual input
            // shows the strip it feeds instead.
            let (main, mut detail) = split_name(&d.name);
            let mut detail_s = detail.to_string();
            if let (false, Some(v), Some(vi)) = (capture, &self.vm, vm::virtual_input_of_device(&d.name)) {
                let si = v.kind.layout().0 + vi;
                if si < v.strips.len() {
                    detail_s = format!("\u{2192} {}", v.strip_name(si));
                }
            }
            detail = &detail_s;
            let font = if d.default { self.fonts.bold } else { self.fonts.ui };
            let nr = gfx::rc(r.left + s(44), r.top, right, r.bottom);
            gfx::label(dc, main, &nr, t.text, font);
            let mw = gfx::measure(dc, font, main);
            if !detail.is_empty() && nr.left + mw + s(30) < nr.right {
                gfx::label(dc, detail, &gfx::rc(nr.left + mw + s(8), nr.top, nr.right, nr.bottom), t.dim, self.fonts.small);
            }
            self.push(r, hot, view);
            y += s(DEV_ROW_H);
        }
        let sl = if capture { Sl::In } else { Sl::Out };
        let peak = if capture { self.in_peak } else { self.out_peak };
        let row = gfx::rc(s(PAD), y, w - s(PAD), y + s(SLIDER_ROW_H));
        self.draw_slider_row(dc, &row, sl, Some(peak), false, false, view, t, capture);
        y + s(SLIDER_ROW_H)
    }

    /// Mute button, slider and value in `row`; `val_left` puts the value
    /// between the mute button and the slider (Windows volume mixer style).
    #[allow(clippy::too_many_arguments)]
    fn draw_slider_row(&mut self, dc: HDC, row: &RECT, sl: Sl, peak: Option<f32>, db: bool, val_left: bool, view: &RECT, t: &Theme, mic: bool) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let (v, muted) = self.slider_value(sl);
        let cy = (row.top + row.bottom) / 2;
        let mb = gfx::rc(row.left + s(2), cy - s(16), row.left + s(34), cy + s(16));
        let vm_mute = matches!(sl, Sl::Strip(_) | Sl::Bus(_));
        if vm_mute && muted {
            gfx::round_fill(dc, &mb, s(5), t.danger);
        } else if self.hot == Hot::Mute(sl) {
            gfx::round_fill(dc, &mb, s(5), t.hover);
        }
        let gl = if mic {
            if muted {
                '\u{EC54}'
            } else {
                '\u{E720}'
            }
        } else {
            volume_glyph(v, muted)
        };
        gfx::glyph(dc, self.fonts.icon, gl, &mb, if vm_mute && muted { gfx::rgb(255, 255, 255) } else { t.text });
        self.push(mb, Hot::Mute(sl), view);
        let val_w = if db { s(62) } else { s(36) };
        let sr = if val_left { gfx::rc(mb.right + s(2) + val_w, row.top, row.right, row.bottom) } else { gfx::rc(mb.right + s(6), row.top, row.right - val_w - s(4), row.bottom) };
        let (l, r) = (sr.left + s(10), sr.right - s(10));
        let x = l + ((r - l) as f32 * v).round() as i32;
        let color = if muted { t.dim } else { t.accent };
        gfx::round_fill(dc, &gfx::rc(l, cy - s(2), r, cy + s(2)), s(2), t.border);
        gfx::round_fill(dc, &gfx::rc(l, cy - s(2), x.max(l + s(4)), cy + s(2)), s(2), color);
        if let Some(p) = peak {
            if p > 0.002 {
                let px = l + ((r - l) as f32 * p.clamp(0.0, 1.0)).round() as i32;
                gfx::round_fill(dc, &gfx::rc(l, cy + s(6), px.max(l + s(2)), cy + s(8)), s(1), gfx::blend(t.accent, bg_color(t), 0.7));
            }
        }
        // Windows 11 thumb: a ring in the background colour around the accent dot.
        let k = s(20);
        let knob = gfx::rcw(x - k / 2, cy - k / 2, k, k);
        let hot = self.hot == Hot::Slider(sl) || self.drag == Some(sl);
        gfx::round_fill(dc, &knob, k / 2, card_color(t));
        gfx::round_frame(dc, &knob, k / 2, t.border);
        let d = if hot { s(14) } else { s(10) };
        gfx::round_fill(dc, &gfx::rcw(x - d / 2, cy - d / 2, d, d), d / 2, color);
        self.push(sr, Hot::Slider(sl), view);
        self.tracks.push((sl, l, r));
        let txt = if db {
            match sl {
                Sl::Strip(i) => self.vm.as_ref().and_then(|x| x.strips.get(i)).map(|x| super::fmt_db(x.gain)).unwrap_or_default(),
                Sl::Bus(i) => self.vm.as_ref().and_then(|x| x.buses.get(i)).map(|x| super::fmt_db(x.gain)).unwrap_or_default(),
                _ => String::new(),
            }
        } else {
            format!("{}", (v * 100.0).round() as i32)
        };
        let vr = if val_left { gfx::rc(mb.right + s(2), row.top, mb.right + s(2) + val_w, row.bottom) } else { gfx::rc(row.right - val_w, row.top, row.right, row.bottom) };
        gfx::text(dc, &txt, &vr, t.text, if db { self.fonts.small } else { self.fonts.ui }, DT_SINGLELINE | (if val_left { DT_CENTER } else { DT_RIGHT }) | DT_VCENTER);
    }

    /// A drop-down chip right aligned on a row line; returns its rect.
    fn draw_chip(&mut self, dc: HDC, right: i32, top: i32, max_w: i32, text: &str, hot: Hot, view: &RECT, t: &Theme) -> RECT {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let tw = gfx::measure(dc, self.fonts.small, text) + s(34);
        let cw = tw.min(max_w).max(s(60));
        let r = gfx::rc(right - cw, top, right, top + s(24));
        gfx::round_fill(dc, &r, s(4), if self.hot == hot { t.hover } else { card_color(t) });
        gfx::round_frame(dc, &r, s(4), t.border);
        gfx::label(dc, text, &gfx::rc(r.left + s(8), r.top, r.right - s(22), r.bottom), t.text, self.fonts.small);
        gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_DOWN, &gfx::rc(r.right - s(22), r.top, r.right - s(4), r.bottom), t.dim);
        self.push(r, hot, view);
        r
    }

    /// What the Output / Input device choice of an app shows.
    fn app_device_label(&self, a: &App, capture: bool) -> String {
        if a.system {
            return "Default".into();
        }
        let cur = self.app_dev.get(&a.pid).and_then(|x| if capture { x.1.clone() } else { x.0.clone() });
        let list = if capture { &self.ins } else { &self.outs };
        match cur {
            Some(id) => list.iter().find(|d| d.id.eq_ignore_ascii_case(&id)).map(|d| d.name.clone()).unwrap_or_else(|| "Other device".into()),
            None => "Default".into(),
        }
    }

    fn draw_app_icon(&self, dc: HDC, exe: &str, system: bool, r: &RECT, t: &Theme) {
        match self.icons.get(exe).copied().filter(|&h| h != 0) {
            Some(ic) => crate::thumbs::draw_hicon(dc, ic, r.left, r.top, gfx::width(r)),
            None => gfx::glyph(dc, if gfx::width(r) < sc(20, self.dpi) { self.fonts.icon_sm } else { self.fonts.icon }, if system { '\u{E7F5}' } else { g::APPS }, r, t.text),
        }
    }

    /// The Apps section: the Windows volume mixer rows. Icon and name on the
    /// first line, then mute, value and slider; the chevron on the right opens
    /// the app's output and input device choices.
    fn draw_apps(&mut self, dc: HDC, w: i32, mut y: i32, view: &RECT, t: &Theme) -> i32 {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        if self.apps.is_empty() {
            gfx::label(dc, "No apps are using audio", &gfx::rc(s(PAD + 8), y, w - s(PAD), y + s(EMPTY_ROW_H)), t.dim, self.fonts.ui);
            return y + s(EMPTY_ROW_H);
        }
        for i in 0..self.apps.len() {
            let rh = self.app_row_h(i);
            let row = gfx::rc(s(PAD), y, w - s(PAD), y + rh - s(4));
            if row.bottom >= view.top && row.top <= view.bottom {
                gfx::round_fill(dc, &row, s(6), card_color(t));
                let a = &self.apps[i];
                let (name, exe, system, peak, pid) = (a.name.clone(), a.exe.clone(), a.system, a.peak, a.pid);
                let can_expand = self.expandable(a);
                let open = can_expand && self.expanded.contains(&pid);
                let (out_label, in_label) = (self.app_device_label(a, false), self.app_device_label(a, true));
                let ir = gfx::rcw(row.left + s(10), row.top + s(7), s(20), s(20));
                self.draw_app_icon(dc, &exe, system, &ir, t);
                // chevron (expand), centred on the collapsed row
                let top_h = s(APP_ROW_H) - s(4);
                let cr = gfx::rcw(row.right - s(38), row.top + top_h / 2 - s(16), s(32), s(32));
                if can_expand {
                    if self.hot == Hot::Expand(i) {
                        gfx::round_fill(dc, &cr, s(4), t.hover);
                    }
                    gfx::glyph(dc, self.fonts.icon_sm, if open { g::CHEVRON_UP } else { g::CHEVRON_DOWN }, &cr, t.dim);
                    self.push(cr, Hot::Expand(i), view);
                }
                // name + the Voicemeeter strip the stream lands on
                let nr = gfx::rc(ir.right + s(10), row.top + s(4), cr.left - s(4), row.top + s(30));
                let nw = gfx::measure(dc, self.fonts.ui, &name);
                gfx::label(dc, &name, &nr, t.text, self.fonts.ui);
                let strip = self.strip_apps.iter().position(|v| v.contains(&i));
                if let (Some(v), Some(si)) = (&self.vm, strip) {
                    let tag = format!("\u{2192} {}", v.strip_name(si));
                    if nr.left + nw + s(8) + gfx::measure(dc, self.fonts.small, &tag) <= nr.right {
                        gfx::label(dc, &tag, &gfx::rc(nr.left + nw + s(8), nr.top, nr.right, nr.bottom), t.dim, self.fonts.small);
                    }
                }
                let sr = gfx::rc(row.left + s(4), row.top + s(28), cr.left - s(2), row.top + top_h - s(2));
                self.draw_slider_row(dc, &sr, Sl::App(i), Some(peak), false, true, view, t, false);
                if open {
                    let y0 = row.top + top_h;
                    gfx::hline(dc, row.left + s(12), row.right - s(12), y0, t.border);
                    for (k, (label, cur, hot)) in [("Output device", out_label, Hot::AppOut(i)), ("Input device", in_label, Hot::AppIn(i))].into_iter().enumerate() {
                        let lt = y0 + s(3) + s(EXPAND_LINE_H) * k as i32;
                        let line = gfx::rc(row.left + s(14), lt, row.right - s(10), lt + s(EXPAND_LINE_H));
                        gfx::glyph(dc, self.fonts.icon_sm, if k == 0 { '\u{E7F5}' } else { '\u{E720}' }, &gfx::rc(line.left, line.top, line.left + s(16), line.bottom), t.dim);
                        let c = self.draw_chip(dc, line.right, line.top + (s(EXPAND_LINE_H) - s(24)) / 2, gfx::width(&line) * 58 / 100, &cur, hot, view, t);
                        gfx::label(dc, label, &gfx::rc(line.left + s(24), line.top, c.left - s(6), line.bottom), t.text, self.fonts.small);
                    }
                }
            }
            y += rh;
        }
        y
    }

    /// The apps playing into Voicemeeter strip `si`, inside its card from
    /// `top`: icon and name, then mute, slider and value.
    fn draw_strip_apps(&mut self, dc: HDC, card: &RECT, top: i32, si: usize, view: &RECT, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let list = self.strip_apps.get(si).cloned().unwrap_or_default();
        gfx::hline(dc, card.left + s(12), card.right - s(12), top, t.border);
        if list.is_empty() {
            gfx::label(dc, "No apps are playing here", &gfx::rc(card.left + s(44), top + s(2), card.right - s(12), top + s(VM_NO_APPS_H) - s(2)), t.dim, self.fonts.small);
            return;
        }
        let mut y = top + s(4);
        for ai in list {
            let Some(a) = self.apps.get(ai) else { continue };
            let (name, exe, system, peak) = (a.name.clone(), a.exe.clone(), a.system, a.peak);
            let line = gfx::rc(card.left + s(14), y, card.right - s(8), y + s(VM_APP_H));
            if line.bottom >= view.top && line.top <= view.bottom {
                let inner = gfx::rc(line.left, line.top + s(1), line.right, line.bottom - s(3));
                gfx::round_fill(dc, &inner, s(5), gfx::blend(card_color(t), bg_color(t), 0.55));
                let ir = gfx::rcw(inner.left + s(8), inner.top + s(5), s(16), s(16));
                self.draw_app_icon(dc, &exe, system, &ir, t);
                gfx::label(dc, &name, &gfx::rc(ir.right + s(8), inner.top + s(2), inner.right - s(8), inner.top + s(24)), t.text, self.fonts.small);
                let sr = gfx::rc(inner.left + s(2), inner.top + s(20), inner.right - s(6), inner.bottom - s(1));
                self.draw_slider_row(dc, &sr, Sl::App(ai), Some(peak), false, false, view, t, false);
            }
            y += s(VM_APP_H);
        }
    }

    fn draw_strips(&mut self, dc: HDC, w: i32, mut y: i32, view: &RECT, t: &Theme) -> i32 {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let Some(v) = self.vm.clone() else { return y };
        let buses = v.kind.bus_names();
        for i in 0..v.strips.len() {
            let rh = self.strip_row_h(i);
            let row = gfx::rc(s(PAD), y, w - s(PAD), y + rh - s(4));
            if row.bottom >= view.top && row.top <= view.bottom {
                gfx::round_fill(dc, &row, s(6), card_color(t));
                let st = &v.strips[i];
                let virt = v.kind.strip_is_virtual(i);
                let name_right = if !virt {
                    let txt = if st.device.is_empty() { "No device".to_string() } else { st.device.clone() };
                    let c = self.draw_chip(dc, row.right - s(8), row.top + s(5), gfx::width(&row) * 48 / 100, &txt, Hot::StripDevice(i), view, t);
                    c.left - s(8)
                } else {
                    let tag = "Virtual";
                    let tw = gfx::measure(dc, self.fonts.small, tag);
                    gfx::label(dc, tag, &gfx::rc(row.right - s(10) - tw, row.top + s(4), row.right - s(8), row.top + s(30)), t.dim, self.fonts.small);
                    row.right - s(18) - tw
                };
                gfx::glyph(dc, self.fonts.icon, if virt { '\u{E7F5}' } else { '\u{E720}' }, &gfx::rcw(row.left + s(10), row.top + s(7), s(20), s(20)), t.text);
                gfx::label(dc, &v.strip_name(i), &gfx::rc(row.left + s(40), row.top + s(4), name_right, row.top + s(30)), t.text, self.fonts.ui);
                let sr = gfx::rc(row.left + s(4), row.top + s(28), row.right - s(8), row.top + s(62));
                let lv = self.strip_lv.get(i).copied();
                self.draw_slider_row(dc, &sr, Sl::Strip(i), lv, true, false, view, t, false);
                // routing buttons
                let bw = s(30);
                let mut x = row.left + s(44);
                for (b, bn) in buses.iter().enumerate() {
                    let on = st.routes.get(b).copied().unwrap_or(false);
                    let br = gfx::rc(x, row.top + s(64), x + bw, row.top + s(86));
                    let hot = self.hot == Hot::Route(i, b);
                    if on {
                        gfx::round_fill(dc, &br, s(4), if hot { gfx::blend(t.accent, t.text, 0.85) } else { t.accent });
                    } else {
                        gfx::round_fill(dc, &br, s(4), if hot { t.hover } else { card_color(t) });
                        gfx::round_frame(dc, &br, s(4), t.border);
                    }
                    gfx::text(dc, bn, &br, if on { t.accent_text } else { t.dim }, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                    self.push(br, Hot::Route(i, b), view);
                    x += bw + s(4);
                }
                if virt {
                    self.draw_strip_apps(dc, &row, row.top + s(STRIP_ROW_H) - s(4), i, view, t);
                }
            }
            y += rh;
        }
        y
    }

    fn draw_buses(&mut self, dc: HDC, w: i32, mut y: i32, view: &RECT, t: &Theme) -> i32 {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let Some(v) = self.vm.clone() else { return y };
        for i in 0..v.buses.len() {
            let row = gfx::rc(s(PAD), y, w - s(PAD), y + s(BUS_ROW_H) - s(4));
            if row.bottom >= view.top && row.top <= view.bottom {
                gfx::round_fill(dc, &row, s(6), card_color(t));
                let b = &v.buses[i];
                let virt = v.kind.bus_is_virtual(i);
                let mut name_right = row.right - s(8);
                if !virt {
                    let txt = if b.device.is_empty() { "No device".to_string() } else { b.device.clone() };
                    let c = self.draw_chip(dc, row.right - s(8), row.top + s(5), gfx::width(&row) * 52 / 100, &txt, Hot::BusDevice(i), view, t);
                    name_right = c.left - s(8);
                }
                gfx::glyph(dc, self.fonts.icon, if virt { '\u{E8D6}' } else { '\u{E7F5}' }, &gfx::rcw(row.left + s(10), row.top + s(7), s(20), s(20)), t.text);
                gfx::label(dc, &v.bus_name(i), &gfx::rc(row.left + s(40), row.top + s(4), name_right, row.top + s(30)), t.text, self.fonts.ui);
                let sr = gfx::rc(row.left + s(4), row.top + s(28), row.right - s(8), row.bottom - s(2));
                let lv = self.bus_lv.get(i).copied();
                self.draw_slider_row(dc, &sr, Sl::Bus(i), lv, true, false, view, t, false);
            }
            y += s(BUS_ROW_H);
        }
        y
    }

    // ------------------------------------------------------------ input

    fn hit(&self, x: i32, y: i32) -> Hot {
        if self.offset != 0 {
            return Hot::None;
        }
        self.rects.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| *h).unwrap_or(Hot::None)
    }

    fn value_at(&self, sl: Sl, x: i32) -> Option<f32> {
        let &(_, l, r) = self.tracks.iter().find(|(s, _, _)| *s == sl)?;
        Some(((x - l) as f32 / (r - l).max(1) as f32).clamp(0.0, 1.0))
    }

    fn menu_owner(&self, hwnd: HWND) -> HWND {
        if self.owner != 0 {
            self.owner
        } else {
            hwnd
        }
    }

    fn rect_of(&self, h: Hot) -> Option<RECT> {
        self.rects.iter().find(|(_, x)| *x == h).map(|(r, _)| *r)
    }

    /// Show one of our menus under the control `h`; returns the chosen id.
    fn menu(&mut self, hwnd: HWND, h: Hot, items: Vec<PItem>) -> Option<u32> {
        let r = self.rect_of(h)?;
        let mut p = POINT { x: r.left, y: r.bottom + self.s(2) };
        unsafe { ClientToScreen(hwnd, &mut p) };
        self.in_menu = true;
        let owner = self.menu_owner(hwnd);
        let res = popmenu::track(owner, p.x, p.y, items, &mut |_| vec![], false);
        self.in_menu = false;
        res
    }

    /// The Output device / Input device choice of app `i` (expanded row).
    fn app_device_menu(&mut self, hwnd: HWND, i: usize, capture: bool) {
        let Some(a) = self.apps.get(i) else { return };
        let pid = a.pid;
        let (cur_out, cur_in) = self.app_dev.get(&pid).cloned().unwrap_or((None, None));
        let cur = if capture { cur_in } else { cur_out };
        let list = if capture { self.ins.clone() } else { self.outs.clone() };
        let same = |a: &Option<String>, b: &str| a.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(b));
        let def_glyph = if capture { '\u{E720}' } else { '\u{E7F5}' };
        let mut items = vec![PItem::new(1, "Default", Icon::Glyph(def_glyph)).checked(cur.is_none()), PItem::sep()];
        for (k, d) in list.iter().enumerate() {
            items.push(PItem::new(100 + k as u32, &d.name.replace('&', "&&"), Icon::Glyph(device_glyph(&d.name, capture))).checked(same(&cur, &d.id)));
        }
        let h = if capture { Hot::AppIn(i) } else { Hot::AppOut(i) };
        let Some(id) = self.menu(hwnd, h, items) else { return };
        let dev = match id {
            1 => None,
            100.. => match list.get(id as usize - 100) {
                Some(d) => Some(d.id.clone()),
                None => return,
            },
            _ => return,
        };
        if self.fake {
            return;
        }
        let flow = if capture { CAPTURE } else { RENDER };
        core::set_app_device(pid, flow, dev.as_deref());
        self.app_dev.insert(pid, (core::app_device(pid, RENDER), core::app_device(pid, CAPTURE)));
        self.map_strip_apps();
    }

    /// "Reset": every app back to the default devices and to 100% volume.
    fn reset_apps(&mut self) {
        if self.fake {
            return;
        }
        if !core::clear_app_devices() {
            for a in self.apps.iter().filter(|a| !a.system) {
                core::set_app_device(a.pid, RENDER, None);
                core::set_app_device(a.pid, CAPTURE, None);
            }
        }
        for x in &self.sessions {
            x.set_level(1.0);
        }
        self.app_dev.clear();
        self.rebuild_apps();
        self.map_strip_apps();
    }

    fn vm_device_menu(&mut self, hwnd: HWND, h: Hot, bus: bool, i: usize) {
        let cur = self.vm.as_ref().and_then(|v| if bus { v.buses.get(i).map(|b| b.device.clone()) } else { v.strips.get(i).map(|s| s.device.clone()) }).unwrap_or_default();
        let list = vm::devices(bus);
        let mut items = vec![PItem::new(1, "No device", Icon::Glyph(g::CLOSE)).checked(cur.is_empty()), PItem::sep()];
        let mut subs: Vec<(i32, Vec<PItem>)> = vec![];
        for (k, (ty, name)) in list.iter().enumerate() {
            if vm::device_param(bus, i, *ty).is_none() {
                continue;
            }
            let it = PItem::new(100 + k as u32, &name.replace('&', "&&"), Icon::None).checked(*name == cur);
            // WDM (the recommended driver type) at the top level, the others in submenus.
            if *ty == vm::DEV_WDM {
                items.push(it);
            } else if let Some(sv) = subs.iter_mut().find(|(t, _)| t == ty) {
                sv.1.push(it);
            } else {
                subs.push((*ty, vec![it]));
            }
        }
        if !subs.is_empty() {
            items.push(PItem::sep());
            for (ty, v) in subs {
                items.push(PItem::new(0, vm::dev_type_name(ty), Icon::None).sub(Sub::Items(v)));
            }
        }
        let Some(id) = self.menu(hwnd, h, items) else { return };
        if id == 1 {
            vm::set_device(bus, i, vm::DEV_WDM, "");
        } else if let Some((ty, name)) = id.checked_sub(100).and_then(|k| list.get(k as usize)) {
            vm::set_device(bus, i, *ty, name);
        }
        vm::poll();
        self.vm = vm::snapshot();
    }

    fn click(&mut self, hwnd: HWND, h: Hot) {
        match h {
            Hot::Back => {
                self.start_close(hwnd);
                return;
            }
            Hot::More => {
                shell_exec(hwnd, "ms-settings:apps-volume", "", None, None);
                if self.owner != 0 {
                    unsafe { PostMessageW(self.owner, WM_CLOSE, 0, 0) };
                }
                self.start_close(hwnd);
                return;
            }
            Hot::Section(k) => {
                self.collapsed[k] = !self.collapsed[k];
            }
            Hot::Tab(tab) => self.set_tab(tab),
            Hot::Expand(i) => {
                if let Some(pid) = self.apps.get(i).map(|a| a.pid) {
                    if !self.expanded.remove(&pid) {
                        self.expanded.insert(pid);
                    }
                }
            }
            Hot::AppOut(i) => self.app_device_menu(hwnd, i, false),
            Hot::AppIn(i) => self.app_device_menu(hwnd, i, true),
            Hot::Reset => self.reset_apps(),
            // Test mode never changes anything below.
            _ if self.fake && !matches!(h, Hot::Slider(_) | Hot::None) => {}
            Hot::OutDev(i) | Hot::InDev(i) => {
                let list = if matches!(h, Hot::OutDev(_)) { &self.outs } else { &self.ins };
                if let Some(d) = list.get(i).filter(|d| !d.default) {
                    core::set_default_device(&d.id.clone());
                    self.refresh_devices();
                    self.refresh();
                }
            }
            Hot::Mute(sl) => self.toggle_mute(sl),
            Hot::Route(i, b) => {
                let on = self.vm.as_ref().and_then(|v| v.strips.get(i)).and_then(|s| s.routes.get(b)).copied().unwrap_or(false);
                vm::set_route(i, b, !on);
                self.vm = vm::snapshot();
            }
            Hot::StripDevice(i) => self.vm_device_menu(hwnd, h, false, i),
            Hot::BusDevice(i) => self.vm_device_menu(hwnd, h, true, i),
            Hot::Slider(_) | Hot::None => {}
        }
        invalidate(hwnd);
    }

    // ------------------------------------------------------------ animation

    fn start_close(&mut self, hwnd: HWND) {
        if self.closing {
            return;
        }
        if self.alone {
            // the volume icon's panel: nothing under it to go back to
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
            return;
        }
        self.closing = true;
        self.anim = Instant::now();
        self.drag = None;
        unsafe {
            ReleaseCapture();
            SetTimer(hwnd, T_ANIM, 10, std::ptr::null());
        }
    }

    /// Advance the slide; true when it finished.
    fn step(&mut self, hwnd: HWND) -> bool {
        let w = client_rect(hwnd).right;
        let h = client_rect(hwnd).bottom;
        let t = (self.anim.elapsed().as_secs_f32() * 1000.0 / anim_ms()).clamp(0.0, 1.0);
        let off = if self.closing {
            (w as f32 * t * t) as i32
        } else {
            let e = 1.0 - (1.0 - t).powi(3);
            (w as f32 * (1.0 - e)).round() as i32
        };
        self.offset = off;
        unsafe {
            let r = self.s(16);
            let rgn = if off >= w { CreateRectRgn(0, 0, 0, 0) } else { CreateRoundRectRgn(off, 0, w + 1, h + 1, r, r) };
            SetWindowRgn(hwnd, rgn, 1);
        }
        invalidate(hwnd);
        t >= 1.0
    }

    fn watch(&mut self, hwnd: HWND) {
        if self.owner == 0 || self.closing {
            return;
        }
        unsafe {
            if IsWindow(self.owner) == 0 || IsWindowVisible(self.owner) == 0 {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
                return;
            }
            let fg = GetForegroundWindow();
            let ours = fg == self.owner || fg == hwnd || (fg != 0 && GetAncestor(fg, GA_ROOTOWNER) == self.owner);
            if ours {
                self.seen_fg = true;
            } else if self.seen_fg && !self.in_menu && !popmenu::active() && self.drag.is_none() {
                // Another app took the foreground: Quick Settings and the mixer go away.
                PostMessageW(self.owner, WM_CLOSE, 0, 0);
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
    }
}

impl Wnd for Mixer {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                crate::app::register(hwnd);
                Some(0)
            }
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    self.draw(dc, r.right, r.bottom);
                    // Slide: the content enters from the right edge.
                    let off = self.offset.clamp(0, r.right);
                    if off < r.right {
                        BitBlt(wdc, off, 0, r.right - off, r.bottom, dc, 0, 0, SRCCOPY);
                    }
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_ACTIVATE => {
                // We never ask for activation; if we get it and lose it to a
                // window that is not our owner, close like a flyout.
                if loword(wp) == 0 && self.owner != 0 && lp as HWND != self.owner && !self.in_menu {
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
                None
            }
            WM_TIMER => {
                match wp {
                    T_ANIM => {
                        if self.step(hwnd) {
                            unsafe { KillTimer(hwnd, T_ANIM) };
                            if self.closing {
                                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                            }
                        }
                    }
                    // while a slider is dragged it only sends: nothing is read back, which made it stutter
                    T_POLL | T_METER if self.drag.is_some() => {}
                    T_POLL if !self.in_menu => {
                        self.ticks += 1;
                        let def_changed = self.ticks % 4 == 0 && {
                            let o = core::default_id(RENDER);
                            let i = core::default_id(CAPTURE);
                            o != self.outs.iter().find(|d| d.default).map(|d| d.id.clone()) || i != self.ins.iter().find(|d| d.default).map(|d| d.id.clone())
                        };
                        if self.ticks % 8 == 0 || def_changed {
                            self.refresh_devices();
                        }
                        self.refresh();
                        invalidate(hwnd);
                    }
                    T_METER if !self.in_menu => {
                        if self.update_meters() {
                            invalidate(hwnd);
                        }
                    }
                    T_WATCH => self.watch(hwnd),
                    _ => {}
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let (x, y) = (x_of(lp), y_of(lp));
                if self.scroll_drag {
                    let r = client_rect(hwnd);
                    let view = self.view_rect(r.right, r.bottom);
                    let track = gfx::rc(r.right - self.s(10), view.top, r.right, view.bottom);
                    if self.scroll.drag_to(y, &track) {
                        invalidate(hwnd);
                    }
                    return Some(0);
                }
                if let Some(sl) = self.drag {
                    if let Some(v) = self.value_at(sl, x) {
                        self.set_slider(sl, v);
                        invalidate(hwnd);
                    }
                    return Some(0);
                }
                let h = self.hit(x, y);
                let r = client_rect(hwnd);
                let hot_scroll = x >= r.right - self.s(12);
                if h != self.hot || hot_scroll != self.scroll.hot {
                    self.hot = h;
                    self.scroll.hot = hot_scroll;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if self.drag.is_none() {
                    self.hot = Hot::None;
                    self.scroll.hot = false;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = (x_of(lp), y_of(lp));
                if self.offset != 0 || self.closing {
                    return Some(0);
                }
                let r = client_rect(hwnd);
                let view = self.view_rect(r.right, r.bottom);
                let track = gfx::rc(r.right - self.s(10), view.top, r.right, view.bottom);
                if self.scroll.press(x, y, &track) {
                    self.scroll_drag = true;
                    unsafe { SetCapture(hwnd) };
                    invalidate(hwnd);
                    return Some(0);
                }
                if let Hot::Slider(sl) = self.hit(x, y) {
                    // twice on a gain: back to 0 dB (not a drag, or the hand's next move would change it)
                    if msg == WM_LBUTTONDBLCLK && self.reset_gain(sl) {
                        invalidate(hwnd);
                        return Some(0);
                    }
                    self.drag = Some(sl);
                    unsafe { SetCapture(hwnd) };
                    if let Some(v) = self.value_at(sl, x) {
                        self.set_slider(sl, v);
                    }
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.scroll_drag {
                    self.scroll_drag = false;
                    self.scroll.release();
                    unsafe { ReleaseCapture() };
                    invalidate(hwnd);
                    return Some(0);
                }
                if self.drag.take().is_some() {
                    unsafe { ReleaseCapture() };
                    invalidate(hwnd);
                    return Some(0);
                }
                let h = self.hit(x_of(lp), y_of(lp));
                self.click(hwnd, h);
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd {
                    self.drag = None;
                    self.scroll_drag = false;
                    self.scroll.release();
                }
                None
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                // Over a slider: change it (2% / 1 dB-ish per notch), else scroll.
                if let Hot::Slider(sl) = self.hit(p.x, p.y) {
                    let (v, _) = self.slider_value(sl);
                    self.set_slider(sl, v + 0.02 * (d as f32 / 120.0));
                } else {
                    self.scroll.by(-d * self.s(60) / 120);
                    let h = self.hit(p.x, p.y);
                    self.hot = h;
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
                self.start_close(hwnd);
                Some(0)
            }
            crate::slide::WM_PICTURE => {
                let r = client_rect(hwnd);
                self.draw(wp as HDC, r.right, r.bottom);
                Some(0)
            }
            crate::slide::WM_ARRIVED => {
                crate::slide::arrived(hwnd);
                Some(0)
            }
            WM_TEST_SCROLL if std::env::var_os("BS_TEST_HOOKS").is_some() => {
                self.scroll.pos = wp as i32;
                self.scroll.clamp();
                invalidate(hwnd);
                Some(0)
            }
            WM_TEST_TAB if std::env::var_os("BS_TEST_HOOKS").is_some() => {
                self.set_tab(if wp == 0 { Tab::Apps } else { Tab::Vm });
                invalidate(hwnd);
                Some(0)
            }
            WM_TEST_EXPAND if std::env::var_os("BS_TEST_HOOKS").is_some() => {
                self.click(hwnd, Hot::Expand(wp));
                Some(0)
            }
            WM_CLOSE => {
                if self.alone {
                    crate::slide::close(hwnd);
                }
                if self.alone && self.owner != 0 {
                    unsafe { PostMessageW(self.owner, WM_CLOSE, 0, 0) };
                }
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            m if m == crate::app::WM_APP_THEME || m == crate::app::WM_APP_CONFIG => {
                invalidate(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                let _ = MIXER.compare_exchange(hwnd, 0, Ordering::SeqCst, Ordering::SeqCst);
                if TEST.load(Ordering::SeqCst) && self.owner == 0 {
                    unsafe { PostQuitMessage(0) };
                }
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meter_scale() {
        assert_eq!(level_bar(0.0), 0.0);
        assert_eq!(level_bar(1.0), 1.0);
        assert!((level_bar(0.001) - 0.0).abs() < 1e-4); // -60 dB
        assert!((level_bar(0.1) - 2.0 / 3.0).abs() < 1e-3); // -20 dB
        assert_eq!(level_bar(4.0), 1.0);
    }

    #[test]
    fn tabs() {
        // First open in the session: Voicemeeter when it is enabled and running.
        assert_eq!(initial_tab(0, true), Tab::Vm);
        assert_eq!(initial_tab(0, false), Tab::Apps);
        // Then the tab chosen last, whatever Voicemeeter does.
        assert_eq!(initial_tab(Tab::Apps.code(), true), Tab::Apps);
        assert_eq!(initial_tab(Tab::Vm.code(), false), Tab::Vm);
        assert_eq!(Tab::Apps.sections(), &[0, 1, 2]);
        assert_eq!(Tab::Vm.sections(), &[3, 4]);
    }

    #[test]
    fn apps_in_virtual_inputs() {
        let dev = |id: &str, name: &str, default: bool| Device { id: id.into(), name: name.into(), default };
        let outs = vec![
            dev("{0.0.0.1}.{spk}", "Speakers (Focusrite USB Audio)", false),
            dev("{0.0.0.1}.{VAIO}", "Voicemeeter Input (VB-Audio Voicemeeter VAIO)", true),
            dev("{0.0.0.1}.{aux}", "Voicemeeter AUX Input (VB-Audio Voicemeeter VAIO)", false),
            dev("{0.0.0.1}.{v3}", "Voicemeeter VAIO3 Input (VB-Audio Voicemeeter VAIO)", false),
            dev("{0.0.0.1}.{b1}", "Voicemeeter Out B1 (VB-Audio Voicemeeter VAIO)", false),
        ];
        // Potato: 5 hardware strips, then VAIO (5), AUX (6), VAIO3 (7).
        let (hw, n) = (5, 8);
        // A per-app device wins over where the stream is (ids compare without case).
        assert_eq!(vm_strip_of_app(Some("{0.0.0.1}.{AUX}"), Some("{0.0.0.1}.{spk}"), &outs, hw, n), Some(6));
        assert_eq!(vm_strip_of_app(Some("{0.0.0.1}.{v3}"), None, &outs, hw, n), Some(7));
        // Following the default: the device the stream plays on.
        assert_eq!(vm_strip_of_app(None, Some("{0.0.0.1}.{vaio}"), &outs, hw, n), Some(5));
        assert_eq!(vm_strip_of_app(None, Some("{0.0.0.1}.{aux}"), &outs, hw, n), Some(6));
        // No session device known: the default output.
        assert_eq!(vm_strip_of_app(None, None, &outs, hw, n), Some(5));
        // Not a Voicemeeter virtual input.
        assert_eq!(vm_strip_of_app(Some("{0.0.0.1}.{spk}"), None, &outs, hw, n), None);
        assert_eq!(vm_strip_of_app(None, Some("{0.0.0.1}.{b1}"), &outs, hw, n), None);
        // A device that is gone.
        assert_eq!(vm_strip_of_app(Some("{gone}"), Some("{0.0.0.1}.{vaio}"), &outs, hw, n), None);
        // The standard edition has no AUX / VAIO3 strip (2 hardware + 1 virtual).
        assert_eq!(vm_strip_of_app(Some("{0.0.0.1}.{vaio}"), None, &outs, 2, 3), Some(2));
        assert_eq!(vm_strip_of_app(Some("{0.0.0.1}.{aux}"), None, &outs, 2, 3), None);
        // Banana: 3 hardware strips, VAIO (3), AUX (4); no VAIO3.
        assert_eq!(vm_strip_of_app(Some("{0.0.0.1}.{aux}"), None, &outs, 3, 5), Some(4));
        assert_eq!(vm_strip_of_app(Some("{0.0.0.1}.{v3}"), None, &outs, 3, 5), None);
        // No devices at all.
        assert_eq!(vm_strip_of_app(None, None, &[], hw, n), None);
    }

    #[test]
    fn device_names() {
        assert_eq!(split_name("Speakers (Focusrite USB Audio)"), ("Speakers", "Focusrite USB Audio"));
        assert_eq!(split_name("Analogue 1 + 2 (Focusrite USB Audio)"), ("Analogue 1 + 2", "Focusrite USB Audio"));
        assert_eq!(split_name("Speakers"), ("Speakers", ""));
        assert_eq!(split_name("Odd (name"), ("Odd (name", ""));
    }

    #[test]
    fn glyphs() {
        assert_eq!(device_glyph("Headphones (Arctis Nova Pro Wireless)", false), '\u{E7F6}');
        assert_eq!(device_glyph("Speakers (Focusrite USB Audio)", false), '\u{E7F5}');
        assert_eq!(device_glyph("Microphone (Arctis)", true), '\u{E720}');
        assert_eq!(volume_glyph(0.5, true), g::MUTE);
        assert_eq!(volume_glyph(0.9, false), g::VOLUME3);
        assert_eq!(volume_glyph(0.0, false), g::VOLUME0);
    }
}
