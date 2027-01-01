//! The sound mixer: the volume icon's panel, also a popup that slides in over the Quick Settings
//! card.
//!
//! * Apps: output and input devices (click to make default), the master and
//!   microphone levels and the Windows Settings style volume mixer: one row
//!   per app (icon, name, mute, volume, slider, live meter) that expands to
//!   the app's output / input device, and "Reset" for every app.
//! * One tab for each panel a plugin puts here (panelview.rs). Plugins may also give a text to show
//!   beside a device and the apps that play on it.
//!
//! The popup never takes activation (the Quick Settings window keeps the
//! focus), so it closes with its owner; it also closes when another window
//! becomes the foreground window, or with the back button.
use super::apps::{decay, is_device, split_name, App, AppList};
use super::core::{self, Device, Endpoint, CAPTURE, RENDER};
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::panelview::{self, bg_color, card_color, volume_glyph, Act, View};
use crate::plugins::panels::{self, Place};
use crate::popmenu::{self, Icon, PItem};
use crate::sys::*;
use crate::util::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::Instant;

static MIXER: AtomicIsize = AtomicIsize::new(0);
/// Standalone test (`--mixer-test`): quit the message loop when closed.
static TEST: AtomicBool = AtomicBool::new(false);
const T_ANIM: usize = 1;
const T_POLL: usize = 2;
const T_METER: usize = 3;
const T_WATCH: usize = 4;
/// Test hook (BS_TEST_HOOKS): wp = scroll position in pixels.
const WM_TEST_SCROLL: u32 = WM_APP + 42;
/// Test hook (BS_TEST_HOOKS): wp = 0 Apps tab, n the one of the nth panel of a plugin.
const WM_TEST_TAB: u32 = WM_APP + 43;
/// Test hook (BS_TEST_HOOKS): expand / collapse the app row wp.
const WM_TEST_EXPAND: u32 = WM_APP + 44;
/// Read the levels of the devices again.
pub const WM_LEVELS: u32 = WM_APP + 45;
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
const EMPTY_ROW_H: i32 = 34;
/// One device line of an expanded app row.
const EXPAND_LINE_H: i32 = 38;
const RESET_H: i32 = 84;
const SECTION_GAP: i32 = 8;
/// The window's height while a plugin's tab was never shown, so not known.
const PLUGIN_TAB_H: i32 = 640;

const SECTIONS: [&str; 3] = ["Output", "Input", "Apps"];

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
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hot {
    None,
    Back,
    More,
    /// The settings of the plugin whose tab is shown.
    Settings,
    Section(usize),
    OutDev(usize),
    InDev(usize),
    Tab(usize),
    Mute(Sl),
    Slider(Sl),
    Expand(usize),
    AppOut(usize),
    AppIn(usize),
    Reset,
}

struct Mixer {
    owner: HWND,
    alone: bool,
    hwnd: HWND,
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
    /// The mouse was pressed in the plugin's tab.
    view_down: bool,
    collapsed: [bool; 3],
    ticks: u32,
    /// 0: the apps, else the nth of `tabs`.
    tab: usize,
    tabs: Vec<View>,
    /// Apps (pid, 0 = system sounds) whose row shows its devices.
    expanded: HashSet<u32>,
    // ---- data
    /// The apps and the output devices.
    l: AppList,
    ins: Vec<Device>,
    out_ep: Option<Endpoint>,
    in_ep: Option<Endpoint>,
    out_val: (f32, bool),
    in_val: (f32, bool),
    out_peak: f32,
    in_peak: f32,
    /// For pictures: the panels behind the tabs, without a plugin that runs.
    named: Option<Vec<panels::Def>>,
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
    let mut m = Mixer::new(owner, alone, dpi, gfx::width(&area));
    m.refresh_devices();
    m.refresh();
    m.find_tabs();
    let last = crate::config::get().mixer_tab.clone();
    m.tab = m.tabs.iter().position(|v| v.key.plugin == last).map_or(0, |i| i + 1);
    let s = |v| sc(v, dpi);
    let w = gfx::width(&area).max(s(300));
    // Tall enough for every tab, so switching tabs keeps the size.
    let tabs_h = m.tabs.iter().map(|v| if v.content().is_some() { v.height(w, &m.l) } else { s(PLUGIN_TAB_H) }).max().unwrap_or(0);
    let want = m.top_h() + s(FOOTER_H) + m.content_height().max(tabs_h);
    // Taller than the card when needed, but not a full-height column.
    let max_h = (gfx::height(&work) - s(24)).min(s(720).max(gfx::height(&area))).max(s(200));
    let h = want.max(gfx::height(&area)).min(max_h);
    // Grow upward when the card sits in the lower half (taskbar at the bottom).
    let grow_up = area.top - work.top > work.bottom - area.bottom;
    let mut y = if grow_up { area.bottom - h } else { area.top };
    y = y.clamp(work.top + s(12).min(gfx::height(&work) - h).max(0), (work.bottom - h).max(work.top));
    let x = area.left.min(work.right - w);
    m.offset = if alone { 0 } else { w };
    let hwnd = create_window(m, "BS_Mixer", tr!("Sound mixer"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, x, y, w, h, owner);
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
            if animations() { SetTimer(hwnd, T_ANIM, 10, std::ptr::null()); }
        }
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetTimer(hwnd, T_POLL, 500, std::ptr::null());
        SetTimer(hwnd, T_METER, 50, std::ptr::null());
        SetTimer(hwnd, T_WATCH, 100, std::ptr::null());
        if !alone && !animations() { SendMessageW(hwnd, WM_TIMER, T_ANIM, 0); }
    }
}

