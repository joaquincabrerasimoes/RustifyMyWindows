//! Quick Settings: the panels opened from the icons at the end of the taskbar,
//! one per icon. Network: wired connections, Wi-Fi, Bluetooth, airplane mode
//! and hotspot. Volume: the sound mixer (src/audio/). Battery, on devices that
//! have one: charge, energy saver, night light, brightness and the power plan.
//! Quick Settings (also Win+A): everything else, with the media controls above.
//! Wi-Fi, Bluetooth and Project open sub-pages that slide in over the card.
//!
//! The window lives on the shell thread; everything slow or WinRT runs on the
//! worker thread (worker.rs) and the panel repaints from its shared state.

/// Functions of DLLs the shell should not load at startup (wlanapi,
/// BluetoothApis, dxva2), resolved on first use. A missing export returns `fail`.
macro_rules! lazy_dll {
    ($dll:literal; $( fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty = $fail:expr; )*) => {
        $(
            #[allow(non_snake_case)]
            unsafe fn $name($($arg: $ty),*) -> $ret {
                static P: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
                let p = *P.get_or_init(|| crate::sys::dynproc($dll, concat!(stringify!($name), "\0").as_bytes()).map(|p| p as usize).unwrap_or(0));
                if p == 0 {
                    return $fail;
                }
                let f: unsafe extern "system" fn($($ty),*) -> $ret = std::mem::transmute(p);
                f($($arg),*)
            }
        )*
    };
}

mod bluetooth;
mod media;
mod radios;
mod system;
mod wifi;
pub(crate) mod winrt;
mod worker;

pub(crate) use media::MediaCmd as MediaKey;
pub(crate) fn media_key(c: MediaKey) {
    worker::send(worker::Req::MediaCmd(c));
}

/// The same picture is on several displays.
pub fn duplicating() -> bool {
    system::projection() == Some(system::Projection::Duplicate)
}

use crate::app;
use crate::audio::apps::AppList;
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::panelview::{Act, View};
use crate::plugins::panels::{self, Place};
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use core::ffi::c_void;
use media::MediaCmd;
use std::cell::Cell;
use std::time::Instant;
use system::Projection;
use worker::{Req, State, WM_QS_UPDATE};

const CLASS: &str = "BS_QuickSettings";
/// --shell-test only: drive the panel without a mouse (see `test_command`).
pub const WM_QS_TEST: u32 = WM_APP + 121;
const WM_QS_SUBMIT: u32 = WM_APP + 122;
const WM_QS_COLLAPSE: u32 = WM_APP + 123;
const T_REFRESH: usize = 1;
const T_ANIM: usize = 2;
const T_FG: usize = 3;
const T_PROJECT: usize = 4;
const WM_PROJECT_KEY: u32 = WM_APP + 124;
const ID_PASSWORD: usize = 100;
const ANIM_MS: f32 = 160.0;

// ---- layout, in 96-dpi pixels
const W: i32 = 360;
const MEDIA_H: i32 = 132;
const GAP: i32 = 12;
const PAD: i32 = 16;
const TILE_W: i32 = 96;
const TILE_H: i32 = 48;
const SPLIT_W: i32 = 56;
const COL_GAP: i32 = 12;
const LABEL_H: i32 = 28;
const ROW_GAP: i32 = 6;
const COLS: usize = 3;
const PLAN_ROW: i32 = 36;
const SLIDER_ROW: i32 = 48;
const FOOTER_H: i32 = 48;
const HEADER_H: i32 = 52;
const LIST_ROW: i32 = 52;
const SUBPAGE_MIN: i32 = 420;
const RADIUS: i32 = 8;
/// A card of a plugin: its title, and the most it may take.
const CARD_TITLE: i32 = 40;
const CARD_MOST: i32 = 320;

thread_local! {
    static PANEL: Cell<HWND> = const { Cell::new(0) };
    static CLOSED_AT: Cell<Option<Instant>> = const { Cell::new(None) };
    static ENTRY: Cell<Entry> = const { Cell::new(Entry::Quick) };
}

// ------------------------------------------------------------------ pure layout

/// (row, column) of tile `i`.
pub(crate) fn tile_slot(i: usize) -> (usize, usize) {
    (i / COLS, i % COLS)
}
pub(crate) fn grid_height(tiles: usize) -> i32 {
    let rows = tiles.div_ceil(COLS).max(1) as i32;
    rows * (TILE_H + LABEL_H) + (rows - 1) * ROW_GAP
}
/// Height of the Quick Settings card (96 dpi).
pub(crate) fn main_height(tiles: usize, brightness: bool) -> i32 {
    PAD + grid_height(tiles) + 4 + SLIDER_ROW * brightness as i32 + 8 + FOOTER_H
}
/// Height of the whole window: the media card, a gap and the main card.
pub(crate) fn window_height(media: bool, card: i32) -> i32 {
    if media {
        MEDIA_H + GAP + card
    } else {
        card
    }
}
/// Slider value (0..=1) for a mouse x over a track from `left` to `right`.
pub(crate) fn slider_value(x: i32, left: i32, right: i32) -> f32 {
    ((x - left) as f32 / (right - left).max(1) as f32).clamp(0.0, 1.0)
}

// ------------------------------------------------------------------ tiles

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tile {
    Wifi,
    Bluetooth,
    Airplane,
    EnergySaver,
    NightLight,
    Accessibility,
    Hotspot,
    Project,
    Cast,
    LiveCaptions,
    Nearby,
}

/// The tiles of Quick Settings, in order. The network ones are in the network
/// panel, and with a battery the power ones are in the battery panel.
pub(crate) fn tile_list(battery: bool) -> Vec<Tile> {
    use Tile::*;
    let mut v = if battery { vec![] } else { vec![EnergySaver, NightLight] };
    v.extend([Accessibility, Project, Cast, LiveCaptions, Nearby]);
    v
}
const NET_TILES: [Tile; 2] = [Tile::Airplane, Tile::Hotspot];
const POWER_TILES: [Tile; 2] = [Tile::EnergySaver, Tile::NightLight];

impl Tile {
    fn name(self) -> &'static str {
        match self {
            Tile::Wifi => "Wi-Fi",
            Tile::Bluetooth => "Bluetooth",
            Tile::Airplane => tr!("Airplane mode"),
            Tile::EnergySaver => tr!("Energy saver"),
            Tile::NightLight => tr!("Night light"),
            Tile::Accessibility => tr!("Accessibility"),
            Tile::Hotspot => tr!("Mobile hotspot"),
            Tile::Project => tr!("Project"),
            Tile::Cast => tr!("Cast"),
            Tile::LiveCaptions => tr!("Live captions"),
            Tile::Nearby => tr!("Nearby sharing"),
        }
    }
    fn glyph(self) -> char {
        match self {
            Tile::Wifi => g::WIFI,
            Tile::Bluetooth => '\u{E702}',
            Tile::Airplane => '\u{E709}',
            Tile::EnergySaver => '\u{E8BE}',
            Tile::NightLight => '\u{F08C}',
            Tile::Accessibility => '\u{E776}',
            Tile::Hotspot => '\u{E704}',
            Tile::Project => '\u{EBC6}',
            Tile::Cast => '\u{EC15}',
            Tile::LiveCaptions => '\u{E7F0}',
            Tile::Nearby => '\u{E72D}',
        }
    }
    /// Has a ">" part that opens a sub-page.
    fn split(self) -> bool {
        matches!(self, Tile::Wifi | Tile::Bluetooth)
    }
    fn settings_uri(self) -> &'static str {
        match self {
            Tile::Wifi => "ms-settings:network-wifi",
            Tile::Bluetooth => "ms-settings:bluetooth",
            Tile::Airplane => "ms-settings:network-airplanemode",
            Tile::EnergySaver => "ms-settings:batterysaver",
            Tile::NightLight => "ms-settings:nightlight",
            Tile::Accessibility => "ms-settings:easeofaccess",
            Tile::Hotspot => "ms-settings:network-mobilehotspot",
            Tile::Project => "ms-settings:display",
            Tile::Cast => "ms-settings-connectabledevices:devicediscovery",
            Tile::LiveCaptions => "ms-settings:easeofaccess-hearing",
            Tile::Nearby => "ms-settings:crossdevice",
        }
    }
}

// ------------------------------------------------------------------ panel