/// For the pictures of the guides: the panel as the volume icon opens it, on the tab of a plugin, at 0, 0 of the DC and at
/// most `most` high. Its height, and where the tab is.
pub fn guide_draw(dc: HDC, w: i32, most: i32, def: panels::Def, content: panels::Content, apps: AppList) -> (i32, RECT) {
    let mut m = Mixer::new(0, true, 96, 0);
    let mut v = View::new(def.key.clone(), 96, false);
    v.set_content(content);
    m.l = apps;
    let h = (m.s(HEADER_H + TABS_H + FOOTER_H) + v.height(w, &m.l)).min(most);
    m.tabs = vec![v];
    m.named = Some(vec![def]);
    m.tab = 1;
    m.draw(dc, w, h);
    let tab = m.rects.iter().find(|r| r.1 == Hot::Tab(1)).map(|r| r.0).unwrap_or_default();
    (h, tab)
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
        let h = create_window(TestOwner, "BS_MixerTestOwner", tr!("Quick settings (test)"), WS_POPUP | WS_VISIBLE, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, area.left, area.top, w, h, 0);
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
/// per-app devices) to a text file. Read-only.
pub fn probe(out: &str) {
    let mut s = String::new();
    for (flow, name) in [(RENDER, tr!("Render")), (CAPTURE, tr!("Capture"))] {
        s.push_str(&format!("== {name} devices (default {:?})\n", core::default_id(flow)));
        for d in core::devices(flow) {
            s.push_str(&format!("  {}{} [{}]\n", if d.default { "* " } else { "  " }, d.name, d.id));
        }
    }
    if let Some(ep) = Endpoint::default(RENDER) {
        s.push_str(&format!("== Default output volume {:?} peak {:.3} ({})\n", ep.get(), ep.peak(), ep.name));
    }
    if let Some(ep) = Endpoint::default(CAPTURE) {
        s.push_str(&format!("== Default input volume {:?} ({})\n", ep.get(), ep.name));
    }
    s.push_str(&format!("== Per-app device interface available: {}\n", core::per_app_supported()));
    let outs = core::devices(RENDER);
    let mut src = core::SessionSource::new();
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
    let _ = std::fs::write(out, s);
}

impl Mixer {
    fn new(owner: HWND, alone: bool, dpi: u32, offset: i32) -> Mixer {
        Mixer {
            owner,
            alone,
            hwnd: 0,
            dpi,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            anim: Instant::now(),
            closing: false,
            offset,
            seen_fg: false,
            in_menu: false,
            hot: Hot::None,
            rects: vec![],
            tracks: vec![],
            drag: None,
            scroll: Default::default(),
            scroll_drag: false,
            view_down: false,
            collapsed: [false; 3],
            ticks: 0,
            tab: 0,
            tabs: vec![],
            expanded: HashSet::new(),
            l: AppList::new(),
            ins: vec![],
            out_ep: None,
            in_ep: None,
            out_val: (0.0, false),
            in_val: (0.0, false),
            out_peak: 0.0,
            in_peak: 0.0,
            named: None,
        }
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    // ------------------------------------------------------------ data

    fn refresh_devices(&mut self) {
        self.l.refresh_devices();
        self.ins = core::devices(CAPTURE);
        let out_id = self.l.outs.iter().find(|d| d.default).map(|d| d.id.clone());
        if self.out_ep.as_ref().map(|e| e.id.clone()) != out_id {
            self.out_ep = Endpoint::default(RENDER);
        }
        let in_id = self.ins.iter().find(|d| d.default).map(|d| d.id.clone());
        if self.in_ep.as_ref().map(|e| e.id.clone()) != in_id {
            self.in_ep = Endpoint::default(CAPTURE);
        }
    }

    /// Volumes and sessions.
    fn refresh(&mut self) {
        self.read_levels();
        self.l.rebuild();
    }
    /// The volumes of the two devices, which anything may change: a key, a wheel on the headset, another program. True:
    /// one is another now.
    fn read_levels(&mut self) -> bool {
        let old = (self.out_val, self.in_val);
        self.out_val = self.out_ep.as_ref().and_then(|e| e.get()).unwrap_or((0.0, false));
        self.in_val = self.in_ep.as_ref().and_then(|e| e.get()).unwrap_or((0.0, false));
        old != (self.out_val, self.in_val)
    }

    /// The plugins' tabs. Those that are already there stay as they are.
    fn find_tabs(&mut self) {
        let shown = self.tab.checked_sub(1).and_then(|i| self.tabs.get(i)).map(|v| v.key.clone());
        let mut old = std::mem::take(&mut self.tabs);
        for d in panels::at(Place::Volume) {
            match old.iter().position(|v| v.key == d.key) {
                Some(i) => self.tabs.push(old.remove(i)),
                None => {
                    let v = View::new(d.key, self.dpi, false);
                    if self.hwnd != 0 {
                        v.open(Place::Volume, self.hwnd);
                    }
                    self.tabs.push(v);
                }
            }
        }
        for v in old {
            panels::close(&v.key, self.hwnd);
        }
        self.tab = shown.and_then(|k| self.tabs.iter().position(|v| v.key == k)).map_or(0, |i| i + 1);
    }
    /// What a plugin says about a device: "\u{2192} text".
    fn note_of(&self, device: &str) -> Option<String> {
        self.tabs.iter().filter_map(|v| v.content()).flat_map(|c| &c.notes).find(|n| is_device(device, &n.0)).map(|n| format!("\u{2192} {}", n.1))
    }

    fn update_meters(&mut self) -> bool {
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
        changed | self.l.update_meters()
    }

    fn slider_value(&self, sl: Sl) -> (f32, bool) {
        match sl {
            Sl::Out => self.out_val,
            Sl::In => self.in_val,
            Sl::App(i) => self.l.apps.get(i).map(|a| (a.volume, a.muted)).unwrap_or((0.0, false)),
        }
    }

    fn set_slider(&mut self, sl: Sl, v: f32) {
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
            Sl::App(i) => self.l.set_volume(i, v),
        }
    }

    fn toggle_mute(&mut self, sl: Sl) {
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
            Sl::App(i) => self.l.set_mute(i, !m),
        }
    }

    // ------------------------------------------------------------ layout

    fn expandable(&self, a: &App) -> bool {
        !a.system && core::per_app_supported()
    }

    /// Height of the app row `i` (taller when expanded).
    fn app_row_h(&self, i: usize) -> i32 {
        let open = self.l.apps.get(i).is_some_and(|a| self.expandable(a) && self.expanded.contains(&a.pid));
        self.s(APP_ROW_H) + if open { self.s(EXPAND_LINE_H) * 2 + self.s(6) } else { 0 }
    }

    /// Height of the Apps tab.
    fn content_height(&self) -> i32 {
        let s = |v| self.s(v);
        let mut y = s(4);
        for k in 0..SECTIONS.len() {
            y += s(SECTION_H);
            if !self.collapsed[k] {
                y += match k {
                    0 => s(DEV_ROW_H) * (self.l.outs.len().max(1) as i32) + s(SLIDER_ROW_H),
                    1 => s(DEV_ROW_H) * (self.ins.len().max(1) as i32) + s(SLIDER_ROW_H),
                    _ if self.l.apps.is_empty() => s(EMPTY_ROW_H),
                    _ => (0..self.l.apps.len()).map(|i| self.app_row_h(i)).sum(),
                };
            }
            y += s(SECTION_GAP);
        }
        if core::per_app_supported() {
            y += s(RESET_H);
        }
        y
    }

    fn view_rect(&self, w: i32, h: i32) -> RECT {
        gfx::rc(0, self.top_h(), w, h - self.s(FOOTER_H))
    }

    /// Without a plugin that has something here there are no tabs.
    fn has_tabs(&self) -> bool {
        !self.tabs.is_empty()
    }
    /// The title, and the tabs when there are any.
    fn top_h(&self) -> i32 {
        self.s(if self.has_tabs() { HEADER_H + TABS_H } else { HEADER_H })
    }

    fn set_tab(&mut self, tab: usize) {
        if self.tab == tab || tab > self.tabs.len() {
            return;
        }
        self.tab = tab;
        self.drag = None;
        // the next time it opens on this one
        let id = if tab == 0 { String::new() } else { self.tabs[tab - 1].key.plugin.clone() };
        crate::config::update(|c| c.mixer_tab = id);
    }
    /// The plugin's panel that is shown, and the apps it may change.
    fn plugin_tab(&mut self) -> Option<(&mut View, &mut AppList)> {
        self.tabs.get_mut(self.tab.wrapping_sub(1)).map(|v| (v, &mut self.l))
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
        gfx::label(dc, if self.alone { tr!("Volume") } else { tr!("Sound mixer") }, &gfx::rc(s(if self.alone { 16 } else { 48 }), s(8), w - s(12), s(40)), t.text, self.fonts.title);
        if let Some(tag) = self.tabs.iter().filter_map(|v| v.content()).map(|c| c.badge.as_str()).find(|b| !b.is_empty()) {
            let tw = gfx::measure(dc, self.fonts.small, tag) + s(16);
            let tr = gfx::rc(w - s(12) - tw, s(14), w - s(12), s(34));
            gfx::round_fill(dc, &tr, s(10), gfx::blend(t.accent, bg_color(&t), 0.18));
            gfx::text(dc, tag, &tr, t.text, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        }
        // ---- tabs
        if self.has_tabs() {
            self.draw_tabs(dc, w, &t);
        }
        // ---- content
        let view = self.view_rect(w, h);
        gfx::hline(dc, 0, w, view.top - 1, t.border);
        if self.tab > 0 {
            self.tabs[self.tab - 1].draw(dc, &view, &self.fonts, &t, &self.l);
        } else {
            self.scroll.set(self.content_height(), gfx::height(&view));
            unsafe {
                let sv = SaveDC(dc);
                IntersectClipRect(dc, view.left, view.top, view.right, view.bottom);
                self.draw_content(dc, w, view.top - self.scroll.pos, &view, &t);
                let track = gfx::rc(w - s(10), view.top, w, view.bottom);
                self.scroll.draw(dc, &track, &t, self.dpi);
                RestoreDC(dc, sv);
            }
        }
        // ---- footer
        gfx::hline(dc, 0, w, view.bottom, t.border);
        let label = tr!("More volume settings");
        let lw = gfx::measure(dc, self.fonts.ui, label) + s(20);
        let more = gfx::rc(s(8), view.bottom + s(6), s(8) + lw, h - s(6));
        if self.hot == Hot::More {
            gfx::round_fill(dc, &more, s(4), t.hover);
        }
        gfx::text(dc, label, &more, t.accent, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        self.rects.push((more, Hot::More));
        if let Some(key) = self.tab.checked_sub(1).and_then(|i| self.tabs.get(i)).map(|v| v.key.clone()) {
            if self.named.is_some() || crate::plugins::has_settings(&key.plugin) {
                let name = self.named.clone().unwrap_or_else(|| panels::at(Place::Volume)).into_iter().find(|d| d.key == key).map_or(key.plugin, |d| d.title);
                let label = tf!("{0} settings", name);
                let lw = gfx::measure(dc, self.fonts.ui, &label) + s(20);
                // only the symbol where the text has no room
                let fits = more.right + s(8) + lw <= w - s(8);
                let r = gfx::rc(w - s(8) - if fits { lw } else { s(32) }, more.top, w - s(8), more.bottom);
                if self.hot == Hot::Settings {
                    gfx::round_fill(dc, &r, s(4), t.hover);
                }
                if fits {
                    gfx::text(dc, &label, &r, t.accent, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                } else {
                    gfx::glyph(dc, self.fonts.icon_sm, g::SETTINGS, &r, t.accent);
                }
                self.rects.push((r, Hot::Settings));
            }
        }
        gfx::round_frame(dc, &gfx::rc(0, 0, w, h), s(8), t.border);
    }

    /// The tabs under the title: a segmented control, the selected part
    /// raised with an accent underline.
    fn draw_tabs(&mut self, dc: HDC, w: i32, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let bar = gfx::rc(s(PAD), s(HEADER_H) + s(2), w - s(PAD), s(HEADER_H + TABS_H) - s(6));
        gfx::round_fill(dc, &bar, s(6), gfx::blend(card_color(t), bg_color(t), 0.5));
        gfx::round_frame(dc, &bar, s(6), t.border);
        let mut all = vec![(tr!("Apps").to_string(), None)];
        let named = self.named.clone().unwrap_or_else(|| panels::at(Place::Volume));
        all.extend(self.tabs.iter().map(|v| named.iter().find(|d| d.key == v.key).map_or((v.key.plugin.clone(), None), |d| (d.title.clone(), Some(d.clone())))));
        let n = all.len() as i32;
        for (tab, (label, def)) in all.into_iter().enumerate() {
            let label = label.as_str();
            let l = bar.left + gfx::width(&bar) * tab as i32 / n;
            let r = bar.left + gfx::width(&bar) * (tab as i32 + 1) / n;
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
            let tw = gfx::measure(dc, font, label);
            let gw = s(22);
            let x0 = ((cell.left + cell.right - tw - gw) / 2).max(cell.left + s(4));
            let tr = gfx::rc(cell.left, cell.top, cell.right, cell.bottom - s(2));
            let (at, color) = (gfx::rc(x0, tr.top, x0 + s(16), tr.bottom), if sel { t.accent } else { t.dim });
            match &def {
                Some(d) => panelview::panel_icon(dc, d, self.fonts.icon_sm, &at, s(16), color),
                None => gfx::glyph(dc, self.fonts.icon_sm, g::APPS, &at, color),
            }
            gfx::text(dc, label, &gfx::rc(x0 + gw, tr.top, cell.right, tr.bottom), if sel { t.text } else { t.dim }, font, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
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
        for k in 0..SECTIONS.len() {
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
                    _ => self.draw_apps(dc, w, y, view, t),
                };
            }
            y += s(SECTION_GAP);
        }
        if core::per_app_supported() {
            self.draw_reset(dc, w, y, view, t);
        }
    }

    /// Word-wrapped text, vertically centred in `r`.
    fn wrapped(&self, dc: HDC, text: &str, r: &RECT, c: COLORREF, font: HFONT) {
        let ws: Vec<u16> = crate::i18n::drawn(text).encode_utf16().collect();
        let mut m = *r;
        unsafe {
            SelectObject(dc, font);
            DrawTextW(dc, ws.as_ptr(), ws.len() as i32, &mut m, DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX);
        }
        let th = gfx::height(&m).min(gfx::height(r));
        let top = r.top + (gfx::height(r) - th) / 2;
        gfx::text(dc, text, &gfx::rc(r.left, top, r.right, top + th), c, font, DT_WORDBREAK | DT_END_ELLIPSIS);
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
        let bw = gfx::measure(dc, self.fonts.ui, tr!("Reset")) + s(36);
        let br = gfx::rc(r.right - s(12) - bw, cy - s(16), r.right - s(12), cy + s(16));
        gfx::round_fill(dc, &br, s(4), if self.hot == Hot::Reset { t.hover } else { gfx::blend(t.text, card_color(t), 0.08) });
        gfx::round_frame(dc, &br, s(4), t.border);
        gfx::text(dc, tr!("Reset"), &br, t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        self.push(br, Hot::Reset, view);
        let tr = gfx::rc(r.left + s(14), r.top + s(6), br.left - s(12), r.bottom - s(6));
        self.wrapped(dc, tr!("Reset sound devices and volumes for all apps to the recommended defaults"), &tr, t.text, self.fonts.small);
    }

    fn draw_devices(&mut self, dc: HDC, w: i32, mut y: i32, view: &RECT, t: &Theme, capture: bool) -> i32 {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let devs = if capture { self.ins.clone() } else { self.l.outs.clone() };
        if devs.is_empty() {
            gfx::label(dc, if capture { tr!("No input devices") } else { tr!("No output devices") }, &gfx::rc(s(PAD + 8), y, w - s(PAD), y + s(DEV_ROW_H)), t.dim, self.fonts.ui);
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
            // "Speakers" then the adapter dimmed, or what a plugin says about it
            let (main, detail) = split_name(&d.name);
            let note = if capture { None } else { self.note_of(&d.name) };
            let detail = note.as_deref().unwrap_or(detail);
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
        self.draw_slider_row(dc, &row, sl, peak, false, view, t, capture);
        y + s(SLIDER_ROW_H)
    }

    /// Mute button, slider and value in `row`; `val_left` puts the value
    /// between the mute button and the slider (Windows volume mixer style).
    #[allow(clippy::too_many_arguments)]
    fn draw_slider_row(&mut self, dc: HDC, row: &RECT, sl: Sl, peak: f32, val_left: bool, view: &RECT, t: &Theme, mic: bool) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let (v, muted) = self.slider_value(sl);
        let cy = (row.top + row.bottom) / 2;
        let mb = gfx::rc(row.left + s(2), cy - s(16), row.left + s(34), cy + s(16));
        let gl = if mic {
            if muted {
                '\u{EC54}'
            } else {
                '\u{E720}'
            }
        } else {
            volume_glyph(v, muted)
        };
        panelview::mute_button(dc, dpi, t, &self.fonts, &mb, gl, muted, false, self.hot == Hot::Mute(sl));
        self.push(mb, Hot::Mute(sl), view);
        let val_w = s(36);
        let sr = if val_left { gfx::rc(mb.right + s(2) + val_w, row.top, row.right, row.bottom) } else { gfx::rc(mb.right + s(6), row.top, row.right - val_w - s(4), row.bottom) };
        let hot = self.hot == Hot::Slider(sl) || self.drag == Some(sl);
        let (l, r) = panelview::slider_h(dc, dpi, t, &sr, v, muted, Some(peak), hot);
        self.push(sr, Hot::Slider(sl), view);
        self.tracks.push((sl, l, r));
        let txt = format!("{}", (v * 100.0).round() as i32);
        let vr = if val_left { gfx::rc(mb.right + s(2), row.top, mb.right + s(2) + val_w, row.bottom) } else { gfx::rc(row.right - val_w, row.top, row.right, row.bottom) };
        gfx::text(dc, &txt, &vr, t.text, self.fonts.ui, DT_SINGLELINE | (if val_left { DT_CENTER } else { DT_RIGHT }) | DT_VCENTER);
    }

    /// A drop-down chip right aligned on a row line; returns its rect.
    fn draw_chip(&mut self, dc: HDC, right: i32, top: i32, max_w: i32, text: &str, hot: Hot, view: &RECT, t: &Theme) -> RECT {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let tw = gfx::measure(dc, self.fonts.small, text) + s(34);
        let cw = tw.min(max_w).max(s(60));
        let r = gfx::rc(right - cw, top, right, top + s(24));
        panelview::chip(dc, dpi, t, &self.fonts, &r, text, self.hot == hot);
        self.push(r, hot, view);
        r
    }

    /// What the Output / Input device choice of an app shows.
    fn app_device_label(&self, a: &App, capture: bool) -> String {
        if a.system {
            return tr!("Default").into();
        }
        let cur = self.l.own_dev.get(&a.pid).and_then(|x| if capture { x.1.clone() } else { x.0.clone() });
        let list = if capture { &self.ins } else { &self.l.outs };
        match cur {
            Some(id) => list.iter().find(|d| d.id.eq_ignore_ascii_case(&id)).map(|d| d.name.clone()).unwrap_or_else(|| tr!("Other device").into()),
            None => tr!("Default").into(),
        }
    }

    /// The Apps section: the Windows volume mixer rows. Icon and name on the
    /// first line, then mute, value and slider; the chevron on the right opens
    /// the app's output and input device choices.
    fn draw_apps(&mut self, dc: HDC, w: i32, mut y: i32, view: &RECT, t: &Theme) -> i32 {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        if self.l.apps.is_empty() {
            gfx::label(dc, tr!("No apps are using audio"), &gfx::rc(s(PAD + 8), y, w - s(PAD), y + s(EMPTY_ROW_H)), t.dim, self.fonts.ui);
            return y + s(EMPTY_ROW_H);
        }
        for i in 0..self.l.apps.len() {
            let rh = self.app_row_h(i);
            let row = gfx::rc(s(PAD), y, w - s(PAD), y + rh - s(4));
            if row.bottom >= view.top && row.top <= view.bottom {
                gfx::round_fill(dc, &row, s(6), card_color(t));
                let a = &self.l.apps[i];
                let (name, peak, pid) = (a.name.clone(), a.peak, a.pid);
                let note = self.l.device_of(a).and_then(|d| self.note_of(&d.name));
                let can_expand = self.expandable(a);
                let open = can_expand && self.expanded.contains(&pid);
                let (out_label, in_label) = (self.app_device_label(a, false), self.app_device_label(a, true));
                let ir = gfx::rcw(row.left + s(10), row.top + s(7), s(20), s(20));
                self.l.draw_icon(dc, a, &ir, &self.fonts, t);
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
                // name + what a plugin says about the device it plays on
                let nr = gfx::rc(ir.right + s(10), row.top + s(4), cr.left - s(4), row.top + s(30));
                let nw = gfx::measure(dc, self.fonts.ui, &name);
                gfx::label(dc, &name, &nr, t.text, self.fonts.ui);
                if let Some(tag) = note {
                    if nr.left + nw + s(8) + gfx::measure(dc, self.fonts.small, &tag) <= nr.right {
                        gfx::label(dc, &tag, &gfx::rc(nr.left + nw + s(8), nr.top, nr.right, nr.bottom), t.dim, self.fonts.small);
                    }
                }
                let sr = gfx::rc(row.left + s(4), row.top + s(28), cr.left - s(2), row.top + top_h - s(2));
                self.draw_slider_row(dc, &sr, Sl::App(i), peak, true, view, t, false);
                if open {
                    let y0 = row.top + top_h;
                    gfx::hline(dc, row.left + s(12), row.right - s(12), y0, t.border);
                    for (k, (label, cur, hot)) in [(tr!("Output device"), out_label, Hot::AppOut(i)), (tr!("Input device"), in_label, Hot::AppIn(i))].into_iter().enumerate() {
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
        self.menu_at(hwnd, &r, items)
    }
    fn menu_at(&mut self, hwnd: HWND, r: &RECT, items: Vec<PItem>) -> Option<u32> {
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
        let Some(a) = self.l.apps.get(i) else { return };
        let pid = a.pid;
        let (cur_out, cur_in) = self.l.own_dev.get(&pid).cloned().unwrap_or((None, None));
        let cur = if capture { cur_in } else { cur_out };
        let list = if capture { self.ins.clone() } else { self.l.outs.clone() };
        let same = |a: &Option<String>, b: &str| a.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(b));
        let def_glyph = if capture { '\u{E720}' } else { '\u{E7F5}' };
        let mut items = vec![PItem::new(1, tr!("Default"), Icon::Glyph(def_glyph)).checked(cur.is_none()), PItem::sep()];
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
        let flow = if capture { CAPTURE } else { RENDER };
        core::set_app_device(pid, flow, dev.as_deref());
        self.l.own_dev.insert(pid, (core::app_device(pid, RENDER), core::app_device(pid, CAPTURE)));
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
            Hot::Settings => {
                if let Some(v) = self.tab.checked_sub(1).and_then(|i| self.tabs.get(i)) {
                    crate::cpanel::open_plugin_settings(&v.key.plugin);
                }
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
                if let Some(pid) = self.l.apps.get(i).map(|a| a.pid) {
                    if !self.expanded.remove(&pid) {
                        self.expanded.insert(pid);
                    }
                }
            }
            Hot::AppOut(i) => self.app_device_menu(hwnd, i, false),
            Hot::AppIn(i) => self.app_device_menu(hwnd, i, true),
            Hot::Reset => self.l.reset(),
            Hot::OutDev(i) | Hot::InDev(i) => {
                let list = if matches!(h, Hot::OutDev(_)) { &self.l.outs } else { &self.ins };
                if let Some(d) = list.get(i).filter(|d| !d.default) {
                    core::set_default_device(&d.id.clone());
                    self.refresh_devices();
                    self.refresh();
                }
            }
            Hot::Mute(sl) => self.toggle_mute(sl),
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
        unsafe { ReleaseCapture(); }
        if !animations() {
            self.step(hwnd);
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        } else { unsafe { SetTimer(hwnd, T_ANIM, 10, std::ptr::null()) }; }
    }

    /// Advance the slide; true when it finished.
    fn step(&mut self, hwnd: HWND) -> bool {
        let w = client_rect(hwnd).right;
        let h = client_rect(hwnd).bottom;
        let t = if animations() { (self.anim.elapsed().as_secs_f32() * 1000.0 / anim_ms()).clamp(0.0, 1.0) } else { 1.0 };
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
            } else if self.seen_fg && !self.in_menu && !popmenu::active() && self.drag.is_none() && !self.tabs.iter().any(|v| v.busy()) {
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
                self.hwnd = hwnd;
                self.tabs.iter().for_each(|v| v.open(Place::Volume, hwnd));
                Some(0)
            }
            panels::WM_APP_PANEL => {
                // (one message for both tabs: each looks whether it is for it)
                if self.tabs.iter_mut().fold(false, |a, v| v.news(wp) | a) {
                    invalidate(hwnd);
                }
                Some(0)
            }
            m if m == crate::plugins::WM_APP_PLUGINS => {
                if wp & crate::plugins::what::PANELS != 0 {
                    self.find_tabs();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    // Slide: the content enters from the right edge.
                    let off = self.offset.clamp(0, r.right);
                    let gpu = crate::gpu::on(dc);
                    #[link(name = "gdi32")]
                    extern "system" {
                        fn SetViewportOrgEx(dc: HDC, x: i32, y: i32, old: *mut POINT) -> BOOL;
                    }
                    if gpu {
                        SetViewportOrgEx(dc, off, 0, std::ptr::null_mut());
                    }
                    self.draw(dc, r.right, r.bottom);
                    if gpu {
                        SetViewportOrgEx(dc, 0, 0, std::ptr::null_mut());
                        self.bb.present(wdc, &r);
                    } else if off < r.right {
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
            // (not while a slider is dragged, as below)
            WM_LEVELS => {
                if self.drag.is_none() && self.read_levels() {
                    invalidate(hwnd);
                }
                Some(0)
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
                    T_POLL | T_METER if self.drag.is_some() || self.tabs.iter().any(|v| v.busy()) => {}
                    T_POLL if !self.in_menu => {
                        self.ticks += 1;
                        let def_changed = self.ticks % 4 == 0 && {
                            let o = core::default_id(RENDER);
                            let i = core::default_id(CAPTURE);
                            o != self.l.outs.iter().find(|d| d.default).map(|d| d.id.clone()) || i != self.ins.iter().find(|d| d.default).map(|d| d.id.clone())
                        };
                        if self.ticks % 8 == 0 || def_changed {
                            self.refresh_devices();
                        }
                        self.refresh();
                        invalidate(hwnd);
                    }
                    T_METER if !self.in_menu => {
                        if self.read_levels() | self.update_meters() {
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
                if let Some((v, l)) = self.plugin_tab() {
                    let has_it = v.busy();
                    if v.mouse(x, y, l) {
                        invalidate(hwnd);
                    }
                    if has_it {
                        return Some(0);
                    }
                }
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
                let hot_scroll = self.tab == 0 && x >= r.right - self.s(12);
                if h != self.hot || hot_scroll != self.scroll.hot {
                    self.hot = h;
                    self.scroll.hot = hot_scroll;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if let Some((v, _)) = self.plugin_tab().filter(|(v, _)| !v.busy()) {
                    v.leave();
                }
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
                if let Some((v, l)) = self.plugin_tab().filter(|_| gfx::hit(&view, x, y)) {
                    if v.down(x, y, msg == WM_LBUTTONDBLCLK, l) {
                        self.view_down = true;
                        unsafe { SetCapture(hwnd) };
                    }
                    invalidate(hwnd);
                    return Some(0);
                }
                let track = gfx::rc(r.right - self.s(10), view.top, r.right, view.bottom);
                if self.tab == 0 && self.scroll.press(x, y, &track) {
                    self.scroll_drag = true;
                    unsafe { SetCapture(hwnd) };
                    invalidate(hwnd);
                    return Some(0);
                }
                if let Hot::Slider(sl) = self.hit(x, y) {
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
                if std::mem::take(&mut self.view_down) {
                    let act = self.plugin_tab().map_or(Act::None, |(v, l)| v.up(x_of(lp), y_of(lp), l));
                    unsafe { ReleaseCapture() };
                    if let Act::Menu(mut ask) = act {
                        let items = std::mem::take(&mut ask.menu);
                        let id = self.menu_at(hwnd, &ask.at, items);
                        if let Some((v, _)) = self.plugin_tab() {
                            v.chosen(&ask, id);
                        }
                    }
                    invalidate(hwnd);
                    return Some(0);
                }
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
                    self.view_down = false;
                    self.tabs.iter_mut().for_each(|v| v.leave());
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
                let (w, h) = (client_rect(hwnd).right, client_rect(hwnd).bottom);
                let view = self.view_rect(w, h);
                if let Some((v, l)) = self.plugin_tab() {
                    if gfx::hit(&view, p.x, p.y) {
                        v.wheel(p.x, p.y, d, l);
                    }
                    invalidate(hwnd);
                    return Some(0);
                }
                // Over a slider: change it (2% per notch), else scroll.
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
                self.set_tab(wp);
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
                self.tabs.iter().for_each(|v| panels::close(&v.key, hwnd));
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
    fn glyphs() {
        assert_eq!(device_glyph("Headphones (Arctis Nova Pro Wireless)", false), '\u{E7F6}');
        assert_eq!(device_glyph("Speakers (Focusrite USB Audio)", false), '\u{E7F5}');
        assert_eq!(device_glyph("Microphone (Arctis)", true), '\u{E720}');
        assert_eq!(volume_glyph(0.5, true), g::MUTE);
        assert_eq!(volume_glyph(0.9, false), g::VOLUME3);
        assert_eq!(volume_glyph(0.0, false), g::VOLUME0);
    }
}