/// The taskbar icon a panel belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    /// Everything that has no icon of its own (also Win+A).
    Quick,
    Network,
    Volume,
    Battery,
}
impl Entry {
    fn home(self) -> Page {
        match self {
            Entry::Quick => Page::Main,
            Entry::Network => Page::Net,
            Entry::Volume => Page::Volume,
            Entry::Battery => Page::Battery,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Main,
    Net,
    Volume,
    Battery,
    Wifi,
    Bluetooth,
    Project,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hot {
    None,
    Tile(Tile),
    TileMore(Tile),
    Bright,
    Settings,
    Prev,
    PlayPause,
    Next,
    Back,
    Switch,
    Net(usize),
    NetBtn(usize),
    More,
    Dev(usize),
    Proj(usize),
    Plan(usize),
    Location,
}

struct Panel {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    anchor: RECT,
    entry: Entry,
    battery: bool,
    page: Page,
    project_sel: Option<usize>,
    anim: Option<(Instant, i32)>,
    hot: Hot,
    pressed: Hot,
    rects: Vec<(RECT, Hot)>,
    st: State,
    /// The brightness slider is being dragged.
    drag: bool,
    drag_rect: RECT,
    bright_local: Option<u32>,
    /// Optimistic tile states after a click, until the worker confirms.
    pending: Vec<(Tile, bool, Instant)>,
    wifi_sel: Option<String>,
    scroll: gfx::VScroll,
    list_rect: RECT,
    edit: HWND,
    edit_brush: HBRUSH,
    keep_open: bool,
    ticks: u32,
    thumb: Option<(usize, HBITMAP)>,
    app_icon: Option<(String, HICON)>,
    show_bright: bool,
    show_media: bool,
    /// What plugins add to this panel, each in a card above ours.
    cards: Vec<View>,
    card_apps: AppList,
    /// The card the mouse was pressed in.
    card_down: Option<usize>,
    test_fake_wifi: bool,
    test_no_media: bool,
}

/// A panel is on screen.
pub fn is_open() -> bool {
    PANEL.with(|p| p.get()) != 0
}

/// Close the panel if it is open (deferred: posts WM_CLOSE).
pub fn close() {
    let h = PANEL.with(|p| p.get());
    if h != 0 {
        unsafe { PostMessageW(h, WM_CLOSE, 0, 0) };
    }
}

/// Win+P enters the Project page; another press advances its highlighted mode.
pub fn project_key(anchor: RECT) {
    let h = PANEL.with(|p| p.get());
    if h == 0 {
        ENTRY.with(|e| e.set(Entry::Quick));
        open(anchor, false);
    }
    let h = PANEL.with(|p| p.get());
    if h != 0 { unsafe { PostMessageW(h, WM_PROJECT_KEY, 0, 0) }; }
}

/// Open the panel for a tray icon at `anchor` (screen rect), or close it when
/// it is open (a click on the icon while it is open closes it, a click on
/// another icon switches to that icon's view).
pub fn toggle(anchor: RECT, entry: Entry) {
    let same = ENTRY.with(|e| e.replace(entry)) == entry;
    let h = PANEL.with(|p| p.get());
    if h != 0 {
        if same {
            close();
        } else {
            // another icon: its panel opens in this one's place
            unsafe { SendMessageW(h, WM_CLOSE, 0, 0) };
            open(anchor, false);
        }
        return;
    }
    if same && CLOSED_AT.with(|c| c.get().is_some_and(|t| t.elapsed().as_millis() < 300)) {
        return;
    }
    open(anchor, false);
}

/// --shell-test: open without closing on deactivation.
pub fn test_open(anchor: RECT) {
    if let Some(h) = Some(PANEL.with(|p| p.get())).filter(|&h| h != 0) {
        unsafe { DestroyWindow(h) };
    }
    ENTRY.with(|e| e.set(Entry::Quick));
    open(anchor, true);
}

/// `--quick-shot <folder>`: draw every panel to a PNG, without showing one.
pub fn screenshots(dir: &str) {
    worker::send(Req::Refresh { slow: true });
    let t0 = Instant::now();
    while t0.elapsed().as_secs() < 8 && !(worker::state().loaded && t0.elapsed().as_secs() >= 2) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    crate::flyouts::screenshot_clock(dir);
    crate::calwin::screenshot(dir);
    crate::openwith::screenshot(dir);
    crate::transferui::screenshots(dir);
    crate::flyouts::screenshot_inputs(&format!("{dir}\\inputs.png"));
    for (name, entry, page) in [("quick", Entry::Quick, None), ("network", Entry::Network, None), ("wifi", Entry::Network, Some(Page::Wifi)), ("bluetooth", Entry::Network, Some(Page::Bluetooth)), ("project", Entry::Quick, Some(Page::Project)), ("battery", Entry::Battery, None)] {
        ENTRY.with(|e| e.set(entry));
        let mut p = new_panel(RECT::default(), true, unsafe { GetDpiForSystem() });
        p.page = page.unwrap_or(p.page);
        let (w, h) = p.size();
        crate::gfx::draw_to_png(&format!("{dir}\\{name}.png"), w, h, |dc, rc| p.draw(dc, &rc));
    }
}

fn open(anchor: RECT, keep_open: bool) {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Panel>(CLASS, CS_DBLCLKS, IDC_ARROW));
    crate::flyouts::close_any();
    let m = unsafe { MonitorFromPoint(POINT { x: (anchor.left + anchor.right) / 2, y: (anchor.top + anchor.bottom) / 2 }, MONITOR_DEFAULTTOPRIMARY) };
    let dpi = taskbar::monitor_dpi(m);
    let p = new_panel(anchor, keep_open, dpi);
    let (w, h) = p.size();
    let (x, y) = taskbar::popup_origin(&anchor, w, h, sc(12, dpi));
    let hwnd = create_window(p, CLASS, tr!("Quick settings"), WS_POPUP, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, x, y, w, h, 0);
    if hwnd == 0 {
        return;
    }
    PANEL.with(|c| c.set(hwnd));
    worker::set_notify(hwnd);
    if ENTRY.with(|e| e.get()) == Entry::Network {
        worker::send(Req::WifiScan);
    }
    worker::send(Req::Refresh { slow: true });
    unsafe {
        SetTimer(hwnd, T_REFRESH, 1000, std::ptr::null());
        SetTimer(hwnd, T_FG, 300, std::ptr::null());
        if ENTRY.with(|e| e.get()) == Entry::Volume {
            // the mixer is the whole panel; this window stays under it, with the focus
            crate::audio::open_mixer(hwnd, window_rect(hwnd), true);
            if crate::audio::mixer_open() {
                crate::slide::clip_away(hwnd);
            }
        } else {
            crate::slide::open(hwnd);
        }
        ShowWindow(hwnd, SW_SHOW);
    }
    force_foreground(hwnd);
    taskbar::repaint_all();
}

fn has_battery() -> bool {
    crate::sysinfo::battery().is_some()
}

/// Where a plugin says that its panel goes, for each of ours that has cards.
fn place_of(e: Entry) -> Option<Place> {
    match e {
        Entry::Quick => Some(Place::Quick),
        Entry::Network => Some(Place::Network),
        Entry::Battery => Some(Place::Battery),
        Entry::Volume => None, // the mixer has tabs
    }
}

fn new_panel(anchor: RECT, keep_open: bool, dpi: u32) -> Panel {
    let st = worker::state();
    let cards = place_of(ENTRY.with(|e| e.get())).map(panels::at).unwrap_or_default();
    Panel {
        hwnd: 0,
        dpi,
        fonts: Fonts::new(dpi),
        bb: Default::default(),
        anchor,
        entry: ENTRY.with(|e| e.get()),
        battery: has_battery(),
        page: ENTRY.with(|e| e.get()).home(),
        project_sel: None,
        anim: None,
        hot: Hot::None,
        pressed: Hot::None,
        rects: vec![],
        show_bright: st.brightness.is_some(),
        cards: cards.into_iter().map(|d| View::new(d.key, dpi, false)).collect(),
        card_apps: AppList::sample(&[], &[]),
        card_down: None,
        show_media: ENTRY.with(|e| e.get()) == Entry::Quick && has_media(&st),
        st,
        drag: false,
        drag_rect: RECT::default(),
        bright_local: None,
        pending: vec![],
        wifi_sel: None,
        scroll: Default::default(),
        list_rect: RECT::default(),
        edit: 0,
        edit_brush: 0,
        keep_open,
        ticks: 0,
        thumb: None,
        app_icon: None,
        test_fake_wifi: false,
        test_no_media: false,
    }
}

fn has_media(st: &State) -> bool {
    st.media.as_ref().is_some_and(|m| !m.title.is_empty() || !m.app_id.is_empty())
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CombineRgn(dst: HRGN, a: HRGN, b: HRGN, mode: i32) -> i32;
    fn SetViewportOrgEx(dc: HDC, x: i32, y: i32, old: *mut POINT) -> BOOL;
}

/// The colors of the panels and their tiles; the snap layouts (snap.rs) have them too.
pub(crate) struct Pal {
    pub card: COLORREF,
    pub footer: COLORREF,
    pub tile: COLORREF,
    pub tile_hover: COLORREF,
    pub tile_border: COLORREF,
    pub on: COLORREF,
    pub on_hover: COLORREF,
    pub on_text: COLORREF,
    pub button: COLORREF,
}
pub(crate) fn pal(t: &Theme) -> Pal {
    if t.dark {
        Pal {
            card: gfx::rgb(40, 40, 40),
            footer: gfx::rgb(32, 32, 32),
            tile: gfx::rgb(55, 55, 55),
            tile_hover: gfx::rgb(64, 64, 64),
            tile_border: gfx::rgb(66, 66, 66),
            on: t.accent,
            on_hover: gfx::blend(t.accent, gfx::rgb(40, 40, 40), 0.88),
            on_text: t.accent_text,
            button: gfx::rgb(52, 52, 52),
        }
    } else {
        Pal {
            card: gfx::rgb(249, 249, 249),
            footer: gfx::rgb(238, 238, 238),
            tile: gfx::rgb(255, 255, 255),
            tile_hover: gfx::rgb(245, 245, 245),
            tile_border: gfx::rgb(222, 222, 222),
            on: t.accent,
            on_hover: gfx::blend(t.accent, gfx::rgb(255, 255, 255), 0.88),
            on_text: t.accent_text,
            button: gfx::rgb(255, 255, 255),
        }
    }
}

impl Panel {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    // -------------------------------------------------------------- geometry
    fn card_h96(&self) -> i32 {
        match self.page {
            Page::Main => main_height(self.tiles().len(), self.show_bright && !self.battery),
            Page::Net => PAD / 2 + (self.st.wired.len().min(3) as i32 + 2) * LIST_ROW + PAD + grid_height(NET_TILES.len()) + 8 + FOOTER_H,
            Page::Volume => 160,
            Page::Battery => PAD / 2 + 64 + 8 + grid_height(POWER_TILES.len()) + 4 + SLIDER_ROW + 32 + self.plans().len() as i32 * PLAN_ROW + 12 + FOOTER_H,
            Page::Project => HEADER_H + 4 * LIST_ROW + 8 + FOOTER_H,
            Page::Wifi | Page::Bluetooth => SUBPAGE_MIN,
        }
    }
    fn size(&self) -> (i32, i32) {
        (self.s(W), self.s(window_height(self.show_media, self.card_h96())) + self.plugin_cards().iter().map(|r| gfx::height(r) + self.s(GAP)).sum::<i32>())
    }
    /// The cards of plugins, under the media one. Those that said nothing yet have no height.
    fn plugin_cards(&self) -> Vec<RECT> {
        let mut y = if self.show_media { self.s(MEDIA_H + GAP) } else { 0 };
        let mut v = vec![];
        for c in self.cards.iter().filter(|c| self.page == self.entry.home() && c.content().is_some()) {
            let h = self.s(CARD_TITLE) + c.height(self.s(W), &self.card_apps).min(self.s(CARD_MOST));
            v.push(gfx::rc(0, y, self.s(W), y + h));
            y += h + self.s(GAP);
        }
        v
    }
    /// The card at a point of the window (`plugin_cards` leaves out the empty ones).
    fn plugin_card_at(&self, x: i32, y: i32) -> Option<usize> {
        let n = self.plugin_cards().iter().position(|r| gfx::hit(r, x, y))?;
        self.cards.iter().enumerate().filter(|(_, c)| c.content().is_some()).nth(n).map(|(i, _)| i)
    }
    fn draw_cards(&mut self, dc: HDC, t: &Theme) {
        let places = self.plugin_cards();
        let (title_h, pad) = (self.s(CARD_TITLE), self.s(PAD));
        for (v, r) in self.cards.iter_mut().filter(|c| c.content().is_some()).zip(places) {
            gfx::fill(dc, &gfx::rc(r.left, r.top, r.right, r.bottom + sc(GAP, self.dpi)), crate::panelview::bg_color(t));
            let title = v.content().map(|c| c.title.clone()).unwrap_or_default();
            gfx::label(dc, &title, &gfx::rc(r.left + pad, r.top, r.right - pad, r.top + title_h), t.text, self.fonts.title);
            v.draw(dc, &gfx::rc(r.left, r.top + title_h, r.right, r.bottom), &self.fonts, t, &self.card_apps);
            gfx::round_frame(dc, &r, sc(RADIUS, self.dpi), t.border);
        }
    }
    fn media_rect(&self) -> Option<RECT> {
        self.show_media.then(|| gfx::rc(0, 0, self.s(W), self.s(MEDIA_H)))
    }
    fn card_rect(&self) -> RECT {
        let (w, h) = self.size();
        gfx::rc(0, h - self.s(self.card_h96()), w, h)
    }
    fn footer_rect(&self) -> RECT {
        let c = self.card_rect();
        gfx::rc(c.left, c.bottom - self.s(FOOTER_H), c.right, c.bottom)
    }

    /// Resize / move the window after the media card, brightness row or page changed.
    fn relayout(&mut self) {
        self.show_media = self.entry == Entry::Quick && has_media(&self.st);
        self.show_bright = self.show_bright || self.st.brightness.is_some();
        let (w, h) = self.size();
        let wr = window_rect(self.hwnd);
        let (x, y) = taskbar::popup_origin(&self.anchor, w, h, self.s(12));
        if wr.left != x || wr.top != y || gfx::width(&wr) != w || gfx::height(&wr) != h {
            unsafe { SetWindowPos(self.hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE) };
            if crate::audio::mixer_open() {
                crate::audio::open_mixer(self.hwnd, self.card_screen_rect(), true);
            }
        }
        self.apply_region();
        self.update_edit();
        invalidate(self.hwnd);
    }
    fn apply_region(&self) {
        if self.entry == Entry::Volume && crate::audio::mixer_open() {
            return; // hidden: the mixer is the panel
        }
        let r = 2 * self.s(RADIUS);
        let c = self.card_rect();
        unsafe {
            let rgn = CreateRoundRectRgn(c.left, c.top, c.right + 1, c.bottom + 1, r, r);
            if let Some(m) = self.media_rect() {
                let m2 = CreateRoundRectRgn(m.left, m.top, m.right + 1, m.bottom + 1, r, r);
                CombineRgn(rgn, rgn, m2, 2 /*RGN_OR*/);
                DeleteObject(m2);
            }
            for m in self.plugin_cards() {
                let m2 = CreateRoundRectRgn(m.left, m.top, m.right + 1, m.bottom + 1, r, r);
                CombineRgn(rgn, rgn, m2, 2 /*RGN_OR*/);
                DeleteObject(m2);
            }
            crate::slide::set_shape(self.hwnd, rgn);
        }
    }
    fn card_screen_rect(&self) -> RECT {
        let c = self.card_rect();
        let mut p = POINT { x: c.left, y: c.top };
        unsafe { ClientToScreen(self.hwnd, &mut p) };
        gfx::rcw(p.x, p.y, gfx::width(&c), gfx::height(&c))
    }

    fn tiles(&self) -> Vec<Tile> {
        tile_list(self.battery)
    }

    // -------------------------------------------------------------- tile state
    fn tile_on(&self, t: Tile) -> bool {
        if let Some((_, v, _)) = self.pending.iter().find(|(x, _, at)| *x == t && at.elapsed().as_secs() < 5) {
            return *v;
        }
        let s = &self.st;
        match t {
            Tile::Wifi => s.wifi.radio_on.or(s.wifi_radio) == Some(true) && !s.wifi.hw_off,
            Tile::Bluetooth => s.bt_radio == Some(true),
            Tile::Airplane => s.airplane == Some(true),
            Tile::EnergySaver => s.saver,
            Tile::NightLight => s.night == Some(true),
            Tile::Hotspot => s.hotspot == Some(true),
            _ => false,
        }
    }
    fn tile_available(&self, t: Tile) -> bool {
        let s = &self.st;
        if !s.loaded {
            return true;
        }
        match t {
            Tile::Wifi => s.wifi.present || s.wifi_radio.is_some(),
            Tile::Bluetooth => s.bt_radio.is_some(),
            _ => true,
        }
    }
    fn tile_label(&self, t: Tile) -> String {
        let on = self.tile_on(t);
        match t {
            Tile::Wifi if on => match self.st.wifi.connected() {
                Some(n) => n.ssid.clone(),
                None => if self.st.loaded { tr!("Available").into() } else { "Wi-Fi".into() },
            },
            Tile::Bluetooth if on => match self.st.bt_devices.iter().find(|d| d.connected) {
                Some(d) => d.name.clone(),
                None => tr!("Not connected").into(),
            },
            _ => t.name().into(),
        }
    }

    // -------------------------------------------------------------- drawing
    fn draw(&mut self, dc: HDC, cr: &RECT) {
        let t = gfx::theme();
        let p = pal(&t);
        self.rects.clear();
        gfx::fill(dc, cr, p.card);
        let r2 = self.s(RADIUS);
        if let Some(m) = self.media_rect() {
            gfx::fill(dc, &gfx::rc(0, m.bottom, cr.right, m.bottom + self.s(GAP)), p.footer);
            gfx::round_fill(dc, &m, r2, p.card);
            self.draw_media(dc, &m, &t, &p);
            gfx::round_frame(dc, &gfx::rc(m.left, m.top, m.right, m.bottom), r2, t.border);
        }
        if !self.cards.is_empty() {
            self.draw_cards(dc, &t);
        }
        let card = self.card_rect();
        let foot = self.footer_rect();
        gfx::fill(dc, &card, p.card);
        gfx::fill(dc, &foot, p.footer);
        gfx::hline(dc, foot.left, foot.right, foot.top, t.border);
        // Page content, sliding while animating.
        let dx = self.anim.filter(|_| crate::util::animations()).map(|(t0, dir)| {
            let k = (t0.elapsed().as_millis() as f32 / ANIM_MS).min(1.0);
            let e = 1.0 - (1.0 - k) * (1.0 - k) * (1.0 - k);
            ((1.0 - e) * gfx::width(&card) as f32 * dir as f32) as i32
        });
        unsafe {
            let sv = SaveDC(dc);
            IntersectClipRect(dc, card.left, card.top, card.right, card.bottom);
            if let Some(dx) = dx {
                SetViewportOrgEx(dc, dx, 0, std::ptr::null_mut());
            }
            match self.page {
                Page::Main => self.draw_main(dc, &card, &t, &p),
                Page::Net => self.draw_net(dc, &card, &t, &p),
                Page::Volume => {}
                Page::Battery => self.draw_battery(dc, &card, &t, &p),
                Page::Wifi => self.draw_wifi(dc, &card, &t, &p),
                Page::Bluetooth => self.draw_bt(dc, &card, &t, &p),
                Page::Project => self.draw_project(dc, &card, &t, &p),
            }
            RestoreDC(dc, sv);
        }
        if dx.is_some() {
            self.rects.clear();
        }
        gfx::round_frame(dc, &card, r2, t.border);
    }

    fn hot_fill(&self, dc: HDC, r: &RECT, h: Hot, t: &Theme) {
        if self.hot == h && h != Hot::None {
            gfx::round_fill(dc, r, self.s(4), t.hover);
        }
    }

    fn draw_media(&mut self, dc: HDC, m: &RECT, t: &Theme, p: &Pal) {
        let Some(info) = self.st.media.clone() else { return };
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        // app icon + name
        let icon = self.media_icon(&info.app_id);
        let mut x = m.left + s(PAD);
        if icon != 0 {
            crate::thumbs::draw_hicon(dc, icon, x, m.top + s(14), s(16));
            x += s(24);
        }
        let app = crate::startmenu::app_name(&info.app_id).unwrap_or_else(|| media::friendly_app_name(&info.app_id));
        let thumb_sz = s(76);
        let tr = gfx::rcw(m.right - s(PAD) - thumb_sz, m.top + s(14), thumb_sz, thumb_sz);
        gfx::label(dc, &app, &gfx::rc(x, m.top + s(10), tr.left - s(8), m.top + s(34)), t.dim, self.fonts.small);
        // album art
        let has_thumb = self.draw_thumb(dc, &tr, &info);
        let text_right = if has_thumb { tr.left - s(12) } else { m.right - s(PAD) };
        let title = if info.title.is_empty() { app.clone() } else { info.title.clone() };
        gfx::label(dc, &title, &gfx::rc(m.left + s(PAD), m.top + s(40), text_right, m.top + s(62)), t.text, self.fonts.title);
        gfx::label(dc, &info.artist, &gfx::rc(m.left + s(PAD), m.top + s(62), text_right, m.top + s(82)), t.dim, self.fonts.ui);
        // controls
        let bw = s(44);
        let bh = s(34);
        let total = 3 * bw + 2 * s(6);
        let left = if has_thumb { m.left + s(PAD) - s(10) } else { (m.left + m.right - total) / 2 };
        let y = m.bottom - s(12) - bh;
        let btns = [(Hot::Prev, '\u{E892}', info.can_prev), (Hot::PlayPause, if info.playing { g::PAUSE } else { g::PLAY }, info.can_toggle), (Hot::Next, '\u{E893}', info.can_next)];
        for (i, (h, gl, enabled)) in btns.into_iter().enumerate() {
            let r = gfx::rcw(left + i as i32 * (bw + s(6)), y, bw, bh);
            if enabled {
                self.hot_fill(dc, &r, h, t);
                self.rects.push((r, h));
            }
            gfx::glyph(dc, self.fonts.icon, gl, &r, if enabled { t.text } else { t.dim });
        }
        let _ = p;
    }

    /// Icon of the media app: the Start menu's app list (packaged apps) or a running window of it.
    fn media_icon(&mut self, app_id: &str) -> HICON {
        if let Some((id, h)) = &self.app_icon {
            if id == app_id {
                return *h;
            }
        }
        let lower = app_id.to_ascii_lowercase();
        let exe = if lower.ends_with(".exe") { lower.clone() } else { format!("{lower}.exe") };
        let h = crate::startmenu::app_icon(app_id)
            .or_else(|| {
                taskbar::with(|s| {
                    s.tasks
                        .iter()
                        .find(|t| t.icon != 0 && (t.aumid.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(app_id)) || file_name(&t.exe).eq_ignore_ascii_case(&exe)))
                        .map(|t| t.icon)
                })
                .flatten()
            })
            .unwrap_or(0);
        self.app_icon = Some((app_id.to_string(), h));
        h
    }

    fn draw_thumb(&mut self, dc: HDC, r: &RECT, info: &media::MediaInfo) -> bool {
        let Some(th) = info.thumb.as_ref() else { return false };
        let key = std::sync::Arc::as_ptr(th) as usize;
        if self.thumb.map(|(k, _)| k) != Some(key) {
            if let Some((_, b)) = self.thumb.take() {
                unsafe { DeleteObject(b) };
            }
            let bmp = unsafe {
                let mut bi: BITMAPINFO = zeroed();
                bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
                bi.bmiHeader.biWidth = th.size;
                bi.bmiHeader.biHeight = -th.size;
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                let mut bits: *mut c_void = std::ptr::null_mut();
                let b = CreateDIBSection(dc, &bi, 0, &mut bits, 0, 0);
                if b != 0 && !bits.is_null() {
                    std::ptr::copy_nonoverlapping(th.px.as_ptr(), bits as *mut u8, th.px.len().min((th.size * th.size * 4) as usize));
                }
                b
            };
            if bmp == 0 {
                return false;
            }
            self.thumb = Some((key, bmp));
        }
        let Some((_, bmp)) = self.thumb else { return false };
        unsafe {
            let mdc = CreateCompatibleDC(dc);
            let old = SelectObject(mdc, bmp);
            let sv = SaveDC(dc);
            let rr = 2 * self.s(6);
            let rgn = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, rr, rr);
            // The clip region is in device units: account for no viewport offset here (media card is not animated).
            SelectClipRgn(dc, rgn);
            SetStretchBltMode(dc, 4 /*HALFTONE*/);
            StretchBlt(dc, r.left, r.top, gfx::width(r), gfx::height(r), mdc, 0, 0, media::THUMB_PX, media::THUMB_PX, SRCCOPY);
            RestoreDC(dc, sv);
            DeleteObject(rgn);
            SelectObject(mdc, old);
            DeleteDC(mdc);
        }
        true
    }

    /// Tiles from the left, `COLS` in a row. Returns the bottom of the grid.
    fn draw_tiles(&mut self, dc: HDC, card: &RECT, gy: i32, tiles: &[Tile], t: &Theme, p: &Pal) -> i32 {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        for (i, &tile) in tiles.iter().enumerate() {
            let (row, col) = tile_slot(i);
            let x = card.left + s(PAD) + col as i32 * s(TILE_W + COL_GAP);
            let y = gy + row as i32 * s(TILE_H + LABEL_H + ROW_GAP);
            let tr = gfx::rcw(x, y, s(TILE_W), s(TILE_H));
            self.draw_tile(dc, &tr, tile, t, p);
            let lr = gfx::rcw(x - s(4), y + s(TILE_H), s(TILE_W + 8), s(LABEL_H));
            gfx::text(dc, tile.name(), &lr, if self.tile_available(tile) { t.text } else { t.dim }, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_END_ELLIPSIS);
        }
        gy + s(grid_height(tiles.len()))
    }

    fn draw_brightness(&mut self, dc: HDC, card: &RECT, y: i32, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let v = self.bright_local.or(self.st.brightness).unwrap_or(0) as f32 / 100.0;
        let enabled = self.st.brightness.is_some();
        let ir = gfx::rcw(card.left + s(PAD) - s(6), y + s(4), s(40), s(40));
        gfx::glyph(dc, self.fonts.icon, '\u{E706}', &ir, if enabled { t.text } else { t.dim });
        let track = self.slider_track(card, y);
        self.draw_slider(dc, &track, v, enabled, t, p);
        let vr = gfx::rc(track.right + s(12), y, card.right - s(PAD), y + s(SLIDER_ROW));
        if enabled {
            gfx::text(dc, &format!("{}%", (v * 100.0).round() as i32), &vr, t.dim, self.fonts.small, DT_SINGLELINE | DT_RIGHT | DT_VCENTER);
            self.rects.push((gfx::rc(track.left - s(10), y, track.right + s(10), y + s(SLIDER_ROW)), Hot::Bright));
        }
    }

    fn draw_main(&mut self, dc: HDC, card: &RECT, t: &Theme, p: &Pal) {
        let tiles = self.tiles();
        let y = self.draw_tiles(dc, card, card.top + self.s(PAD), &tiles, t, p) + self.s(4);
        if self.show_bright && !self.battery {
            self.draw_brightness(dc, card, y, t, p);
        }
        let f = self.footer_rect();
        let gr = gfx::rcw(f.right - self.s(PAD) - self.s(32), f.top + self.s(8), self.s(36), self.s(32));
        self.hot_fill(dc, &gr, Hot::Settings, t);
        gfx::glyph(dc, self.fonts.icon, g::SETTINGS, &gr, t.text);
        self.rects.push((gr, Hot::Settings));
    }

    // ---- network panel

    fn draw_net(&mut self, dc: HDC, card: &RECT, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let mut y = card.top + s(PAD / 2);
        let text = |me: &Self, row: &RECT, right: i32, gl: char, name: &str, status: &str, up: bool| {
            let ir = gfx::rcw(row.left + s(6), row.top, s(32), s(LIST_ROW));
            gfx::glyph(dc, me.fonts.icon_lg, gl, &ir, if up { t.text } else { t.dim });
            let tx = ir.right + s(10);
            gfx::label(dc, name, &gfx::rc(tx, row.top + s(7), right, row.top + s(27)), t.text, if up { me.fonts.bold } else { me.fonts.ui });
            gfx::label(dc, status, &gfx::rc(tx, row.top + s(27), right, row.top + s(45)), t.dim, me.fonts.small);
        };
        for (name, status, up) in self.st.wired.clone().iter().take(3) {
            let row = gfx::rcw(card.left + s(8), y, gfx::width(card) - s(16), s(LIST_ROW));
            text(self, &row, row.right - s(8), g::ETHERNET, name, status, *up);
            y += s(LIST_ROW);
        }
        for tile in [Tile::Wifi, Tile::Bluetooth] {
            let row = gfx::rcw(card.left + s(8), y, gfx::width(card) - s(16), s(LIST_ROW));
            let (on, avail) = (self.tile_on(tile), self.tile_available(tile));
            let status = if !avail {
                if tile == Tile::Wifi { tr!("No Wi-Fi adapter was found").into() } else { tr!("No Bluetooth radio was found").into() }
            } else if !on {
                tr!("Off").into()
            } else {
                self.tile_label(tile)
            };
            if avail {
                self.hot_fill(dc, &row, Hot::TileMore(tile), t);
                self.rects.push((row, Hot::TileMore(tile)));
            }
            text(self, &row, row.right - s(92), tile.glyph(), tile.name(), &status, on && avail);
            if avail {
                let ch = gfx::rcw(row.right - s(30), row.top, s(24), s(LIST_ROW));
                gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_RIGHT, &ch, t.dim);
                let sw = gfx::rcw(ch.left - s(48), row.top + (s(LIST_ROW) - s(20)) / 2, s(40), s(20));
                self.draw_switch(dc, &sw, on, self.hot == Hot::Tile(tile), t, p);
                self.rects.push((gfx::inflate(&sw, s(6), s(8)), Hot::Tile(tile)));
            }
            y += s(LIST_ROW);
        }
        self.draw_tiles(dc, card, y + s(PAD), &NET_TILES, t, p);
        self.draw_footer_link(dc, tr!("Network settings"), t);
    }

    // ---- battery panel

    fn plans(&self) -> &[crate::cpanel::Plan] {
        &self.st.plans
    }

    fn draw_battery(&mut self, dc: HDC, card: &RECT, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let (pct, charging) = crate::sysinfo::battery().unwrap_or((100, true));
        let idx = ((pct as usize + 5) / 10).min(10);
        let gl = if charging { g::BATTERY_CHARGING[idx] } else { g::BATTERY[idx] };
        let mut y = card.top + s(PAD / 2);
        gfx::glyph(dc, self.fonts.icon_lg, gl, &gfx::rcw(card.left + s(PAD), y, s(36), s(64)), if pct <= 10 && !charging { t.danger } else { t.text });
        let tx = card.left + s(PAD) + s(50);
        gfx::label(dc, &format!("{pct}%"), &gfx::rc(tx, y + s(8), card.right - s(PAD), y + s(36)), t.text, self.fonts.title);
        gfx::label(dc, &crate::sysinfo::battery_status(), &gfx::rc(tx, y + s(36), card.right - s(PAD), y + s(56)), t.dim, self.fonts.small);
        y += s(64 + 8);
        y = self.draw_tiles(dc, card, y, &POWER_TILES, t, p) + s(4);
        self.draw_brightness(dc, card, y, t, p);
        y += s(SLIDER_ROW);
        gfx::label(dc, tr!("Power plan"), &gfx::rc(card.left + s(PAD), y, card.right - s(PAD), y + s(32)), t.dim, self.fonts.small);
        y += s(32);
        for (i, plan) in self.st.plans.clone().iter().enumerate() {
            let row = gfx::rcw(card.left + s(8), y, gfx::width(card) - s(16), s(PLAN_ROW));
            self.hot_fill(dc, &row, Hot::Plan(i), t);
            if plan.active {
                gfx::round_fill(dc, &gfx::rcw(row.left, row.top + s(9), s(3), s(18)), s(2), p.on);
                gfx::glyph(dc, self.fonts.icon_sm, g::CHECK, &gfx::rcw(row.right - s(36), row.top, s(28), s(PLAN_ROW)), p.on);
            }
            gfx::label(dc, &plan.name, &gfx::rc(row.left + s(12), row.top, row.right - s(40), row.bottom), t.text, if plan.active { self.fonts.bold } else { self.fonts.ui });
            self.rects.push((row, Hot::Plan(i)));
            y += s(PLAN_ROW);
        }
        self.draw_footer_link(dc, tr!("Power options"), t);
    }

    fn slider_track(&self, card: &RECT, y: i32) -> RECT {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let left = card.left + s(PAD) + s(42);
        let right = card.right - s(PAD) - s(56) - s(16);
        let cy = y + s(SLIDER_ROW) / 2;
        gfx::rc(left, cy - s(2), right, cy + s(2))
    }

    fn draw_slider(&self, dc: HDC, track: &RECT, v: f32, active: bool, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |x| sc(x, dpi);
        let v = v.clamp(0.0, 1.0);
        let col = if active { p.on } else { t.dim };
        gfx::round_fill(dc, track, s(2), if t.dark { gfx::rgb(100, 100, 100) } else { gfx::rgb(160, 160, 160) });
        let fx = track.left + (gfx::width(track) as f32 * v).round() as i32;
        gfx::round_fill(dc, &gfx::rc(track.left, track.top, fx.max(track.left + s(4)), track.bottom), s(2), col);
        let cy = (track.top + track.bottom) / 2;
        let k = s(20);
        let knob = gfx::rcw(fx - k / 2, cy - k / 2, k, k);
        gfx::round_fill(dc, &knob, k / 2, if t.dark { gfx::rgb(69, 69, 69) } else { gfx::rgb(255, 255, 255) });
        gfx::round_frame(dc, &knob, k / 2, p.tile_border);
        let i = if self.drag { s(14) } else { s(12) };
        gfx::round_fill(dc, &gfx::rcw(fx - i / 2, cy - i / 2, i, i), i / 2, col);
    }

    fn draw_tile(&mut self, dc: HDC, r: &RECT, tile: Tile, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let on = self.tile_on(tile);
        let avail = self.tile_available(tile);
        let rad = s(4);
        let (bg, bgh, fg) = if on { (p.on, p.on_hover, p.on_text) } else { (p.tile, p.tile_hover, if avail { t.text } else { t.dim }) };
        gfx::round_fill(dc, r, rad, bg);
        if tile.split() {
            let left = gfx::rc(r.left, r.top, r.left + s(SPLIT_W), r.bottom);
            let right = gfx::rc(left.right, r.top, r.right, r.bottom);
            if self.hot == Hot::Tile(tile) {
                gfx::round_fill(dc, &left, rad, bgh);
                if gfx::width(&left) > rad {
                    gfx::fill(dc, &gfx::rc(left.right - rad, left.top, left.right, left.bottom), bgh);
                }
            }
            if self.hot == Hot::TileMore(tile) {
                gfx::round_fill(dc, &right, rad, bgh);
                gfx::fill(dc, &gfx::rc(right.left, right.top, right.left + rad, right.bottom), bgh);
            }
            if !on {
                gfx::round_frame(dc, r, rad, p.tile_border);
            }
            gfx::vline(dc, left.right, r.top + s(10), r.bottom - s(10), if on { gfx::blend(p.on_text, p.on, 0.35) } else { p.tile_border });
            gfx::glyph(dc, self.fonts.icon, tile.glyph(), &left, fg);
            gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_RIGHT, &right, fg);
            self.rects.push((left, Hot::Tile(tile)));
            self.rects.push((right, Hot::TileMore(tile)));
        } else {
            if self.hot == Hot::Tile(tile) {
                gfx::round_fill(dc, r, rad, bgh);
            }
            if !on {
                gfx::round_frame(dc, r, rad, p.tile_border);
            }
            gfx::glyph(dc, self.fonts.icon, tile.glyph(), r, fg);
            self.rects.push((*r, Hot::Tile(tile)));
        }
    }

    /// Header of a sub-page: back button, title and an optional on/off switch.
    fn draw_header(&mut self, dc: HDC, card: &RECT, title: &str, switch: Option<bool>, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let br = gfx::rcw(card.left + s(PAD) - s(8), card.top + s(10), s(36), s(32));
        self.hot_fill(dc, &br, Hot::Back, t);
        gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_LEFT, &br, t.text);
        self.rects.push((br, Hot::Back));
        gfx::label(dc, title, &gfx::rc(br.right + s(8), card.top, card.right - s(80), card.top + s(HEADER_H)), t.text, self.fonts.title);
        if let Some(on) = switch {
            let sw = gfx::rcw(card.right - s(PAD) - s(40), card.top + (s(HEADER_H) - s(20)) / 2, s(40), s(20));
            self.draw_switch(dc, &sw, on, self.hot == Hot::Switch, t, p);
            self.rects.push((gfx::inflate(&sw, s(6), s(6)), Hot::Switch));
        }
    }

    fn draw_switch(&self, dc: HDC, r: &RECT, on: bool, hot: bool, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let h = gfx::height(r);
        let k = if hot { s(14) } else { s(12) };
        let cy = (r.top + r.bottom) / 2;
        if on {
            gfx::round_fill(dc, r, h / 2, if hot { p.on_hover } else { p.on });
            gfx::round_fill(dc, &gfx::rcw(r.right - s(4) - k, cy - k / 2, k, k), k / 2, p.on_text);
        } else {
            gfx::round_fill(dc, r, h / 2, if hot { p.tile_hover } else { p.card });
            gfx::round_frame(dc, r, h / 2, t.dim);
            gfx::round_fill(dc, &gfx::rcw(r.left + s(4), cy - k / 2, k, k), k / 2, t.dim);
        }
    }

    fn draw_footer_link(&mut self, dc: HDC, text: &str, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let f = self.footer_rect();
        let w = gfx::measure(dc, self.fonts.ui, text) + s(16);
        let r = gfx::rcw(f.left + s(PAD) - s(8), f.top + s(8), w, gfx::height(&f) - s(16));
        self.hot_fill(dc, &r, Hot::More, t);
        gfx::text(dc, text, &r, t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        self.rects.push((r, Hot::More));
    }

    fn list_area(&self, card: &RECT) -> RECT {
        gfx::rc(card.left, card.top + self.s(HEADER_H), card.right, card.bottom - self.s(FOOTER_H) - self.s(4))
    }

    /// A centred message in the list area (with an optional link below).
    fn draw_message(&mut self, dc: HDC, area: &RECT, msg: &str, link: Option<(&str, Hot)>, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let r = gfx::rc(area.left + s(PAD), area.top + s(16), area.right - s(PAD), area.top + s(64));
        gfx::text(dc, msg, &r, t.dim, self.fonts.ui, DT_CENTER | DT_WORDBREAK);
        if let Some((text, h)) = link {
            let w = gfx::measure(dc, self.fonts.ui, text) + s(20);
            let lr = gfx::rcw((area.left + area.right - w) / 2, r.bottom + s(4), w, s(30));
            self.hot_fill(dc, &lr, h, t);
            gfx::text(dc, text, &lr, t.accent, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            self.rects.push((lr, h));
        }
    }

    // ---- Wi-Fi page

    /// Height of row `i` of the Wi-Fi list (expanded rows hold buttons and maybe the key field).
    fn wifi_row_h(&self, n: &wifi::Network) -> i32 {
        let mut h = self.s(LIST_ROW);
        if self.wifi_sel.as_deref() == Some(n.ssid.as_str()) {
            h += self.s(44);
            if needs_password(n) {
                h += self.s(40);
            }
            if self.st.wifi_error.is_some() {
                h += self.s(20);
            }
        }
        h
    }

    fn wifi_message(&self) -> Option<(&'static str, Option<(&'static str, Hot)>)> {
        let w = &self.st.wifi;
        if !self.st.loaded {
            return Some((tr!("Looking for networks..."), None));
        }
        if !w.present {
            return Some((tr!("No Wi-Fi adapter was found."), None));
        }
        if w.hw_off {
            return Some((tr!("Wi-Fi is turned off with a hardware switch."), None));
        }
        if !self.tile_on(Tile::Wifi) {
            return Some((tr!("Wi-Fi is turned off."), None));
        }
        if w.error == 5 {
            return Some((tr!("Allow apps to access your location to see the Wi-Fi networks around you."), Some((tr!("Location settings"), Hot::Location))));
        }
        if w.networks.is_empty() {
            return Some((tr!("No Wi-Fi networks found."), None));
        }
        None
    }

    fn draw_wifi(&mut self, dc: HDC, card: &RECT, t: &Theme, p: &Pal) {
        let on = self.tile_on(Tile::Wifi);
        let avail = self.tile_available(Tile::Wifi);
        self.draw_header(dc, card, "Wi-Fi", avail.then_some(on), t, p);
        let area = self.list_area(card);
        self.list_rect = area;
        self.draw_footer_link(dc, tr!("More Wi-Fi settings"), t);
        if let Some((msg, link)) = self.wifi_message() {
            self.scroll.set(0, gfx::height(&area));
            self.draw_message(dc, &area, msg, link, t);
            return;
        }
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let nets = self.st.wifi.networks.clone();
        let total: i32 = nets.iter().map(|n| self.wifi_row_h(n)).sum();
        self.scroll.set(total, gfx::height(&area));
        unsafe {
            let sv = SaveDC(dc);
            IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
            let mut y = area.top - self.scroll.pos;
            for (i, n) in nets.iter().enumerate() {
                let h = self.wifi_row_h(n);
                let row = gfx::rc(area.left + s(8), y, area.right - s(12), y + h);
                if row.bottom > area.top && row.top < area.bottom {
                    self.draw_wifi_row(dc, &row, i, n, t, p);
                }
                y += h;
            }
            let track = gfx::rc(area.right - s(8), area.top, area.right - s(2), area.bottom);
            self.scroll.draw(dc, &track, t, self.dpi);
            RestoreDC(dc, sv);
        }
        // Rows partly outside the list must not catch clicks there.
        let a = area;
        self.rects.retain(|(r, h)| !matches!(h, Hot::Net(_) | Hot::NetBtn(_)) || (r.top >= a.top - 1 && r.bottom <= a.bottom + 1) || gfx::intersects(r, &a));
    }

    fn draw_wifi_row(&mut self, dc: HDC, row: &RECT, i: usize, n: &wifi::Network, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let expanded = self.wifi_sel.as_deref() == Some(n.ssid.as_str());
        let head = gfx::rc(row.left, row.top, row.right, row.top + s(LIST_ROW));
        if expanded {
            gfx::round_fill(dc, row, s(4), if t.dark { gfx::rgb(50, 50, 50) } else { gfx::rgb(240, 240, 240) });
        }
        self.hot_fill(dc, &head, Hot::Net(i), t);
        // signal: dim full fan with the strength on top
        let ir = gfx::rcw(head.left + s(6), head.top, s(32), s(LIST_ROW));
        gfx::glyph(dc, self.fonts.icon_lg, g::WIFI, &ir, if t.dark { gfx::rgb(90, 90, 90) } else { gfx::rgb(200, 200, 200) });
        let bars = ['\u{E872}', '\u{E873}', '\u{E874}', g::WIFI][(wifi::bars(n.signal) - 1) as usize];
        gfx::glyph(dc, self.fonts.icon_lg, bars, &ir, t.text);
        if n.secured {
            let lr = gfx::rcw(ir.right - s(12), head.top + s(LIST_ROW) / 2 + s(2), s(12), s(12));
            gfx::round_fill(dc, &lr, s(2), if expanded { if t.dark { gfx::rgb(50, 50, 50) } else { gfx::rgb(240, 240, 240) } } else { pal(t).card });
            gfx::glyph(dc, self.fonts.icon_sm, g::LOCK, &lr, t.text);
        }
        let tx = ir.right + s(10);
        gfx::label(dc, &n.ssid, &gfx::rc(tx, head.top + s(7), head.right - s(8), head.top + s(27)), t.text, if n.connected { self.fonts.bold } else { self.fonts.ui });
        let connecting = self.st.connecting.as_deref().is_some_and(|c| c == n.ssid || n.profile.as_deref() == Some(c));
        let sub = if connecting {
            tr!("Connecting...").to_string()
        } else if n.connected {
            if n.secured { tr!("Connected, secured").into() } else { tr!("Connected, open").into() }
        } else if n.secured {
            tr!("Secured").into()
        } else {
            tr!("Open").into()
        };
        gfx::label(dc, &sub, &gfx::rc(tx, head.top + s(27), head.right - s(8), head.top + s(45)), t.dim, self.fonts.small);
        self.rects.push((head, Hot::Net(i)));
        if !expanded {
            return;
        }
        let mut y = head.bottom;
        if needs_password(n) {
            // the EDIT child sits here; draw its frame
            let er = self.edit_rect_at(row, head.bottom);
            gfx::round_fill(dc, &gfx::inflate(&er, s(6), s(5)), s(4), t.input);
            gfx::round_frame(dc, &gfx::inflate(&er, s(6), s(5)), s(4), if unsafe { GetFocus() } == self.edit && self.edit != 0 { p.on } else { p.tile_border });
            y += s(40);
        }
        if let Some(e) = self.st.wifi_error.clone() {
            gfx::label(dc, &e, &gfx::rc(tx, y, row.right - s(8), y + s(20)), t.danger, self.fonts.small);
            y += s(20);
        }
        let label = if n.connected {
            tr!("Disconnect")
        } else {
            tr!("Connect")
        };
        let bw = s(120);
        let br = gfx::rcw(row.right - s(8) - bw, y + s(6), bw, s(32));
        let primary = !n.connected;
        let hot = self.hot == Hot::NetBtn(i);
        if primary {
            gfx::round_fill(dc, &br, s(4), if hot { p.on_hover } else { p.on });
            gfx::text(dc, label, &br, p.on_text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        } else {
            gfx::round_fill(dc, &br, s(4), if hot { p.tile_hover } else { p.button });
            gfx::round_frame(dc, &br, s(4), p.tile_border);
            gfx::text(dc, label, &br, t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
        }
        self.rects.push((br, Hot::NetBtn(i)));
    }

    fn edit_rect_at(&self, row: &RECT, top: i32) -> RECT {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let x = row.left + s(6) + s(32) + s(10);
        gfx::rc(x + s(6), top + s(9), row.right - s(14), top + s(9) + s(22))
    }

    /// Where the password field goes, in client coordinates (None: no field now).
    fn edit_rect(&self) -> Option<RECT> {
        if self.page != Page::Wifi || self.anim.is_some() || self.wifi_message().is_some() {
            return None;
        }
        let sel = self.wifi_sel.as_deref()?;
        let card = self.card_rect();
        let area = self.list_area(&card);
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let mut y = area.top - self.scroll.pos;
        for n in &self.st.wifi.networks {
            let h = self.wifi_row_h(n);
            if n.ssid == sel {
                if !needs_password(n) {
                    return None;
                }
                let row = gfx::rc(area.left + s(8), y, area.right - s(12), y + h);
                let r = self.edit_rect_at(&row, y + s(LIST_ROW));
                return Some(r);
            }
            y += h;
        }
        None
    }

    /// Create, move, show or destroy the password field to match the page.
    fn update_edit(&mut self) {
        match self.edit_rect() {
            Some(r) => {
                if self.edit == 0 {
                    self.create_edit();
                }
                if self.edit != 0 {
                    let card = self.card_rect();
                    let area = self.list_area(&card);
                    let visible = r.top >= area.top && r.bottom <= area.bottom;
                    unsafe {
                        SetWindowPos(self.edit, 0, r.left, r.top, gfx::width(&r), gfx::height(&r), SWP_NOZORDER | SWP_NOACTIVATE);
                        ShowWindow(self.edit, if visible { SW_SHOWNA } else { SW_HIDE });
                    }
                }
            }
            None => {
                if self.edit != 0 {
                    unsafe { DestroyWindow(self.edit) };
                    self.edit = 0;
                }
            }
        }
    }

    fn create_edit(&mut self) {
        const ES_PASSWORD_: u32 = 0x20;
        let h = unsafe {
            CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | ES_AUTOHSCROLL | ES_PASSWORD_ | WS_TABSTOP, 0, 0, 10, 10, self.hwnd, ID_PASSWORD as HMENU, hinst(), std::ptr::null_mut())
        };
        if h == 0 {
            return;
        }
        unsafe {
            SendMessageW(h, WM_SETFONT, self.fonts.ui as usize, 0);
            SendMessageW(h, EM_SETCUEBANNER, 1, wz(tr!("Enter the network security key")).as_ptr() as isize);
            SetWindowSubclass(h, edit_proc, 1, 0);
            crate::gfx::center_edit(h);
        }
        self.edit = h;
    }

    // ---- Bluetooth page

    fn draw_bt(&mut self, dc: HDC, card: &RECT, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let on = self.tile_on(Tile::Bluetooth);
        let avail = self.tile_available(Tile::Bluetooth);
        self.draw_header(dc, card, "Bluetooth", avail.then_some(on), t, p);
        let area = self.list_area(card);
        self.list_rect = area;
        self.draw_footer_link(dc, tr!("More Bluetooth settings"), t);
        let msg = if !avail {
            Some(tr!("No Bluetooth radio was found."))
        } else if !on {
            Some(tr!("Bluetooth is turned off."))
        } else if self.st.bt_devices.is_empty() {
            Some(if self.st.loaded { tr!("No paired devices.") } else { tr!("Looking for devices...") })
        } else {
            None
        };
        if let Some(m) = msg {
            self.scroll.set(0, gfx::height(&area));
            self.draw_message(dc, &area, m, None, t);
            return;
        }
        let devs = self.st.bt_devices.clone();
        // a note row at the end: connecting happens in Settings
        let total = devs.len() as i32 * s(LIST_ROW) + s(40);
        self.scroll.set(total, gfx::height(&area));
        unsafe {
            let sv = SaveDC(dc);
            IntersectClipRect(dc, area.left, area.top, area.right, area.bottom);
            let mut y = area.top - self.scroll.pos;
            for (i, d) in devs.iter().enumerate() {
                let row = gfx::rc(area.left + s(8), y, area.right - s(12), y + s(LIST_ROW));
                self.hot_fill(dc, &row, Hot::Dev(i), t);
                let ir = gfx::rcw(row.left + s(6), row.top, s(32), s(LIST_ROW));
                gfx::glyph(dc, self.fonts.icon_lg, bluetooth::glyph(d.major), &ir, t.text);
                let tx = ir.right + s(10);
                gfx::label(dc, &d.name, &gfx::rc(tx, row.top + s(7), row.right - s(8), row.top + s(27)), t.text, if d.connected { self.fonts.bold } else { self.fonts.ui });
                gfx::label(dc, if d.connected { tr!("Connected") } else { tr!("Paired") }, &gfx::rc(tx, row.top + s(27), row.right - s(8), row.top + s(45)), t.dim, self.fonts.small);
                if row.top >= area.top - 1 && row.bottom <= area.bottom + 1 {
                    self.rects.push((row, Hot::Dev(i)));
                }
                y += s(LIST_ROW);
            }
            gfx::text(dc, tr!("Connect or pair devices in Settings."), &gfx::rc(area.left + s(PAD), y + s(8), area.right - s(PAD), y + s(36)), t.dim, self.fonts.small, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
            let track = gfx::rc(area.right - s(8), area.top, area.right - s(2), area.bottom);
            self.scroll.draw(dc, &track, t, self.dpi);
            RestoreDC(dc, sv);
        }
    }

    // ---- Project page

    fn draw_project(&mut self, dc: HDC, card: &RECT, t: &Theme, p: &Pal) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        self.draw_header(dc, card, tr!("Project"), None, t, p);
        let area = self.list_area(card);
        self.list_rect = area;
        let cur = self.st.projection;
        for (i, pr) in Projection::ALL.iter().enumerate() {
            let row = gfx::rc(area.left + s(8), area.top + i as i32 * s(LIST_ROW), area.right - s(8), area.top + (i as i32 + 1) * s(LIST_ROW));
            self.hot_fill(dc, &row, Hot::Proj(i), t);
            if self.project_sel == Some(i) { gfx::round_frame(dc, &gfx::inflate(&row, -s(2), -s(2)), s(8), t.accent); }
            if cur == Some(*pr) {
                gfx::round_fill(dc, &gfx::rcw(row.left, row.top + s(16), s(3), s(20)), s(2), p.on);
            }
            let gl = match pr {
                Projection::PcOnly => '\u{E7F4}',
                Projection::Duplicate => '\u{EBC6}',
                Projection::Extend => '\u{E7FB}',
                Projection::SecondOnly => '\u{E7F4}',
            };
            gfx::glyph(dc, self.fonts.icon_lg, gl, &gfx::rcw(row.left + s(8), row.top, s(32), s(LIST_ROW)), t.text);
            gfx::label(dc, pr.label(), &gfx::rc(row.left + s(52), row.top, row.right - s(40), row.bottom), t.text, if cur == Some(*pr) { self.fonts.bold } else { self.fonts.ui });
            if cur == Some(*pr) {
                gfx::glyph(dc, self.fonts.icon_sm, g::CHECK, &gfx::rcw(row.right - s(36), row.top, s(28), s(LIST_ROW)), p.on);
            }
            self.rects.push((row, Hot::Proj(i)));
        }
        let f = self.footer_rect();
        let _ = f;
        self.draw_footer_link(dc, tr!("Display settings"), t);
    }

    // -------------------------------------------------------------- input
    fn hit(&self, x: i32, y: i32) -> Hot {
        if self.anim.is_some() {
            return Hot::None;
        }
        self.rects.iter().rev().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| *h).unwrap_or(Hot::None)
    }

    fn go(&mut self, page: Page) {
        if page == self.page {
            return;
        }
        let dir = if page == self.entry.home() { -1 } else { 1 };
        self.page = page;
        self.scroll = Default::default();
        self.wifi_sel = None;
        self.hot = Hot::None;
        self.anim = crate::util::animations().then(|| (Instant::now(), dir));
        if page == Page::Wifi {
            worker::send(Req::WifiScan);
            worker::send(Req::Refresh { slow: false });
        }
        if self.anim.is_some() { unsafe { SetTimer(self.hwnd, T_ANIM, 15, std::ptr::null()) }; }
        self.relayout();
        if self.anim.is_none() {
            self.update_edit();
            if self.edit != 0 { unsafe { SetFocus(self.edit) }; }
        }
    }

    fn launch_and_close(&self, uri: &str) {
        shell_exec(0, uri, "", None, None);
        unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
    }

    fn set_pending(&mut self, t: Tile, v: bool) {
        self.pending.retain(|(x, _, _)| *x != t);
        self.pending.push((t, v, Instant::now()));
    }

    fn click_tile(&mut self, t: Tile) {
        let on = self.tile_on(t);
        match t {
            Tile::Wifi => {
                if !self.tile_available(t) {
                    return self.launch_and_close(t.settings_uri());
                }
                self.set_pending(t, !on);
                worker::send(Req::WifiRadio(!on));
            }
            Tile::Bluetooth => {
                if !self.tile_available(t) {
                    return self.launch_and_close(t.settings_uri());
                }
                self.set_pending(t, !on);
                worker::send(Req::BtRadio(!on));
            }
            Tile::Airplane => {
                self.set_pending(t, !on);
                worker::send(Req::Airplane(!on));
            }
            Tile::NightLight if self.st.night.is_some() => {
                self.set_pending(t, !on);
                worker::send(Req::NightLight(!on));
            }
            Tile::EnergySaver => {
                self.set_pending(t, !on);
                worker::send(Req::EnergySaver(!on));
            }
            Tile::Hotspot if self.st.hotspot.is_some() => {
                self.set_pending(t, !on);
                worker::send(Req::Hotspot(!on));
            }
            Tile::Project => self.go(Page::Project),
            Tile::LiveCaptions => {
                let exe = expand_env("%WINDIR%\\System32\\LiveCaptions.exe");
                if path_exists(&exe) {
                    shell_exec(0, &exe, "", None, None);
                    unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
                } else {
                    self.launch_and_close(t.settings_uri());
                }
            }
            // Energy saver has no public switch: its Settings page is one click away.
            _ => self.launch_and_close(t.settings_uri()),
        }
    }

    fn click(&mut self, h: Hot) {
        match h {
            Hot::Tile(t) => self.click_tile(t),
            Hot::TileMore(Tile::Wifi) => self.go(Page::Wifi),
            Hot::TileMore(Tile::Bluetooth) => self.go(Page::Bluetooth),
            Hot::TileMore(t) => self.launch_and_close(t.settings_uri()),
            Hot::Settings => {
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
                crate::cpanel::open(None);
            }
            Hot::Plan(i) => {
                if let Some(plan) = self.st.plans.get(i).cloned() {
                    self.st.plans.iter_mut().for_each(|x| x.active = x.id == plan.id);
                    worker::send(Req::PowerPlan(plan.id));
                }
            }
            Hot::Prev => worker::send(Req::MediaCmd(MediaCmd::Prev)),
            Hot::PlayPause => {
                if let Some(m) = self.st.media.as_mut() {
                    m.playing = !m.playing;
                }
                worker::send(Req::MediaCmd(MediaCmd::PlayPause));
            }
            Hot::Next => worker::send(Req::MediaCmd(MediaCmd::Next)),
            Hot::Back => self.go(self.entry.home()),
            Hot::Switch => match self.page {
                Page::Wifi => self.click_tile(Tile::Wifi),
                Page::Bluetooth => self.click_tile(Tile::Bluetooth),
                _ => {}
            },
            Hot::Net(i) => {
                let ssid = self.st.wifi.networks.get(i).map(|n| n.ssid.clone());
                self.wifi_sel = if self.wifi_sel == ssid { None } else { ssid };
                worker::clear_wifi_error();
                self.st.wifi_error = None;
                self.update_edit();
                if self.edit != 0 {
                    unsafe { SetFocus(self.edit) };
                }
            }
            Hot::NetBtn(i) => self.net_action(i),
            Hot::More if self.page == Page::Battery => {
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
                crate::cpanel::open(Some("power"));
            }
            Hot::More => {
                let uri = match self.page {
                    Page::Net => "ms-settings:network-status",
                    Page::Wifi => "ms-settings:network-wifi",
                    Page::Bluetooth => "ms-settings:bluetooth",
                    _ => "ms-settings:display",
                };
                self.launch_and_close(uri);
            }
            Hot::Dev(_) => self.launch_and_close("ms-settings:bluetooth"),
            Hot::Proj(i) => {
                system::set_projection(Projection::ALL[i]);
                unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
            }
            Hot::Location => self.launch_and_close("ms-settings:privacy-location"),
            Hot::Bright | Hot::None => {}
        }
        invalidate(self.hwnd);
    }

    /// Connect / disconnect button of an expanded Wi-Fi row.
    fn net_action(&mut self, i: usize) {
        let Some(n) = self.st.wifi.networks.get(i).cloned() else { return };
        if n.connected {
            worker::send(Req::WifiDisconnect);
        } else if let Some(p) = n.profile.clone() {
            worker::send(Req::WifiConnect(p));
        } else if needs_password(&n) {
            let key = if self.edit != 0 { get_text(self.edit) } else { String::new() };
            if key.chars().count() < 8 {
                worker::set_wifi_error(tr!("The security key must have at least 8 characters"));
                if self.edit != 0 {
                    unsafe { SetFocus(self.edit) };
                }
                return;
            }
            worker::send(Req::WifiConnectNew { ssid: n.ssid.clone(), key: Some(key), auth: n.auth });
        } else if !n.secured && n.auth == 1 {
            worker::send(Req::WifiConnectNew { ssid: n.ssid.clone(), key: None, auth: 1 });
        } else {
            // An organization's sign-in is asked for in the Wi-Fi page.
            self.launch_and_close("ms-settings:network-wifi");
        }
    }

    fn drag_to(&mut self, x: i32) {
        let r = self.drag_rect;
        let v = slider_value(x, r.left, r.right);
        let pct = (v * 100.0).round() as u32;
        if self.bright_local != Some(pct) {
            self.bright_local = Some(pct);
            worker::send(Req::Brightness(pct));
        }
        invalidate(self.hwnd);
    }

    fn on_state(&mut self) {
        self.st = worker::state();
        self.apply_test_overrides();
        // Drop optimistic values the worker has caught up with.
        let st = self.st.clone();
        self.pending.retain(|(t, v, at)| {
            let actual = match t {
                Tile::Wifi => st.wifi.radio_on.or(st.wifi_radio) == Some(*v),
                Tile::Bluetooth => st.bt_radio == Some(*v),
                Tile::Airplane => st.airplane == Some(*v),
                Tile::NightLight => st.night == Some(*v),
                Tile::Hotspot => st.hotspot == Some(*v),
                _ => true,
            };
            !actual && at.elapsed().as_secs() < 5
        });
        if !self.drag {
            self.bright_local = None;
        }
        if let Some(sel) = &self.wifi_sel {
            if !self.st.wifi.networks.iter().any(|n| &n.ssid == sel) {
                self.wifi_sel = None;
            }
        }
        self.relayout();
    }

    fn log_summary(&self) {
        let s = &self.st;
        debug!(
            "quick: loaded={} wifi present={} radio={:?}/{:?} hw_off={} networks={} connected={} error={} | bt radio={:?} devices={} connected={} | airplane com={:?} reg={:?} | hotspot={:?} night={:?} saver={} projection={:?} brightness={:?} | media={} playing={} thumb={} | volume={:?}",
            s.loaded,
            s.wifi.present,
            s.wifi.radio_on,
            s.wifi_radio,
            s.wifi.hw_off,
            s.wifi.networks.len(),
            s.wifi.connected().is_some(),
            s.wifi.error,
            s.bt_radio,
            s.bt_devices.len(),
            s.bt_devices.iter().filter(|d| d.connected).count(),
            s.airplane,
            radios::airplane_registry(),
            s.hotspot,
            s.night,
            s.saver,
            s.projection,
            s.brightness,
            s.media.as_ref().map(|m| media::friendly_app_name(&m.app_id)).unwrap_or_default(),
            s.media.as_ref().is_some_and(|m| m.playing),
            s.media.as_ref().is_some_and(|m| m.thumb.is_some()),
            taskbar::with(|s| s.vol).flatten(),
        );
    }

    /// --shell-test commands (wparam): 0 main page, 1 Wi-Fi, 2 Bluetooth,
    /// 3 Project, 10 + n the panel of icon n, 20 + k expand Wi-Fi row k, 30 log the
    /// state, 31 refresh now, 40 close, 50 + k hover tile k of the page,
    /// 60 add fake Wi-Fi rows (password field), 61 hide the media card,
    fn test_command(&mut self, c: usize) {
        match c {
            0 => self.go(self.entry.home()),
            1 => self.go(Page::Wifi),
            2 => self.go(Page::Bluetooth),
            3 => self.go(Page::Project),
            10..=13 => {
                self.entry = [Entry::Quick, Entry::Network, Entry::Volume, Entry::Battery][c - 10];
                self.go(self.entry.home());
            }
            20..=29 => {
                self.wifi_sel = self.st.wifi.networks.get(c - 20).map(|n| n.ssid.clone());
                self.update_edit();
            }
            30 => self.log_summary(),
            31 => worker::send(Req::Refresh { slow: true }),
            40 => unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            50..=59 => {
                let tiles = self.tiles();
                let k = c - 50;
                self.hot = tiles.get(k).map(|&t| Hot::Tile(t)).unwrap_or(Hot::None);
            }
            // Fake rows (display only, replaced by the next refresh): a secured
            // network without a saved profile, an open one and an enterprise one.
            60 => {
                self.test_fake_wifi = true;
                self.apply_test_overrides();
                self.wifi_sel = Some("Example-Guest".into());
                self.update_edit();
            }
            61 => {
                self.test_no_media = true;
                self.apply_test_overrides();
                self.relayout();
            }
            _ => {}
        }
        if self.anim.is_some() && c != 30 {
            // Screenshots should not catch a half-slid page.
            self.anim = None;
            self.update_edit();
        }
        invalidate(self.hwnd);
    }

    /// --shell-test display overrides that survive the worker's refreshes.
    fn apply_test_overrides(&mut self) {
        if self.test_fake_wifi {
            let fake = |ssid: &str, signal, secured, auth| wifi::Network { ssid: ssid.into(), signal, secured, connected: false, profile: None, auth, connectable: true };
            self.st.wifi.networks.retain(|n| !n.ssid.starts_with("Example-"));
            self.st.wifi.networks.insert(0, fake("Example-Guest", 80, true, 7));
            self.st.wifi.networks.push(fake("Example-Open", 30, false, 1));
            self.st.wifi.networks.push(fake("Example-Corp", 10, true, 6));
        }
        if self.test_no_media {
            self.st.media = None;
        }
    }

    fn should_stay(&self, other: HWND) -> bool {
        if other == 0 {
            return false;
        }
        if other == self.hwnd || unsafe { GetAncestor(other, GA_ROOTOWNER) } == self.hwnd || unsafe { GetWindow(other, GW_OWNER) } == self.hwnd {
            return true;
        }
        // The mixer panel (another module) may not be owned by us.
        if crate::audio::mixer_open() && window_pid(other) == unsafe { GetCurrentProcessId() } {
            let c = class_name(other);
            return c != taskbar::CLASS_PRIMARY && c != taskbar::CLASS_SECONDARY && c != "BS_TestTrayWnd";
        }
        false
    }
}

fn needs_password(n: &wifi::Network) -> bool {
    !n.connected && n.profile.is_none() && n.secured && wifi::can_create_profile(n.auth)
}

unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match msg {
        WM_KEYDOWN if wp as u32 == VK_RETURN => {
            PostMessageW(GetParent(h), WM_QS_SUBMIT, 0, 0);
            return 0;
        }
        WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
            PostMessageW(GetParent(h), WM_QS_COLLAPSE, 0, 0);
            return 0;
        }
        WM_CHAR if wp == 13 || wp == 27 => return 0,
        WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(GetParent(h), std::ptr::null(), 0);
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(h, edit_proc, 1);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            if let Some((_, b)) = self.thumb.take() {
                DeleteObject(b);
            }
            if self.edit_brush != 0 {
                DeleteObject(self.edit_brush);
            }
        }
    }
}

impl Wnd for Panel {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                self.hwnd = hwnd;
                self.apply_region();
                if let Some(p) = place_of(self.entry) {
                    self.cards.iter().for_each(|c| c.open(p, hwnd));
                }
                None
            }
            panels::WM_APP_PANEL => {
                if self.cards.iter_mut().fold(false, |a, c| c.news(wp) | a) {
                    if wp == 0 && !self.cards.iter().any(|c| c.busy()) {
                        self.relayout();
                    }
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
                    self.draw(dc, &r);
                    self.bb.present(wdc, &ps.rcPaint);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_ACTIVATE => {
                if loword(wp) == 0 && !self.keep_open && !self.should_stay(lp as HWND) {
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                }
                None
            }
            WM_MOUSEACTIVATE => Some(MA_ACTIVATE),
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let (x, y) = (x_of(lp), y_of(lp));
                if self.drag {
                    self.drag_to(x);
                    return Some(0);
                }
                let on = self.card_down.or_else(|| self.plugin_card_at(x, y));
                for (i, c) in self.cards.iter_mut().enumerate() {
                    if on == Some(i) {
                        if c.mouse(x, y, &mut self.card_apps) {
                            invalidate(hwnd);
                        }
                    } else {
                        c.leave();
                    }
                }
                let h = self.hit(x, y);
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if !self.drag && self.card_down.is_none() {
                    self.cards.iter_mut().for_each(|c| c.leave());
                    self.hot = Hot::None;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = (x_of(lp), y_of(lp));
                if let Some(i) = self.plugin_card_at(x, y) {
                    if self.cards[i].down(x, y, msg == WM_LBUTTONDBLCLK, &mut self.card_apps) {
                        self.card_down = Some(i);
                        unsafe { SetCapture(hwnd) };
                    }
                    invalidate(hwnd);
                    return Some(0);
                }
                let h = self.hit(x, y);
                self.pressed = h;
                if h == Hot::Bright {
                    let card = self.card_rect();
                    let row_y = self.rects.iter().find(|(_, hh)| *hh == h).map(|(r, _)| r.top).unwrap_or(0);
                    self.drag_rect = self.slider_track(&card, row_y);
                    self.drag = true;
                    unsafe { SetCapture(hwnd) };
                    self.drag_to(x);
                }
                if self.edit != 0 && !matches!(h, Hot::NetBtn(_)) {
                    unsafe { SetFocus(hwnd) };
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if let Some(i) = self.card_down.take() {
                    let act = self.cards[i].up(x_of(lp), y_of(lp), &mut self.card_apps);
                    unsafe { ReleaseCapture() };
                    if let Act::Menu(mut ask) = act {
                        let items = std::mem::take(&mut ask.menu);
                        let mut p = POINT { x: ask.at.left, y: ask.at.bottom + self.s(2) };
                        unsafe { ClientToScreen(hwnd, &mut p) };
                        let keep = std::mem::replace(&mut self.keep_open, true);
                        let id = crate::popmenu::track(hwnd, p.x, p.y, items, &mut |_| vec![], false);
                        self.keep_open = keep;
                        if let Some(c) = self.cards.get_mut(i) {
                            c.chosen(&ask, id);
                        }
                    }
                    self.relayout();
                    return Some(0);
                }
                if std::mem::take(&mut self.drag) {
                    unsafe { ReleaseCapture() };
                    invalidate(hwnd);
                    return Some(0);
                }
                let h = self.hit(x_of(lp), y_of(lp));
                let pressed = std::mem::replace(&mut self.pressed, Hot::None);
                if h == pressed && h != Hot::None {
                    self.click(h);
                }
                Some(0)
            }
            WM_RBUTTONUP => {
                // Right-click a tile: its Settings page.
                if let Hot::Tile(t) | Hot::TileMore(t) = self.hit(x_of(lp), y_of(lp)) {
                    let m = Menu::new();
                    m.item(1, tr!("Go to Settings"));
                    let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                    unsafe { ClientToScreen(hwnd, &mut p) };
                    if m.show(hwnd, p.x, p.y) == 1 {
                        self.launch_and_close(t.settings_uri());
                    }
                }
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd {
                    self.card_down = None;
                    self.cards.iter_mut().for_each(|c| c.leave());
                    self.drag = false;
                }
                None
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                if let Some(i) = self.plugin_card_at(p.x, p.y) {
                    self.cards[i].wheel(p.x, p.y, d, &mut self.card_apps);
                    invalidate(hwnd);
                    return Some(0);
                }
                match self.page {
                    Page::Main | Page::Net | Page::Volume | Page::Battery => {
                        if matches!(self.hit(p.x, p.y), Hot::Bright) {
                            if let Some(b) = self.bright_local.or(self.st.brightness) {
                                let v = (b as i32 + 5 * d.signum()).clamp(0, 100) as u32;
                                self.bright_local = Some(v);
                                worker::send(Req::Brightness(v));
                            }
                        }
                    }
                    _ => {
                        if self.scroll.by(-d * self.s(60) / 120) {
                            self.update_edit();
                        }
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_KEYDOWN => {
                match wp as u32 {
                    VK_UP | VK_DOWN if self.page == Page::Project => {
                        let i = self.project_sel.or_else(|| self.st.projection.and_then(|p| Projection::ALL.iter().position(|x| *x == p))).unwrap_or(0);
                        self.project_sel = Some((i + if wp as u32 == VK_DOWN { 1 } else { 3 }) % 4);
                    }
                    VK_RETURN | VK_SPACE if self.page == Page::Project => {
                        if let Some(i) = self.project_sel { self.click(Hot::Proj(i)); }
                    }
                    VK_ESCAPE => {
                        if self.project_sel.take().is_some() {
                            unsafe { KillTimer(hwnd, T_PROJECT); PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                            return Some(0);
                        }
                        if self.page != self.entry.home() {
                            self.go(self.entry.home());
                        } else {
                            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                        }
                    }
                    VK_LEFT | VK_BACK if self.page != self.entry.home() => self.go(self.entry.home()),
                    _ => {}
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_TIMER => {
                match wp {
                    T_REFRESH => {
                        self.ticks += 1;
                        if self.ticks % 5 == 0 {
                            worker::send(Req::Refresh { slow: false });
                        } else {
                            worker::send(Req::Media);
                        }
                        if self.page == Page::Wifi && self.ticks % 10 == 0 {
                            worker::send(Req::WifiScan);
                        }
                        // volume / battery may have changed outside
                        invalidate(hwnd);
                    }
                    T_ANIM => {
                        if !crate::util::animations() || self.anim.is_some_and(|(t0, _)| t0.elapsed().as_millis() as f32 >= ANIM_MS) {
                            self.anim = None;
                            unsafe { KillTimer(hwnd, T_ANIM) };
                            self.update_edit();
                            if self.edit != 0 {
                                unsafe { SetFocus(self.edit) };
                            }
                        }
                        invalidate(hwnd);
                    }
                    T_FG => {
                        if !self.keep_open {
                            let fg = unsafe { GetForegroundWindow() };
                            if fg != 0 && !self.should_stay(fg) {
                                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                            }
                        }
                    }
                    T_PROJECT => {
                        if unsafe { GetAsyncKeyState(VK_LWIN as i32) >= 0 && GetAsyncKeyState(VK_RWIN as i32) >= 0 } {
                            unsafe { KillTimer(hwnd, T_PROJECT) };
                            if let Some(i) = self.project_sel.take() { self.click(Hot::Proj(i)); }
                        }
                    }
                    _ => {}
                }
                Some(0)
            }
            crate::slide::WM_PICTURE => {
                self.draw(wp as HDC, &client_rect(hwnd));
                Some(0)
            }
            crate::slide::WM_ARRIVED => {
                crate::slide::arrived(hwnd);
                Some(0)
            }
            WM_QS_UPDATE => {
                self.on_state();
                Some(0)
            }
            WM_PROJECT_KEY => {
                if self.page != Page::Project {
                    self.go(Page::Project);
                }
                match self.project_sel {
                    // the first press only shows what is in use: letting Win go then changes nothing
                    None => self.project_sel = system::projection().and_then(|p| Projection::ALL.iter().position(|x| *x == p)).or(Some(0)),
                    Some(i) => {
                        self.project_sel = Some((i + 1) % 4);
                        unsafe { SetTimer(hwnd, T_PROJECT, 30, std::ptr::null()) };
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_QS_SUBMIT => {
                if let Some(i) = self.wifi_sel.as_ref().and_then(|s| self.st.wifi.networks.iter().position(|n| &n.ssid == s)) {
                    self.net_action(i);
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_QS_COLLAPSE => {
                self.wifi_sel = None;
                self.update_edit();
                unsafe { SetFocus(hwnd) };
                invalidate(hwnd);
                Some(0)
            }
            m if m == WM_QS_TEST && app::test_mode() => {
                self.test_command(wp);
                Some(0)
            }
            WM_CTLCOLOREDIT => {
                let t = gfx::theme();
                if self.edit_brush == 0 {
                    self.edit_brush = unsafe { CreateSolidBrush(t.input) };
                }
                unsafe {
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                }
                Some(self.edit_brush)
            }
            crate::app::WM_APP_CONFIG => {
                if self.edit_brush != 0 {
                    unsafe { DeleteObject(self.edit_brush) };
                    self.edit_brush = 0;
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_CLOSE => {
                unsafe {
                    KillTimer(hwnd, T_REFRESH);
                    KillTimer(hwnd, T_ANIM);
                    KillTimer(hwnd, T_FG);
                    KillTimer(hwnd, T_PROJECT);
                }
                self.cards.iter().for_each(|c| panels::close(&c.key, hwnd));
                match crate::audio::mixer_hwnd() {
                    // (it goes with this window, its owner)
                    m if m != 0 => crate::slide::close(m),
                    _ if self.entry != Entry::Volume => crate::slide::close(hwnd),
                    _ => {}
                }
                if PANEL.with(|p| p.get()) == hwnd {
                    PANEL.with(|p| p.set(0));
                    worker::set_notify(0);
                    CLOSED_AT.with(|c| c.set(Some(Instant::now())));
                }
                taskbar::repaint_all();
                unsafe { DestroyWindow(hwnd) };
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
    fn tiles_per_panel() {
        assert_eq!(tile_slot(2), (0, 2));
        assert_eq!(tile_slot(3), (1, 0));
        assert_eq!(grid_height(3), TILE_H + LABEL_H);
        assert_eq!(grid_height(4), 2 * (TILE_H + LABEL_H) + ROW_GAP);
        // a tile is in one panel only
        for t in NET_TILES {
            assert!(!tile_list(false).contains(&t));
        }
        for t in POWER_TILES {
            assert!(tile_list(false).contains(&t) && !tile_list(true).contains(&t));
        }
    }

    #[test]
    fn panel_geometry() {
        // three tiles and the gaps fit inside the card
        assert!(PAD + 3 * TILE_W + 2 * COL_GAP <= W);
        assert_eq!(main_height(5, true) - main_height(5, false), SLIDER_ROW);
        assert_eq!(window_height(false, 300), 300);
        assert_eq!(window_height(true, 300), 300 + MEDIA_H + GAP);
        assert!(SPLIT_W < TILE_W);
    }

    #[test]
    fn sliders() {
        assert_eq!(slider_value(10, 10, 110), 0.0);
        assert_eq!(slider_value(60, 10, 110), 0.5);
        assert_eq!(slider_value(500, 10, 110), 1.0);
        assert_eq!(slider_value(-5, 10, 110), 0.0);
        assert_eq!(slider_value(10, 10, 10), 0.0);
    }
}
