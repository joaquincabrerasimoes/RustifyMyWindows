//! Rusty Explorer Control Panel: a replacement for the Explorer-hosted Control
//! Panel views. Category home, category pages with tasks, "All items" with every
//! item of the real namespace (third-party included), search, and native pages
//! for the views Windows hosts inside Explorer: Programs and Features, System,
//! Network and Sharing Center, Devices and Printers and Power Options.
//!
//! Entry points: `open(page)` and `route_arg` (explorer-style arguments such as
//! "shell:::{26EE0668-...}" or "::{7b81be6a-...}").
mod apps;
mod guide;
mod catalog;
mod engine;
pub mod host;
mod iconpage;
mod native;

pub(crate) fn guide_wallpaper(w: usize, h: usize) -> Vec<u8> { native::personalization::wallpaper_for_guide(w, h) }
pub use native::keep_aliases_off;
pub use native::{elevated as settings_do, run_elevated};
pub use native::behavior::{app_name as sender_name, focus_until};
pub use native::devices::{choices as autoplay_choices, reg_keys, AUTOPLAY, CHOSEN as AUTOPLAY_CHOSEN};
pub use native::display::{night_light, set_night_light};
pub use native::personalization::{background_changes, background_credit, pick_files, set_background, IMAGES, PICTURE_TYPES, place_icon, next_background, remove_slideshow_task, start_dark_mode, ICONS_CHANGED};
pub use native::{can_hibernate, pick_folder, set_energy_saver, user_card};
mod own;
mod pages;
mod plugins;
mod store;
mod sysdata;
mod updates;
mod winicons;

pub use catalog::{Action, Page};
pub use sysdata::{power_plans, select_power_plan, Plan};
use catalog::{CpItem, CATEGORIES};
use sysdata::{DevInfo, NetInfo, PowerInfo, Program, SysInfo, Verb};

use crate::app;
use crate::gfx::{self, sc, Fonts, Theme};
use crate::icons;
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::Instant;

pub const CLASS: &str = "BS_ControlPanel";
const WM_ITEMS: u32 = WM_APP + 40;
const WM_PROGS: u32 = WM_APP + 41;
const WM_PROGICONS: u32 = WM_APP + 42;
const WM_SYSINFO: u32 = WM_APP + 43;
const WM_NETINFO: u32 = WM_APP + 44;
const WM_DEVINFO: u32 = WM_APP + 45;
const WM_POWERINFO: u32 = WM_APP + 46;
const WM_NAV: u32 = WM_APP + 47;
const WM_EDITKEY: u32 = WM_APP + 48;
// (49: engine::WM_ENGINE)
const WM_PLUGDONE: u32 = WM_APP + 51;
const WM_UPDATES: u32 = WM_APP + 52;
const WM_DICTATE_LANG: u32 = WM_APP + 53;
const WM_OFFICE_APPS: u32 = WM_APP + 79;
/// Show the settings of the plugin in `SETTINGS_OF`.
const WM_PLUGSETTINGS: u32 = WM_APP + 54;
static SETTINGS_OF: Mutex<Option<String>> = Mutex::new(None);
const ID_SEARCH: usize = 10;
const ID_ADDR: usize = 11;

static WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

// ------------------------------------------------------------------ routing
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Page(Page),
    /// A Control Panel item by "{CLSID}".
    Item(String),
    /// A Control Panel item by canonical name (Microsoft.Sound).
    Named(String),
    /// A classic applet: "mmsys.cpl", "timedate.cpl,,1".
    Applet(String),
}

fn item_route(clsid: &str) -> Route {
    let c = clsid.to_ascii_uppercase();
    match c.as_str() {
        catalog::CLSID_PROGRAMS => Route::Page(Page::Programs),
        catalog::CLSID_SYSTEM => Route::Page(Page::System),
        catalog::CLSID_NETWORK => Route::Page(Page::Network),
        catalog::CLSID_DEVICES => Route::Page(Page::Devices),
        catalog::CLSID_POWER => Route::Page(Page::Power),
        _ => Route::Item(c),
    }
}

/// Route an explorer-style argument to the Control Panel. `is_cp_item` says
/// whether a bare "{CLSID}" is a Control Panel item. None: not ours.
pub fn route_arg_with(arg: &str, is_cp_item: &dyn Fn(&str) -> bool) -> Option<Route> {
    let t = arg.trim().trim_matches('"').trim().replace('/', "\\");
    let l = t.to_ascii_lowercase();
    match l.trim_end_matches('\\') {
        "shell:controlpanelfolder" => return Some(Route::Page(Page::Home)),
        "shell:changeremoveprogramsfolder" => return Some(Route::Page(Page::Programs)),
        "shell:printersfolder" => return Some(Route::Page(Page::Devices)),
        "shell:connectionsfolder" => return Some(Route::Page(Page::Network)),
        _ => {}
    }
    let rest = l.strip_prefix("shell:").unwrap_or(&l);
    if !rest.starts_with("::{") {
        return None;
    }
    let segs: Vec<&str> = rest.split('\\').filter(|s| !s.is_empty()).collect();
    let first = segs[0].trim_start_matches(':').to_ascii_uppercase();
    let clsid_of = |s: &str| s.strip_prefix("::").filter(|c| c.starts_with('{') && c.ends_with('}')).map(|c| c.to_ascii_uppercase());
    if first == catalog::CP_CATEGORY {
        return Some(match segs.get(1) {
            None => Route::Page(Page::Home),
            Some(s) if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) => {
                if let Some(c) = segs.get(2).and_then(|x| clsid_of(x)) {
                    item_route(&c)
                } else {
                    match s.parse::<u8>().unwrap_or(0) {
                        0 | 11 => Route::Page(Page::All),
                        n if n <= 10 => Route::Page(Page::Category(catalog::norm_category(n))),
                        _ => Route::Page(Page::Home),
                    }
                }
            }
            Some(s) => clsid_of(s).map(|c| item_route(&c)).unwrap_or(Route::Page(Page::Home)),
        });
    }
    if first == catalog::CP_ALL {
        return Some(match segs.get(1) {
            None => Route::Page(Page::All),
            Some(s) if *s == "fonts" => Route::Named("Microsoft.Fonts".into()),
            Some(s) => clsid_of(s).map(|c| item_route(&c)).unwrap_or(Route::Page(Page::All)),
        });
    }
    if segs.len() == 1 {
        let r = item_route(&first);
        if matches!(r, Route::Page(_)) || is_cp_item(&first) {
            return Some(r);
        }
    }
    None
}

/// Route an explorer-style argument, checking the registry for other items.
pub fn route_arg(arg: &str) -> Option<Route> {
    route_arg_with(arg, &|c: &str| {
        catalog::reg_key_exists(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\ControlPanel\\NameSpace\\{c}"))
    })
}

/// Route a `--control-panel <page>` value.
pub fn route_page_name(name: &str) -> Route {
    let n = name.trim().trim_matches('"').trim();
    let l = n.to_ascii_lowercase();
    match l.as_str() {
        "" | "home" | "category" | "control" | "control.exe" | "control panel" => return Route::Page(Page::Home),
        "rusty" | "rusty explorer" | "rustify" | "rustify my windows" => return Route::Page(Page::OwnHome),
        "updates" => return Route::Page(own::page(updates::UPDATES)),
        "plugins" => return Route::Page(own::page(own::PLUGINS)),
        "plugin store" | "plugins store" | "store" => return Route::Page(own::page(store::STORE)),
        "changelog" => return Route::Page(own::page(updates::CHANGELOG)),
        "report" | "bug" | "report a bug" => return Route::Page(own::page(updates::REPORT)),
        "folders" | "folder options" | "folderoptions" | "microsoft.folderoptions" => return Route::Page(own::page(own::FOLDER_OPTIONS)),
        "all" | "allitems" | "icons" => return Route::Page(Page::All),
        "programs" | "appwiz" | "appwiz.cpl" | "programsandfeatures" | "microsoft.programsandfeatures" => return Route::Page(Page::Programs),
        "system" | "microsoft.system" => return Route::Page(Page::System),
        "network" | "networkandsharingcenter" | "microsoft.networkandsharingcenter" => return Route::Page(Page::Network),
        "devices" | "printers" | "devicesandprinters" | "microsoft.devicesandprinters" => return Route::Page(Page::Devices),
        "power" | "poweroptions" | "powercfg.cpl" | "microsoft.poweroptions" => return Route::Page(Page::Power),
        _ => {}
    }
    if let Some(c) = CATEGORIES.iter().find(|c| c.name.eq_ignore_ascii_case(n)) {
        return Route::Page(Page::Category(c.id));
    }
    let num = l.strip_prefix("category:").unwrap_or(&l);
    if let Ok(v) = num.parse::<u8>() {
        return Route::Page(match v {
            0 | 11 => Page::All,
            x if x <= 10 => Page::Category(catalog::norm_category(x)),
            _ => Page::Home,
        });
    }
    if l.starts_with("microsoft.") {
        return Route::Named(n.to_string());
    }
    if l.ends_with(".cpl") || l.contains(".cpl,") {
        return Route::Applet(n.to_string());
    }
    route_arg(n).unwrap_or(Route::Page(Page::Home))
}

/// Wired adapters for the network panel: name, status line, connected.
pub fn wired() -> Vec<(String, String, bool)> {
    let info = sysdata::net_info();
    let mut v: Vec<_> = info
        .adapters
        .iter()
        .filter(|a| a.kind == "Ethernet")
        .map(|a| {
            let access = info.networks.iter().find(|n| n.adapters.contains(&a.name)).map(|n| n.access.clone()).filter(|s| !s.is_empty());
            let status = match (a.up, a.ipv4.first()) {
                (false, _) => tr!("Not connected").to_string(),
                (true, Some(ip)) => format!("{}, {ip}", access.unwrap_or_else(|| tr!("Connected").into())),
                (true, None) => access.unwrap_or_else(|| tr!("Connected").into()),
            };
            (a.name.clone(), status, a.up)
        })
        .collect();
    v.sort_by_key(|a| !a.2);
    v
}

/// Open the Control Panel (optionally at a page, see `route_page_name`).
pub fn open(page: Option<&str>) {
    open_route(route_page_name(page.unwrap_or("")));
}

/// Open what a command that starts Windows' Control Panel asks for: "control folders",
/// "control /name Microsoft.Sound", "control".
pub fn open_command(cmd: &str) {
    let l = cmd.to_ascii_lowercase();
    if l.contains("options_rundll") {
        return open_own(own::FOLDER_OPTIONS);
    }
    let args = split_command(cmd).1;
    let a = args.trim();
    if a.eq_ignore_ascii_case("folders") {
        return open_own(own::FOLDER_OPTIONS);
    }
    match a.get(..5).filter(|s| s.eq_ignore_ascii_case("/name")) {
        Some(_) => open(a[5..].split_whitespace().next()),
        None => open(None),
    }
}

/// The pages of Windows' settings, for the Command Palette: name and key.
pub fn setting_pages() -> Vec<(String, String)> {
    engine::catalogue().pages.iter().map(|p| (engine::page_title(p.key), p.key.to_string())).filter(|p| !p.0.is_empty()).collect()
}
/// Our own settings with these words: what it is called and the name of its page, both in English.
pub fn own_settings(query: &str) -> Vec<(&'static str, &'static str)> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    own::matches(&words).into_iter().map(|(text, _, i)| (text, own::areas()[i].name)).collect()
}

/// Open Rusty Explorer's own settings, at the page with this name if there is one.
pub fn open_own(name: &str) {
    open_window(own::page(name));
}

/// Open the page with this key of settings.txt, or of one of ours.
pub fn open_page(key: &str) {
    open_window(Page::Set(key.to_string()));
}
pub use native::{has_speech, language_page};

/// Open the page Plugins with the settings of one in front.
pub fn open_plugin_settings(id: &str) {
    *SETTINGS_OF.lock().unwrap_or_else(|e| e.into_inner()) = Some(id.to_string());
    open_own(own::PLUGINS);
}

pub use native::name_drive;

/// Open what an address bar says when it is one of ours: `Control Panel\...` or `ms-settings:...`.
pub fn open_address(text: &str) -> bool {
    let t = text.trim().trim_matches('"');
    if !t.get(..13).is_some_and(|s| s.eq_ignore_ascii_case("Control Panel")) && !t.get(..12).is_some_and(|s| s.eq_ignore_ascii_case("ms-settings:")) {
        return false;
    }
    match Cp::new(Page::Home).page_at(t) {
        Some(p) => open_window(p),
        None => return false,
    }
    true
}

/// Open the page of an `ms-settings:` address. False when there is none.
pub fn open_uri(uri: &str) -> bool {
    match engine::page_of_uri(uri) {
        Some("") => open_window(Page::SetHome),
        Some(k) => open_window(Page::Set(k.to_string())),
        None => match engine::cat_of_uri(uri) {
            Some(c) => open_window(Page::SetCat(c)),
            None => return false,
        },
    }
    true
}

/// `--settings-shot <folder> <page keys, comma separated | all>`: pictures of the
/// Settings pages with this PC's values (development).
pub fn screenshots(dir: &str, keys: &str) {
    let all: Vec<&str> = if keys == "all" { engine::catalogue().pages.iter().map(|p| p.key).collect() } else { keys.split(',').collect() };
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Cp>(CLASS, CS_DBLCLKS, IDC_ARROW));
    let (w, h) = (1100, 2400);
    for k in all {
        let nth = |p: &str| k.strip_prefix(p).and_then(|n| n.parse().ok());
        let page = match k {
            "home" => Page::Home,
            "all-items" => Page::All,
            "own" => Page::OwnHome,
            "settings" => Page::SetHome,
            "programs" => Page::Programs,
            "system" => Page::System,
            "network" => Page::Network,
            "devices" => Page::Devices,
            "power" => Page::Power,
            _ if k.starts_with("search:") => Page::Home,
            _ if k.starts_with("store:") => own::page(store::STORE),
            _ => nth("cat:").map(Page::SetCat).or(nth("own:").map(Page::Own)).or(nth("cp:").map(|n| Page::Category(n as u8))).unwrap_or_else(|| Page::Set(k.to_string())),
        };
        let mut c = Cp::new(page);
        c.store_tab = nth("store:").unwrap_or(0);
        store::mark_for_shot();
        c.dpi = 96;
        c.fonts = Fonts::new(96);
        c.r_side = gfx::rc(0, 52, 250, h);
        c.r_top = gfx::rc(0, 0, w, 52);
        c.r_content = gfx::rc(250, 52, w, h);
        c.r_track = gfx::rc(w - 12, 52, w, h);
        c.r_search = gfx::rc(w - 334, 10, w - 14, 42);
        load_icons();
        c.items = catalog::enumerate();
        c.set_opened();
        updates::opened(&c.page);
        store::opened(&c.page);
        match &c.page {
            Page::Programs => {
                c.programs = Some(sysdata::programs());
                c.rebuild_prog_view();
            }
            Page::System => c.sys = Some(sysdata::system_info()),
            Page::Network => c.net = Some(sysdata::net_info()),
            Page::Devices => c.dev = Some(sysdata::dev_info()),
            Page::Power => c.power = Some(sysdata::power_info()),
            _ => {}
        }
        if let Some(q) = k.strip_prefix("search:") {
            c.query = q.into();
            pages::build_index();
        }
        let t0 = Instant::now();
        while t0.elapsed().as_secs() < 8 && !(engine::loaded() && t0.elapsed().as_millis() > 2500) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        // pictures load once they are first drawn
        let file = format!("{dir}\\{}.png", k.replace(['/', ':'], "_"));
        for wait in [700, 0] {
            gfx::draw_to_png(&file, w, h, |dc, rc| c.draw(dc, rc));
            std::thread::sleep(std::time::Duration::from_millis(wait));
        }
    }
    engine::stop();
}

/// Reads what the search needs, so that it is there when the first window opens.
pub fn warm() {
    pages::build_index();
}

/// `--settings-names <file>` (for development): what the rows of our own pages are called, by drawing them.
/// `names.txt` is made of it, for the search.
pub fn collect_names(file: &str) {
    let fonts = Fonts::new(96);
    let mut out = String::new();
    let mut keys: Vec<&str> = engine::catalogue().pages.iter().map(|p| p.key).collect();
    keys.push("Personalization");
    // (no window: a handle that is none)
    let pages: Vec<_> = keys.into_iter().filter_map(|k| Some((k, native::page(k, 1)?))).collect();
    std::thread::sleep(std::time::Duration::from_secs(8));
    for (key, n) in pages {
        let mut all: Vec<String> = vec![];
        {
            unsafe {
                let dc = CreateCompatibleDC(0);
                let mut hots = vec![];
                let mut p = Pen { dc, t: gfx::theme(), f: &fonts, dpi: 96, hots: &mut hots, hover: None, x: 0, w: 800, y: 0, clip: gfx::rc(0, 0, 800, 100_000), reserve: 0, look: 0, names: Some(Default::default()), titled: false, icon_at: None, cards: Default::default(), sliders: Default::default() };
                n.draw(&mut p);
                all.extend(p.names.take().unwrap().into_inner());
                DeleteDC(dc);
            }
        }
        all.sort();
        all.dedup();
        all.iter().for_each(|n| out.push_str(&format!("{key}\t{}\n", n.replace(['\t', '\n', '\r'], " "))));
    }
    let _ = std::fs::write(file, out);
}

/// By a page key of settings.txt ("PCSystemDisplay2").
pub fn open_setting_page(key: &str) -> bool {
    let known = engine::page(key).is_some() || native::title(key).is_some();
    if known {
        open_window(Page::Set(key.to_string()));
    }
    known
}
pub fn open_route(r: Route) {
    match r {
        Route::Page(p) => open_window(p),
        Route::Applet(a) => {
            catalog::run(0, &Action::Run(format!("rundll32.exe shell32.dll,Control_RunDLL {a}")));
        }
        Route::Item(_) | Route::Named(_) => {
            // Find the item in the namespace to know how it opens.
            app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
            std::thread::Builder::new()
                .name("cpanel-item".into())
                .spawn(move || {
                    com_init();
                    let items = catalog::enumerate();
                    let found = items.iter().find(|i| match &r {
                        Route::Item(c) => i.clsid.eq_ignore_ascii_case(c),
                        Route::Named(n) => i.app.eq_ignore_ascii_case(n),
                        _ => false,
                    });
                    match (found.map(|i| i.action.clone()), &r) {
                        (Some(Action::Page(p)), _) => open_window(p),
                        (Some(a), _) => {
                            catalog::run(0, &a);
                        }
                        (None, Route::Item(c)) => {
                            catalog::run(0, &Action::Explorer(format!("::{}\\::{c}", catalog::CP_ALL)));
                        }
                        (None, _) => open_window(Page::Home),
                    }
                    app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
                })
                .ok();
        }
    }
}

fn open_window(page: Page) {
    let existing: Vec<isize> = WINDOWS.lock().unwrap().clone();
    if let Some(&h) = existing.iter().find(|&&h| unsafe { IsWindow(h) } != 0) {
        post_box(h, WM_NAV, 0, page);
        unsafe {
            PostMessageW(h, WM_PLUGSETTINGS, 0, 0);
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
        }
        force_foreground(h);
        return;
    }
    start_window(page, None);
}
/// Open the window again as it was when Rusty Explorer restarted (comeback.rs).
pub fn come_back(page: &str, frame: crate::comeback::Frame) {
    start_window(Page::from_key(page), Some(frame));
}
/// `frame`: of a window that comes back.
fn start_window(page: Page, frame: Option<crate::comeback::Frame>) {
    app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("control-panel".into())
        .spawn(move || {
            com_init();
            static REG: std::sync::Once = std::sync::Once::new();
            REG.call_once(|| register_class::<Cp>(CLASS, CS_DBLCLKS, IDC_ARROW));
            let mi = monitor_info_at(cursor_pos());
            let dpi = unsafe { GetDpiForSystem() };
            let wa = mi.rcWork;
            let w = sc(1100, dpi).min(wa.right - wa.left - 40);
            let h = sc(760, dpi).min(wa.bottom - wa.top - 40);
            let x = wa.left + (wa.right - wa.left - w) / 2;
            let y = wa.top + (wa.bottom - wa.top - h) / 2;
            let hwnd = create_window(Cp::new(page), CLASS, tr!("Control Panel"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 0, x, y, w, h, 0);
            if hwnd != 0 {
                WINDOWS.lock().unwrap().push(hwnd);
                match &frame {
                    Some(f) => f.show(hwnd),
                    None => unsafe {
                        ShowWindow(hwnd, SW_SHOWNORMAL);
                        SetForegroundWindow(hwnd);
                        PostMessageW(hwnd, WM_PLUGSETTINGS, 0, 0);
                    },
                }
                message_loop();
                WINDOWS.lock().unwrap().retain(|&x| x != hwnd);
            }
            app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
        })
        .ok();
}

// ------------------------------------------------------------------ window state
#[derive(Clone, Debug, PartialEq)]
enum Hot {
    Nav(Page),
    Act(Action),
    /// The path, to select or type it.
    Address,
    Back,
    Fwd,
    View(bool),
    Sort(u8),
    Row(usize),
    Verb(Verb),
    Location,
    Plan(usize),
    Printer(usize),
    Device(usize),
    /// A control of a Settings page (pages.rs).
    Set(String, pages::Op),
    /// A control of a purpose-built part; true for a slider.
    Native(u32, bool),
    /// Row of a page of our own settings (own.rs).
    Own(usize, usize),
    /// Something of the Plugins page (plugins.rs).
    Plug(plugins::Plug),
    /// Something of the Updates and Changelog pages (updates.rs).
    Upd(updates::Upd),
    /// Start one of our apps.
    OpenApp(&'static str),
    /// The icon of one of our apps, or of all: true for Windows' (iconpage.rs).
    Icon(Option<usize>, bool),
    /// Open or close a section of the sidebar.
    Fold(usize),
    /// How the window looks.
    Look(u8),
    /// Show all the results of a group.
    More(&'static str),
    Refresh,
}
impl Hot {
    fn is_link(&self) -> bool {
        !matches!(self, Hot::Row(_))
    }
}

/// The parts of the window Tab goes through: all of the sidebar is one stop, the arrows move inside of it.
#[derive(Clone, Copy, PartialEq)]
enum Zone {
    Side,
    Page,
    Foot,
    Top,
}

struct Cp {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    search: HWND,
    /// The path as text, shown while it is edited.
    addr: HWND,
    r_addr: RECT,
    brush_input: HBRUSH,
    page: Page,
    back: Vec<Page>,
    fwd: Vec<Page>,
    query: String,
    items: Vec<CpItem>,
    items_loading: bool,
    programs: Option<Vec<Program>>,
    progs_loading: bool,
    progs_gen: usize,
    progs_at: Instant,
    prog_view: Vec<usize>,
    prog_sel: Option<usize>,
    prog_sort: (u8, bool),
    sys: Option<SysInfo>,
    net: Option<NetInfo>,
    dev: Option<DevInfo>,
    power: Option<PowerInfo>,
    loading: u32,
    set: pages::View,
    /// The versions of the changelog that are open.
    versions: Vec<usize>,
    /// The part of the Store that is shown (store.rs).
    store_tab: usize,
    /// How far the sidebar is scrolled, and its height.
    side_pos: i32,
    side_h: i32,
    large: bool,
    hots: Vec<(RECT, Hot)>,
    /// `hots` for the keyboard: also what is just out of sight.
    spots: Vec<(RECT, Hot, Zone)>,
    /// Where each slider is (0 to 1), for the arrows.
    sliders: Vec<(Hot, f64)>,
    /// What the keyboard is at; None: nothing, or a text box has the focus.
    focus: Option<(Zone, Hot)>,
    /// Where it was in the sidebar.
    side_focus: Option<Hot>,
    /// Show the frame around it: the last thing used was the keyboard.
    keys: bool,
    hover: Option<Hot>,
    /// Groups of results shown whole.
    all_found: Vec<&'static str>,
    /// The sections of the sidebar that are open.
    open: [bool; 3],
    press: Option<Hot>,
    scroll: gfx::VScroll,
    r_top: RECT,
    r_side: RECT,
    r_content: RECT,
    r_search: RECT,
    r_track: RECT,
}

const L_SYS: u32 = 1;
const L_NET: u32 = 2;
const L_DEV: u32 = 4;
const L_POWER: u32 = 8;

unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, parent: usize) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            let action = match wp as u32 {
                VK_RETURN => 1,
                VK_ESCAPE => 2,
                VK_DOWN => 3,
                VK_TAB => if key_down(VK_SHIFT) { 5 } else { 4 },
                VK_F6 => 7,
                VK_F3 => 6,
                0x45 | 0x46 | 0x53 if key_down(VK_CONTROL) => 6,
                _ => 0,
            };
            if action != 0 {
                PostMessageW(parent as HWND, WM_EDITKEY, action, id as isize);
                return 0;
            }
        }
        WM_CHAR if wp == 13 || wp == 27 || wp == 9 || key_down(VK_CONTROL) && matches!(wp, 5 | 6 | 19) => return 0,
        WM_CHAR if wp == 1 => {
            SendMessageW(h, EM_SETSEL, 0, -1);
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

impl Cp {
    fn new(page: Page) -> Cp {
        let mut open = [false; 3];
        open[section_of(&page)] = true;
        let dpi = unsafe { GetDpiForSystem() };
        Cp {
            hwnd: 0,
            dpi,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            search: 0,
            addr: 0,
            r_addr: RECT::default(),
            brush_input: 0,
            page,
            back: vec![],
            fwd: vec![],
            query: String::new(),
            items: vec![],
            items_loading: false,
            programs: None,
            progs_loading: false,
            progs_gen: 0,
            progs_at: Instant::now(),
            prog_view: vec![],
            prog_sel: None,
            prog_sort: (0, true),
            sys: None,
            net: None,
            dev: None,
            power: None,
            loading: 0,
            set: Default::default(),
            versions: vec![0],
            store_tab: 0,
            side_pos: 0,
            side_h: 0,
            large: true,
            hots: vec![],
            spots: vec![],
            sliders: vec![],
            focus: None,
            side_focus: None,
            keys: false,
            hover: None,
            all_found: vec![],
            open,
            press: None,
            scroll: Default::default(),
            r_top: RECT::default(),
            r_side: RECT::default(),
            r_content: RECT::default(),
            r_search: RECT::default(),
            r_track: RECT::default(),
        }
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    fn create(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        // its own icon, so it doesn't look like a folder window on the taskbar
        crate::util::set_window_icon(hwnd, crate::util::ICON_CONTROL_PANEL);
        crate::applink::set_apart(hwnd, crate::applink::CONTROL_PANEL, "--control-panel", tr!("Control Panel"), crate::util::ICON_CONTROL_PANEL);
        self.dpi = dpi_of(hwnd);
        self.fonts = Fonts::new(self.dpi);
        let t = gfx::theme();
        set_dark_titlebar(hwnd, t.dark);
        unsafe {
            self.brush_input = CreateSolidBrush(t.input);
            self.search = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, ID_SEARCH as isize, hinst(), std::ptr::null_mut());
            SetWindowSubclass(self.search, edit_proc, ID_SEARCH, hwnd as usize);
            SendMessageW(self.search, EM_SETCUEBANNER, 1, wz(tr!("Search Control Panel")).as_ptr() as isize);
            gfx::center_edit(self.search);
            SendMessageW(self.search, WM_SETFONT, self.fonts.ui as usize, 1);
            self.addr = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, ID_ADDR as isize, hinst(), std::ptr::null_mut());
            SetWindowSubclass(self.addr, edit_proc, ID_ADDR, hwnd as usize);
            gfx::center_edit(self.addr);
            SendMessageW(self.addr, WM_SETFONT, self.fonts.ui as usize, 1);
        }
        app::register(hwnd);
        self.layout();
        self.load_items();
        pages::build_index();
        self.ensure_data();
    }

    fn layout(&mut self) {
        let r = client_rect(self.hwnd);
        let s = |v| sc(v, self.dpi);
        self.r_top = gfx::rc(0, 0, r.right, s(52));
        self.r_side = gfx::rc(0, self.r_top.bottom, s(250).min(r.right / 3), r.bottom);
        self.r_content = gfx::rc(self.r_side.right, self.r_top.bottom, r.right, r.bottom);
        self.r_track = gfx::rc(r.right - s(12), self.r_content.top, r.right, r.bottom);
        let sw = s(320).min(r.right / 3).max(s(160));
        self.r_search = gfx::rc(r.right - s(14) - sw, s(10), r.right - s(14), s(42));
        let eh = s(22);
        let sr = self.r_search;
        unsafe { MoveWindow(self.search, sr.left + s(34), (sr.top + sr.bottom - eh) / 2, gfx::width(&sr) - s(44), eh, 1) };
        // after the back and forward buttons
        self.r_addr = gfx::rc(s(10) + 2 * s(38) + s(6), s(10), self.r_search.left - s(12), s(42));
        let ar = self.r_addr;
        unsafe { MoveWindow(self.addr, ar.left + s(10), (ar.top + ar.bottom - eh) / 2, gfx::width(&ar) - s(20), eh, 1) };
        self.scroll.view = gfx::height(&self.r_content);
        self.scroll.clamp();
    }

    // ------------------------------------------------------------------ data
    fn load_items(&mut self) {
        if self.items_loading {
            return;
        }
        self.items_loading = true;
        let h = self.hwnd;
        std::thread::spawn(move || {
            com_init();
            let t0 = Instant::now();
            load_icons();
            let items = catalog::enumerate();
            debug!("cpanel: {} items in {:?}", items.len(), t0.elapsed());
            post_box(h, WM_ITEMS, 0, items);
        });
    }
    fn load_programs(&mut self) {
        if self.progs_loading {
            return;
        }
        self.progs_loading = true;
        self.progs_gen += 1;
        let gen = self.progs_gen;
        let h = self.hwnd;
        std::thread::spawn(move || {
            com_init();
            let t0 = Instant::now();
            let mut progs = sysdata::programs();
            for p in progs.iter_mut() {
                if !p.icon_path.is_empty() && !path_exists(&p.icon_path) {
                    p.icon_path.clear();
                }
                if p.icon_path.is_empty() && p.msi.is_none() {
                    // No DisplayIcon: the uninstaller's icon.
                    let exe = sysdata::split_cmdline(&p.uninstall, path_exists).0;
                    if exe.to_ascii_lowercase().ends_with(".exe") && path_exists(&exe) {
                        p.icon_path = exe;
                    }
                }
            }
            debug!("cpanel: {} programs in {:?}", progs.len(), t0.elapsed());
            post_box(h, WM_PROGS, gen, progs);
        });
    }
    fn load<T: Send + 'static>(&mut self, bit: u32, msg: u32, f: fn() -> T) {
        if self.loading & bit != 0 {
            return;
        }
        self.loading |= bit;
        let h = self.hwnd;
        std::thread::spawn(move || {
            com_init();
            post_box(h, msg, 0, f());
        });
    }
    /// Start loading what the current page shows.
    fn ensure_data(&mut self) {
        self.set_opened();
        plugins::opened(&self.page);
        updates::opened(&self.page);
        store::opened(&self.page);
        match self.page {
            Page::Programs if self.programs.is_none() => self.load_programs(),
            Page::System if self.sys.is_none() => self.load(L_SYS, WM_SYSINFO, sysdata::system_info),
            Page::Network if self.net.is_none() => self.load(L_NET, WM_NETINFO, sysdata::net_info),
            Page::Devices if self.dev.is_none() => self.load(L_DEV, WM_DEVINFO, sysdata::dev_info),
            Page::Power if self.power.is_none() => self.load(L_POWER, WM_POWERINFO, sysdata::power_info),
            _ => {}
        }
    }
    fn refresh(&mut self) {
        match self.page {
            Page::Programs => self.load_programs(),
            Page::System => self.load(L_SYS, WM_SYSINFO, sysdata::system_info),
            Page::Network => self.load(L_NET, WM_NETINFO, sysdata::net_info),
            Page::Devices => self.load(L_DEV, WM_DEVINFO, sysdata::dev_info),
            Page::Power => self.load(L_POWER, WM_POWERINFO, sysdata::power_info),
            Page::Set(_) => {
                self.set.key.clear();
                self.set_opened();
            }
            Page::Own(_) if self.on_plugins() || self.page == own::page(store::STORE) => {
                plugins::opened(&self.page);
                invalidate(self.hwnd);
            }
            _ => self.load_items(),
        }
    }

    fn rebuild_prog_view(&mut self) {
        let Some(progs) = &self.programs else {
            self.prog_view.clear();
            return;
        };
        let q = self.query.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut v: Vec<usize> = (0..progs.len())
            .filter(|&i| {
                let p = &progs[i];
                let hay = format!("{} {} {}", p.name, p.publisher, p.version).to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect();
        let (col, asc) = self.prog_sort;
        v.sort_by(|&a, &b| {
            let (x, y) = (&progs[a], &progs[b]);
            let o = match col {
                1 => x.publisher.to_lowercase().cmp(&y.publisher.to_lowercase()),
                2 => x.date.cmp(&y.date),
                3 => x.size_kb.cmp(&y.size_kb),
                4 => x.version.cmp(&y.version),
                _ => std::cmp::Ordering::Equal,
            }
            .then_with(|| x.name.to_lowercase().cmp(&y.name.to_lowercase()));
            if asc {
                o
            } else {
                o.reverse()
            }
        });
        self.prog_view = v;
    }

    // ------------------------------------------------------------------ navigation
    fn navigate(&mut self, p: Page, record: bool) {
        if p == self.page && self.query.is_empty() {
            return;
        }
        if record {
            self.back.push(self.page.clone());
            self.fwd.clear();
        }
        self.page = p;
        self.open[section_of(&self.page)] = true;
        self.scroll.pos = 0;
        if matches!(self.focus, Some((Zone::Page, _))) {
            self.focus = None;
        }
        self.hover = None;
        if !self.query.is_empty() {
            self.query.clear();
            set_text(self.search, "");
        }
        self.ensure_data();
        self.rebuild_prog_view();
        self.update_title();
        invalidate(self.hwnd);
    }
    fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.fwd.push(self.page.clone());
            self.navigate(p, false);
        }
    }
    fn go_fwd(&mut self) {
        if let Some(p) = self.fwd.pop() {
            self.back.push(self.page.clone());
            self.navigate(p, false);
        }
    }
    fn page_title(&self, p: &Page) -> String {
        match p {
            Page::Home => tr!("Control Panel").into(),
            Page::Category(c) => catalog::category_name(*c).into(),
            Page::All => tr!("All Control Panel Items").into(),
            Page::Programs => tr!("Programs and Features").into(),
            Page::System => tr!("System").into(),
            Page::Network => tr!("Network and Sharing Center").into(),
            Page::Devices => tr!("Devices and Printers").into(),
            Page::Power => tr!("Power Options").into(),
            Page::OwnHome => tr!("Rustify My Windows").into(),
            Page::SetHome => tr!("Settings").into(),
            Page::Own(i) => own::areas().get(*i).map_or("", |a| crate::i18n::tr(a.name)).into(),
            Page::Set(k) => engine::page_title(k),
            Page::SetCat(c) => engine::catalogue().cats.get(*c).and_then(|c| engine::label(c.id).0).unwrap_or_default(),
            Page::Item(app) => self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app)).map_or_else(|| app.trim_start_matches("Microsoft.").to_string(), |i| i.name.clone()),
        }
    }
    // ------------------------------------------------------------------ the path as text
    fn address(&self) -> String {
        self.crumbs(&self.page).into_iter().map(|c| c.0).collect::<Vec<_>>().join("\\")
    }
    fn edit_address(&mut self) {
        set_text(self.addr, &self.address());
        unsafe {
            ShowWindow(self.addr, SW_SHOW);
            SetFocus(self.addr);
            SendMessageW(self.addr, EM_SETSEL, 0, -1);
        }
        invalidate(self.hwnd);
    }
    fn editing_address(&self) -> bool {
        self.addr != 0 && unsafe { GetFocus() } == self.addr
    }
    /// The page a typed path means: the whole path, an `ms-settings:` address, or only the name
    /// of a page.
    fn page_at(&self, text: &str) -> Option<Page> {
        let t = text.trim().trim_matches('"').trim().trim_end_matches('\\');
        if t.get(..12).is_some_and(|s| s.eq_ignore_ascii_case("ms-settings:")) {
            return match engine::page_of_uri(t) {
                Some("") => Some(Page::SetHome),
                Some(k) => Some(Page::Set(k.into())),
                None => engine::cat_of_uri(t).map(Page::SetCat),
            };
        }
        let want = t.to_lowercase();
        let c = engine::catalogue();
        let mut all = vec![Page::Home, Page::OwnHome, Page::SetHome, Page::All, Page::Programs, Page::System, Page::Network, Page::Devices, Page::Power];
        all.extend((0..own::areas().len()).map(Page::Own));
        all.extend((0..c.cats.len()).map(Page::SetCat));
        all.extend(CATEGORIES.iter().map(|c| Page::Category(c.id)));
        all.extend(c.pages.iter().map(|p| Page::Set(p.key.into())));
        all.extend(self.items.iter().map(|i| Page::Item(i.app.clone())).filter(|_| !want.is_empty()));
        // the page on the screen first: some share their name
        all.insert(0, self.page.clone());
        let path = |p: &Page| self.crumbs(p).into_iter().map(|c| c.0).collect::<Vec<_>>().join("\\").to_lowercase();
        // (the pages of Settings are found without that word, too)
        let short = |p: &Page| path(p).replacen("control panel\\settings\\", "control panel\\", 1);
        // the section's name before it had the other apps
        let want = match want.strip_prefix("control panel\\rusty explorer") {
            Some(rest) => format!("control panel\\rustify my windows{0}", rest),
            None => want,
        };
        all.iter().find(|p| path(p) == want).or_else(|| all.iter().find(|p| short(p) == want)).or_else(|| all.iter().find(|p| !want.is_empty() && self.page_title(p).to_lowercase() == want)).cloned()
    }
    /// Enter in the path.
    fn go_to(&mut self, text: &str) {
        let t = text.trim();
        if t.is_empty() {
            return;
        }
        if let Some(p) = self.page_at(t) {
            return self.navigate(p, true);
        }
        match crate::vfs::Loc::parse(t) {
            Some(crate::vfs::Loc::Local(p)) if !is_dir(&p) => {
                let ok = if path_exists(&p) { crate::fileops::open_file(self.hwnd, &p); true } else { run_command(self.hwnd, t) };
                if !ok {
                    crate::dialogs::error(self.hwnd, &tf!("There is no page or folder called '{0}'. Check the spelling and try again.", t));
                }
            }
            Some(l) => {
                catalog::run(self.hwnd, &Action::Folder(l.key()));
            }
            None => crate::dialogs::error(self.hwnd, &tf!("There is no page or folder called '{0}'. Check the spelling and try again.", t)),
        }
    }
    fn crumbs(&self, page: &Page) -> Vec<(String, Page)> {
        let mut v = vec![(tr!("Control Panel").to_string(), Page::Home)];
        if matches!(page, Page::Set(_) | Page::SetCat(_)) {
            v.push((tr!("Settings").into(), Page::SetHome));
        }
        if let Page::Set(k) = page {
            if let Some(c) = engine::cat_of(k) {
                v.push((self.page_title(&Page::SetCat(c)), Page::SetCat(c)));
            }
            let mut up = vec![];
            let mut key = k.as_str();
            while let Some((p, _)) = engine::parent(key).filter(|_| up.len() < 4 && !engine::catalogue().cats.iter().any(|c| c.pages.iter().any(|x| x.1 == key))) {
                up.push((engine::page_title(p), Page::Set(p.into())));
                key = p;
            }
            v.extend(up.into_iter().rev());
        }
        let parent = match page {
            Page::Home => None,
            Page::Category(_) | Page::All | Page::Set(_) | Page::SetCat(_) | Page::SetHome | Page::OwnHome => Some(None),
            Page::Own(_) => Some(Some(Page::OwnHome)),
            Page::Programs => Some(Some(Page::Category(8))),
            Page::System | Page::Power => Some(Some(Page::Category(5))),
            Page::Network => Some(Some(Page::Category(3))),
            Page::Devices => Some(Some(Page::Category(2))),
            Page::Item(app) => Some(self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app)).and_then(|i| i.cats.first()).map(|c| Page::Category(*c)).or(Some(Page::All))),
        };
        if let Some(par) = parent {
            if let Some(pp) = par {
                v.push((self.page_title(&pp), pp));
            }
            v.push((self.page_title(page), page.clone()));
        }
        v
    }
    fn update_title(&self) {
        let t = if self.searching() { tr!("Search results - Control Panel").to_string() } else if self.page == Page::Home { tr!("Control Panel").to_string() } else { tf!("{0} - Control Panel", self.page_title(&self.page)) };
        set_text(self.hwnd, &t);
    }

    // ------------------------------------------------------------------ actions
    fn activate(&mut self, h: Hot) {
        match h {
            Hot::Fold(i) => {
                self.open[i] = !self.open[i];
                invalidate(self.hwnd);
            }
            Hot::Look(v) => crate::settings::change(move |c| c.cp_look = v),
            // the row of a section on its own page opens and closes it
            Hot::Nav(p) if p == self.page && !self.searching() && matches!(p, Page::Home | Page::OwnHome | Page::SetHome) => {
                self.activate(Hot::Fold(section_of(&p)));
            }
            Hot::More(g) => {
                self.all_found.push(g);
                invalidate(self.hwnd);
            }
            Hot::Nav(p) => self.navigate(p, true),
            Hot::Act(Action::Page(p)) => self.navigate(p, true),
            Hot::Act(a) => {
                catalog::run(self.hwnd, &a);
            }
            Hot::Address => self.edit_address(),
            Hot::Back => self.go_back(),
            Hot::Fwd => self.go_fwd(),
            Hot::View(large) => {
                self.large = large;
                if self.page != Page::All {
                    self.navigate(Page::All, true);
                }
                invalidate(self.hwnd);
            }
            Hot::Sort(c) => {
                self.prog_sort = if self.prog_sort.0 == c { (c, !self.prog_sort.1) } else { (c, c != 2 && c != 3) };
                self.rebuild_prog_view();
                invalidate(self.hwnd);
            }
            Hot::Row(i) => {
                self.prog_sel = Some(i);
                invalidate(self.hwnd);
            }
            Hot::Verb(v) => self.program_verb(v),
            Hot::Location => {
                if let Some(p) = self.selected_program() {
                    if !p.location.is_empty() && is_dir(&p.location) {
                        crate::fm::open_window(crate::vfs::Loc::Local(p.location.clone()), None);
                    }
                }
            }
            Hot::Plan(i) => self.switch_plan(i),
            Hot::Printer(i) => self.printer_menu(i),
            Hot::Device(i) => {
                if let Some(d) = self.dev.as_ref().and_then(|d| d.devices.get(i)) {
                    let cmd = format!("rundll32.exe devmgr.dll,DeviceProperties_RunDLL /DeviceID {}", d.instance);
                    catalog::run(self.hwnd, &Action::Run(cmd));
                }
            }
            Hot::Set(id, op) => self.set_op(&id, op),
            Hot::Native(id, _) => {
                let hot = Hot::Native(id, false);
                let r = self.hots.iter().find(|(_, h)| *h == hot).map(|x| x.0).unwrap_or_default();
                let mut p = POINT { x: r.left, y: r.bottom };
                unsafe { ClientToScreen(self.hwnd, &mut p) };
                if let Some(mut n) = self.set.native.take() {
                    let key = self.set.key.clone();
                    self.set.busy = true;
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| n.act(id, self.hwnd, p.x, p.y)));
                    self.set.busy = false;
                    // the page may have changed meanwhile
                    if self.set.key == key && self.set.native.is_none() {
                        self.set.native = Some(n);
                    }
                    if let Err(e) = r {
                        std::panic::resume_unwind(e);
                    }
                }
                invalidate(self.hwnd);
            }
            Hot::Own(a, i) => self.own_act(a, i),
            Hot::Plug(a) => self.plug_act(a),
            Hot::Upd(a) => self.upd_act(a),
            Hot::OpenApp(name) => {
                if let Some(e) = apps::of(name).and_then(|a| a.exe()) {
                    shell_exec(self.hwnd, &e, "", None, None);
                }
            }
            Hot::Icon(which, windows) => crate::appicons::choose(which, windows),
            Hot::Refresh => self.refresh(),
        }
    }
    fn selected_program(&self) -> Option<&Program> {
        self.prog_sel.and_then(|i| self.programs.as_ref()?.get(i))
    }
    fn program_verb(&mut self, v: Verb) {
        let Some(p) = self.selected_program().cloned() else { return };
        let Some((exe, args)) = sysdata::command_for(&p, v, path_exists) else { return };
        let (title, what) = match v {
            Verb::Uninstall => (tr!("Uninstall a program"), tf!("Do you want to uninstall {0}?", p.name)),
            Verb::Change => (tr!("Change a program"), tf!("Do you want to change the installation of {0}?", p.name)),
            Verb::Repair => (tr!("Repair a program"), tf!("Do you want to repair {0}?", p.name)),
        };
        let msg = tf!("{0}\n\nThis starts the program's own setup:\n{1} {2}", what, exe, args);
        if !crate::dialogs::confirm(self.hwnd, title, &msg) {
            return;
        }
        if !sysdata::run_verb(self.hwnd, &p, v) {
            crate::dialogs::error(self.hwnd, &tf!("Couldn't start the setup of {0}.\n{1}", p.name, last_error()));
        }
        self.progs_at = Instant::now();
    }
    fn program_menu(&mut self, i: usize, x: i32, y: i32) {
        self.prog_sel = Some(i);
        invalidate(self.hwnd);
        let Some(p) = self.selected_program().cloned() else { return };
        let m = Menu::new();
        m.item_if(1, tr!("Uninstall"), sysdata::command_for(&p, Verb::Uninstall, path_exists).is_some());
        m.item_if(2, tr!("Change"), sysdata::command_for(&p, Verb::Change, path_exists).is_some());
        m.item_if(3, tr!("Repair"), sysdata::command_for(&p, Verb::Repair, path_exists).is_some());
        m.sep();
        m.item_if(4, tr!("Open install location"), !p.location.is_empty() && is_dir(&p.location));
        let mut pt = POINT { x, y };
        unsafe { ClientToScreen(self.hwnd, &mut pt) };
        match m.show(self.hwnd, pt.x, pt.y) {
            1 => self.program_verb(Verb::Uninstall),
            2 => self.program_verb(Verb::Change),
            3 => self.program_verb(Verb::Repair),
            4 => self.activate(Hot::Location),
            _ => {}
        }
    }
    fn switch_plan(&mut self, i: usize) {
        let Some((g, name, active)) = self.power.as_ref().and_then(|p| p.plans.get(i)).cloned() else { return };
        if active {
            return;
        }
        if !sysdata::set_power_plan(&g) {
            crate::dialogs::error(self.hwnd, &tf!("Couldn't switch to the power plan \"{0}\".", name));
        }
        self.load(L_POWER, WM_POWERINFO, sysdata::power_info);
    }
    fn printer_menu(&mut self, i: usize) {
        let Some(p) = self.dev.as_ref().and_then(|d| d.printers.get(i)).cloned() else { return };
        let m = Menu::new();
        m.item(1, tr!("See what's printing"));
        m.item(2, tr!("Printing preferences"));
        m.item(3, tr!("Printer properties"));
        m.sep();
        m.item_if(4, tr!("Set as default printer"), !p.default);
        let pt = cursor_pos();
        let q = p.name.replace('"', "");
        let cmd = |flag: &str| Action::Run(format!("rundll32.exe printui.dll,PrintUIEntry {flag} /n \"{q}\""));
        match m.show(self.hwnd, pt.x, pt.y) {
            1 => {
                catalog::run(self.hwnd, &cmd("/o"));
            }
            2 => {
                catalog::run(self.hwnd, &cmd("/e"));
            }
            3 => {
                catalog::run(self.hwnd, &cmd("/p"));
            }
            4 => {
                if !sysdata::set_default_printer(&p.name) {
                    crate::dialogs::error(self.hwnd, &tf!("Couldn't make \"{0}\" the default printer.", p.name));
                }
                self.load(L_DEV, WM_DEVINFO, sysdata::dev_info);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------ hit testing
    fn hot_at(&self, x: i32, y: i32) -> Option<Hot> {
        self.hots.iter().rev().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| h.clone())
    }

    fn zone_of(&self, h: &Hot) -> Option<Zone> {
        self.spots.iter().find(|(_, hot, _)| hot == h).map(|(_, _, z)| *z)
    }

    fn stops(&self, zone: Zone) -> Vec<(RECT, Hot)> {
        let mut out: Vec<(RECT, Hot)> = Vec::new();
        for (r, h, z) in &self.spots {
            if *z == zone && !matches!(h, Hot::Fold(_) | Hot::Address) && !out.iter().any(|(_, old)| old == h) {
                out.push((*r, h.clone()));
            }
        }
        // by lines: what is more than half beside the first of a line is in it
        out.retain(|(_, h)| *h != Hot::Plug(plugins::Plug::Nothing));
        out.sort_by_key(|(r, _)| (r.top, r.left));
        let mut from = 0;
        while from < out.len() {
            let first = out[from].0;
            let beside = |r: &RECT| 2 * (first.bottom.min(r.bottom) - r.top) > gfx::height(&first).min(gfx::height(r));
            let to = out[from..].iter().position(|(r, _)| !beside(r)).map_or(out.len(), |n| from + n.max(1));
            out[from..to].sort_by_key(|(r, _)| r.left);
            from = to;
        }
        out
    }

    fn side_start(&self) -> Option<Hot> {
        let side = self.stops(Zone::Side);
        self.side_focus.as_ref().and_then(|h| side.iter().find(|(_, x)| x == h)).or_else(|| {
            side.iter().find(|(_, h)| matches!(h, Hot::Nav(p) if p == &self.page))
        }).or_else(|| side.first()).map(|(_, h)| h.clone())
    }

    fn set_focus_hot(&mut self, z: Zone, h: Hot) {
        if z == Zone::Side {
            self.side_focus = Some(h.clone());
        }
        self.focus = Some((z, h));
        self.keys = true;
        unsafe { SetFocus(self.hwnd) };
        self.show_focus();
        invalidate(self.hwnd);
        // now: the next key needs what this one brings into sight, and keys come before painting
        unsafe { UpdateWindow(self.hwnd) };
    }

    /// Scrolls to it. What comes next must be seen too: only what is drawn is in `spots`.
    fn show_focus(&mut self) {
        let Some((z, h)) = &self.focus else { return };
        // (what is always in sight)
        if matches!(h, Hot::Plug(a) if a.in_bar()) {
            return;
        }
        let Some((r, _, _)) = self.spots.iter().find(|(_, hot, zone)| zone == z && hot == h) else { return };
        let margin = self.s(8);
        match z {
            Zone::Page => {
                let more = self.s(90).min(gfx::height(&self.r_content) / 4);
                let top = r.top + self.scroll.pos - self.r_content.top;
                let bottom = r.bottom + self.scroll.pos - self.r_content.top;
                self.scroll.ensure_visible((top - more).max(0), bottom + more);
            }
            Zone::Side => {
                let foot = self.r_side.bottom - self.s(98);
                if r.top < self.r_side.top + margin {
                    self.side_pos -= self.r_side.top + margin - r.top;
                } else if r.bottom > foot - margin {
                    self.side_pos += r.bottom - (foot - margin);
                }
                self.side_pos = self.side_pos.clamp(0, (self.side_h - (foot - self.r_side.top)).max(0));
            }
            Zone::Foot | Zone::Top => {}
        }
    }

    fn move_focus(&mut self, back: bool) {
        let edit = unsafe { GetFocus() };
        let mut stops: Vec<(Zone, Hot)> = Vec::new();
        if let Some(h) = self.side_start() { stops.push((Zone::Side, h)); }
        stops.extend(self.stops(Zone::Page).into_iter().map(|(_, h)| (Zone::Page, h)));
        stops.extend(self.stops(Zone::Foot).into_iter().map(|(_, h)| (Zone::Foot, h)));
        stops.extend(self.stops(Zone::Top).into_iter().map(|(_, h)| (Zone::Top, h)));
        stops.push((Zone::Top, Hot::Address));
        let page = stops.iter().position(|x| x.0 == Zone::Page);
        let at = self.focus.as_ref().and_then(|f| stops.iter().position(|x| x == f));
        let next = if edit == self.search || edit == self.addr {
            if back { stops.len() - 1 } else { 0 }
        } else if let Some(i) = at {
            // (past either end: the search box)
            if back { i.checked_sub(1).unwrap_or(stops.len()) } else { i + 1 }
        } else {
            // a page that was just opened: what is in it
            page.filter(|_| !back).unwrap_or(0)
        };
        if next >= stops.len() {
            self.focus = None;
            self.keys = true;
            unsafe {
                SetFocus(self.search);
                SendMessageW(self.search, EM_SETSEL, 0, -1);
            }
            invalidate(self.hwnd);
        } else if stops[next].1 == Hot::Address {
            self.focus = None;
            self.keys = true;
            self.edit_address();
        } else {
            let (z, h) = stops[next].clone();
            self.set_focus_hot(z, h);
        }
    }

    fn arrow(&mut self, vk: u32) {
        let Some((zone, hot)) = self.focus.clone() else {
            if let Some((_, h)) = self.stops(Zone::Page).first().cloned() {
                self.set_focus_hot(Zone::Page, h);
            }
            return;
        };
        if zone == Zone::Side {
            if vk == VK_RIGHT || vk == VK_LEFT {
                let section = match &hot {
                    Hot::Nav(p) => section_of(p),
                    _ => return,
                };
                if vk == VK_RIGHT && !self.open[section] || vk == VK_LEFT && self.open[section] {
                    self.activate(Hot::Fold(section));
                } else if vk == VK_LEFT {
                    let page = [Page::OwnHome, Page::SetHome, Page::Home][section].clone();
                    self.set_focus_hot(Zone::Side, Hot::Nav(page));
                }
                return;
            }
            let nav: Vec<_> = self.stops(Zone::Side).into_iter().filter(|(_, h)| matches!(h, Hot::Nav(_))).collect();
            if let Some(i) = nav.iter().position(|(_, h)| *h == hot) {
                let n = if vk == VK_UP { i.saturating_sub(1) } else { (i + 1).min(nav.len() - 1) };
                self.set_focus_hot(Zone::Side, nav[n].1.clone());
            }
            return;
        }
        let Some((from, _, _)) = self.spots.iter().find(|(_, h, z)| *z == zone && *h == hot) else { return };
        let (fx, fy) = ((from.left + from.right) / 2, (from.top + from.bottom) / 2);
        let mut best: Option<(i32, i32, Hot)> = None;
        for (r, h) in self.stops(zone) {
            if h == hot { continue; }
            let (x, y) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
            let (along, cross, overlap) = match vk {
                VK_LEFT if x < fx => (fx - x, (fy - y).abs(), r.top < from.bottom && r.bottom > from.top),
                VK_RIGHT if x > fx => (x - fx, (fy - y).abs(), r.top < from.bottom && r.bottom > from.top),
                VK_UP if y < fy => (fy - y, (fx - x).abs(), r.left < from.right && r.right > from.left),
                VK_DOWN if y > fy => (y - fy, (fx - x).abs(), r.left < from.right && r.right > from.left),
                _ => continue,
            };
            let rank = (if overlap { 0 } else { 1 }, along + cross);
            if best.as_ref().is_none_or(|b| rank < (b.0, b.1)) {
                best = Some((rank.0, rank.1, h));
            }
        }
        if let Some((_, _, h)) = best { self.set_focus_hot(zone, h); }
    }

    fn slider_step(&mut self, hot: &Hot, delta: f64) {
        let Some((_, f)) = self.sliders.iter().find(|(h, _)| h == hot) else { return };
        let value = (*f + delta).clamp(0.0, 1.0);
        match hot {
            Hot::Native(id, true) => {
                if let Some(n) = &mut self.set.native { n.slide(*id, value, self.hwnd); }
            }
            Hot::Set(id, pages::Op::Slide) => {
                if let Some((r, _, _)) = self.spots.iter().find(|(_, h, _)| h == hot) {
                    let x = r.left + (gfx::width(r) as f64 * value).round() as i32;
                    self.slide_to(id, *r, x);
                    self.slide_end();
                }
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }

    fn press_focus(&mut self, enter: bool) {
        let Some((_, h)) = self.focus.clone() else { return };
        match h {
            Hot::Row(i) if enter && self.prog_sel == Some(i) => self.program_verb(Verb::Uninstall),
            Hot::Row(i) => self.activate(Hot::Row(i)),
            Hot::Native(_, true) | Hot::Set(_, pages::Op::Slide) => {}
            other => self.activate(other),
        }
    }

    fn focus_menu(&mut self) {
        let Some((zone, Hot::Row(i))) = self.focus.clone() else { return };
        if zone != Zone::Page { return; }
        if let Some((r, _, _)) = self.spots.iter().find(|(_, h, z)| *z == zone && *h == Hot::Row(i)) {
            self.program_menu(i, r.left, r.bottom);
        }
    }

    // ------------------------------------------------------------------ drawing
    fn draw(&mut self, dc: HDC, rc: RECT) {
        let t = gfx::theme();
        let s = |v| sc(v, self.dpi);
        gfx::fill(dc, &rc, t.bg);
        let mut hots: Vec<(RECT, Hot)> = Vec::new();
        self.spots.clear();
        self.sliders.clear();
        // ---- content
        let cr = self.r_content;
        let pad = s(32);
        let content_h;
        let look = crate::config::get().cp_look;
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, cr.left, cr.top, cr.right, cr.bottom);
            let mut pen = Pen { dc, t, f: &self.fonts, dpi: self.dpi, hots: &mut hots, hover: self.hover.clone(), x: cr.left + pad, w: (gfx::width(&cr) - 2 * pad - s(12)).max(s(200)), y: cr.top + s(20) - self.scroll.pos, clip: cr, reserve: if matches!(self.page, Page::Home | Page::All) && self.query.trim().is_empty() { s(330) } else { 0 }, look, names: None, titled: true, icon_at: None, cards: Default::default(), sliders: Default::default() };
            let y0 = pen.y;
            self.draw_page(&mut pen);
            pen.finish();
            self.sliders = pen.sliders.take();
            content_h = pen.y - y0 + s(40);
            if let Some(r) = pen.icon_at {
                if self.searching() {
                    pen.plate(gfx::g::SEARCH, &r);
                } else if !self.page_icon(dc, &self.page, &r, icons::Size::Large) {
                    pen.plate(gfx::g::SETTINGS, &r);
                }
            }
            RestoreDC(dc, saved);
        }
        self.spots.extend(hots.iter().map(|(r, h)| (*r, h.clone(), Zone::Page)));
        // Content that scrolled out of view can't be clicked.
        for (r, _) in hots.iter_mut() {
            r.top = r.top.max(cr.top);
            r.bottom = r.bottom.min(cr.bottom);
        }
        hots.retain(|(r, _)| r.bottom > r.top);
        // ---- sidebar
        let sr = self.r_side;
        gfx::fill(dc, &sr, t.sidebar);
        // the two buttons at its bottom stay in place
        let foot = sr.bottom - s(98);
        self.side_pos = self.side_pos.clamp(0, (self.side_h - (foot - sr.top)).max(0));
        let mut y = sr.top + s(12) - self.side_pos;
        let y0 = y;
        let entries = nav_entries(&self.open);
        // the page itself, or the nearest one above it that is there
        let here = self.crumbs(&self.page).into_iter().rev().map(|c| c.1).find(|p| entries.iter().any(|e| e.page == *p) && (section_of(p) == section_of(&self.page)));
        let first_side = hots.len();
        for e in entries {
            if e.section.is_some_and(|i| i > 0) {
                y += s(5);
                gfx::hline(dc, sr.left + s(16), sr.right - s(16), y, t.border);
                y += s(7);
            }
            if !e.group.is_empty() {
                y += s(4);
                gfx::label(dc, e.group, &gfx::rc(sr.left + s(32), y, sr.right - s(16), y + s(24)), t.dim, self.fonts.small);
                y += s(24);
            }
            let r = gfx::rc(sr.left + s(8), y, sr.right - s(8), y + s(if e.section.is_some() { 38 } else { 32 }));
            let active = !self.searching() && here.as_ref() == Some(&e.page);
            let hot = Hot::Nav(e.page.clone());
            if active {
                gfx::round_fill(dc, &r, s(4), t.sel);
                gfx::round_fill(dc, &gfx::rc(r.left, r.top + s(9), r.left + s(3), r.bottom - s(9)), s(1), t.accent);
            } else if self.hover.as_ref() == Some(&hot) {
                gfx::round_fill(dc, &r, s(4), t.hover);
            }
            let ind = if e.section.is_some() { 0 } else { s(16) };
            let ir = gfx::rcw(r.left + s(8) + ind, r.top, s(28), gfx::height(&r));
            if !self.nav_icon(dc, &e.page, &ir) {
                gfx::glyph(dc, self.fonts.icon, e.glyph, &ir, if active { t.accent } else { t.text });
            }
            let right = r.right - s(if e.section.is_some() { 36 } else { 6 });
            gfx::label(dc, &e.label, &gfx::rc(r.left + s(42) + ind, r.top, right, r.bottom), t.text, if e.section.is_some() { self.fonts.bold } else { self.fonts.ui });
            y = r.bottom + s(2);
            hots.push((r, hot));
            if let Some(i) = e.section {
                let cr = gfx::rc(r.right - s(34), r.top + s(4), r.right - s(4), r.bottom - s(4));
                let hot = Hot::Fold(i);
                if self.hover.as_ref() == Some(&hot) {
                    gfx::round_fill(dc, &cr, s(4), t.hover);
                }
                gfx::glyph(dc, self.fonts.icon_sm, if self.open[i] { gfx::g::CHEVRON_UP } else { gfx::g::CHEVRON_DOWN }, &cr, t.dim);
                hots.push((cr, hot));
            }
        }
        self.side_h = y - y0 + s(24);
        self.spots.extend(hots[first_side..].iter().map(|(r, h)| (*r, h.clone(), Zone::Side)));
        for (r, _) in hots[first_side..].iter_mut() {
            r.top = r.top.max(sr.top);
            r.bottom = r.bottom.min(foot);
        }
        hots.retain(|(r, _)| r.bottom > r.top);
        // Windows' own two windows
        gfx::fill(dc, &gfx::rc(sr.left, foot, sr.right, sr.bottom), t.sidebar);
        gfx::hline(dc, sr.left + s(16), sr.right - s(16), foot, t.border);
        for (i, (label, a)) in [(tr!("Original Control Panel"), Action::WindowsControlPanel), (tr!("Original Settings"), Action::WindowsSettings("ms-settings:".into()))].into_iter().enumerate() {
            let r = gfx::rcw(sr.left + s(8), foot + s(10) + i as i32 * s(42), gfx::width(&sr) - s(16), s(36));
            let hot = Hot::Act(a);
            gfx::round_fill(dc, &r, s(4), if self.hover.as_ref() == Some(&hot) { t.hover } else { t.input });
            gfx::round_frame(dc, &r, s(4), t.border);
            let ir = gfx::rcw(r.left + s(8), r.top, s(28), gfx::height(&r));
            let shown = if i == 0 { self.path_icon(dc, &control_exe(), &ir) } else { self.settings_icon(dc, winicons::SETTINGS_APP, &ir) };
            if !shown {
                gfx::glyph(dc, self.fonts.icon, gfx::g::SETTINGS, &ir, t.text);
            }
            gfx::label(dc, label, &gfx::rc(r.left + s(42), r.top, r.right - s(28), r.bottom), t.text, self.fonts.ui);
            gfx::glyph(dc, self.fonts.icon_sm, '\u{E8A7}', &gfx::rcw(r.right - s(30), r.top, s(24), gfx::height(&r)), t.dim);
            self.spots.push((r, hot.clone(), Zone::Foot));
            hots.push((r, hot));
        }
        gfx::vline(dc, sr.right - 1, sr.top, sr.bottom, t.border);
        // ---- top bar
        let tr = self.r_top;
        gfx::fill(dc, &tr, t.bg);
        gfx::hline(dc, 0, tr.right, tr.bottom - 1, t.border);
        let mut x = s(10);
        for (hot, ch, enabled) in [(Hot::Back, gfx::g::BACK, !self.back.is_empty()), (Hot::Fwd, gfx::g::FORWARD, !self.fwd.is_empty())] {
            let r = gfx::rcw(x, s(10), s(36), s(32));
            if enabled && self.hover.as_ref() == Some(&hot) {
                gfx::round_fill(dc, &r, s(4), t.hover);
            }
            gfx::glyph(dc, self.fonts.icon_sm, ch, &r, if enabled { t.text } else { gfx::blend(t.dim, t.bg, 0.5) });
            if enabled {
                self.spots.push((r, hot.clone(), Zone::Top));
                hots.push((r, hot));
            }
            x += s(38);
        }
        // breadcrumb
        let ar = gfx::rc(x + s(6), s(10), self.r_search.left - s(12), s(42));
        let editing = self.editing_address();
        gfx::round_fill(dc, &ar, s(5), t.input);
        gfx::round_frame(dc, &ar, s(5), if editing { t.accent } else { t.border });
        // under the names, which come later
        self.spots.push((ar, Hot::Address, Zone::Top));
        hots.push((ar, Hot::Address));
        if !editing {
            gfx::glyph(dc, self.fonts.icon_sm, '\u{E80F}', &gfx::rcw(ar.left + s(6), ar.top, s(26), gfx::height(&ar)), t.dim);
        }
        let mut cx = ar.left + s(34);
        let crumbs = if self.query.trim().is_empty() || self.page == Page::Programs { self.crumbs(&self.page) } else { vec![(tr!("Control Panel").to_string(), Page::Home), (tr!("Search results").to_string(), self.page.clone())] };
        let crumbs = if editing { vec![] } else { crumbs };
        let n = crumbs.len();
        for (i, (label, page)) in crumbs.into_iter().enumerate() {
            let w = gfx::measure(dc, self.fonts.ui, &label) + s(12);
            if cx + w > ar.right - s(6) {
                break;
            }
            let r = gfx::rc(cx, ar.top + s(4), cx + w, ar.bottom - s(4));
            // the page itself leads nowhere: it opens the path as text
            let hot = if page == self.page && self.query.trim().is_empty() { Hot::Address } else { Hot::Nav(page) };
            if self.hover.as_ref() == Some(&hot) && hot != Hot::Address {
                gfx::round_fill(dc, &r, s(4), t.hover);
            }
            gfx::text(dc, &label, &r, t.text, self.fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS);
            self.spots.push((r, hot.clone(), Zone::Top));
            hots.push((r, hot));
            cx += w;
            if i + 1 < n {
                gfx::glyph(dc, self.fonts.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(cx, ar.top, s(16), gfx::height(&ar)), t.dim);
                cx += s(18);
            }
        }
        // search box
        let sr2 = self.r_search;
        gfx::round_fill(dc, &sr2, s(5), t.input);
        let focused = unsafe { GetFocus() } == self.search;
        gfx::round_frame(dc, &sr2, s(5), if focused { t.accent } else { t.border });
        gfx::glyph(dc, self.fonts.icon_sm, gfx::g::SEARCH, &gfx::rcw(sr2.left + s(6), sr2.top, s(24), gfx::height(&sr2)), t.dim);
        // ---- scrollbar
        self.scroll.set(content_h, gfx::height(&cr));
        self.scroll.draw(dc, &self.r_track, &t, self.dpi);
        self.hots = hots;
        if let Some((zone, hot)) = self.focus.clone() {
            if let Some((r, _, _)) = self.spots.iter().find(|(_, h, z)| *z == zone && *h == hot) {
                if self.keys && unsafe { GetFocus() } == self.hwnd {
                    let clip = match zone {
                        Zone::Page => self.r_content,
                        Zone::Side => gfx::rc(self.r_side.left, self.r_side.top, self.r_side.right, foot),
                        Zone::Foot => gfx::rc(self.r_side.left, foot, self.r_side.right, self.r_side.bottom),
                        Zone::Top => self.r_top,
                    };
                    unsafe {
                        let saved = SaveDC(dc);
                        IntersectClipRect(dc, clip.left, clip.top, clip.right, clip.bottom);
                        let outer = gfx::inflate(r, s(2), s(2));
                        gfx::round_frame(dc, &outer, s(5), t.accent);
                        gfx::round_frame(dc, &gfx::inflate(&outer, -s(1).max(1), -s(1).max(1)), s(4), t.accent);
                        RestoreDC(dc, saved);
                    }
                }
            } else {
                self.focus = None;
            }
        }
    }

    fn settings_icon(&self, dc: HDC, name: &'static str, r: &RECT) -> bool {
        let Some(i) = winicons::get(name, sc(20, self.dpi)) else { return false };
        crate::thumbs::draw_in(dc, &i, r, false);
        true
    }
    fn path_icon(&self, dc: HDC, path: &str, r: &RECT) -> bool {
        let Some(i) = icons::cached_path_icon(path).filter(|i| *i >= 0) else { return false };
        icons::draw_centered(dc, i, r, icons::Size::Small);
        true
    }
    /// Windows' color icon of a page in the sidebar. False when it has none (or none was read yet).
    fn nav_icon(&self, dc: HDC, p: &Page, r: &RECT) -> bool {
        !matches!(p, Page::Own(_)) && self.page_icon(dc, p, r, icons::Size::Small)
    }
    /// The same for any page; its category's when it has none of its own.
    fn page_icon(&self, dc: HDC, p: &Page, r: &RECT, size: icons::Size) -> bool {
        let px = match size {
            icons::Size::Small => 20,
            icons::Size::Large => 36,
            icons::Size::Xl => 48,
        };
        let color = |name: &'static str| {
            let Some(i) = winicons::get(name, sc(px, self.dpi)) else { return false };
            crate::thumbs::draw_in(dc, &i, r, false);
            true
        };
        let file = |path: &str| {
            let Some(i) = icons::cached_path_icon(path).filter(|i| *i >= 0) else { return false };
            icons::draw_centered(dc, i, r, size);
            true
        };
        let item = |app: &str| self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app)).map(|i| i.icon);
        let icon = match p {
            Page::Home => return file(&control_exe()),
            Page::SetCat(c) => return engine::catalogue().cats.get(*c).is_some_and(|c| color(winicons::of_group(c.id))),
            Page::Set(k) => return engine::cat_of(k).is_some_and(|c| self.page_icon(dc, &Page::SetCat(c), r, size)),
            Page::Item(app) => item(app),
            Page::SetHome => return color(winicons::SETTINGS_APP),
            Page::Own(i) => return file(&own::areas().get(*i).and_then(|a| apps::of(a.name)?.exe()).unwrap_or_else(exe_path)),
            Page::OwnHome => return file(&exe_path()),
            Page::All => return file(&control_exe()),
            Page::Category(c) => catalog::category_icon(*c),
            Page::Programs => item("Microsoft.ProgramsAndFeatures"),
            Page::System => item("Microsoft.System"),
            Page::Network => item("Microsoft.NetworkAndSharingCenter"),
            Page::Devices => item("Microsoft.DevicesAndPrinters"),
            Page::Power => item("Microsoft.PowerOptions"),
        };
        let Some(i) = icon.filter(|i| *i >= 0) else { return false };
        icons::draw_centered(dc, i, r, size);
        true
    }
    /// The results are on screen instead of the page.
    fn searching(&self) -> bool {
        !self.query.trim().is_empty() && self.page != Page::Programs
    }

    fn draw_page(&self, p: &mut Pen) {
        if self.searching() {
            return self.draw_search(p);
        }
        match &self.page {
            Page::Home => self.draw_home(p),
            Page::Category(c) => self.draw_category(p, *c),
            Page::All => self.draw_all(p),
            Page::Programs => self.draw_programs(p),
            Page::System => self.draw_system(p),
            Page::Network => self.draw_network(p),
            Page::Devices => self.draw_devices(p),
            Page::Power => self.draw_power(p),
            Page::Set(k) => self.draw_set(p, k),
            Page::SetCat(c) => self.draw_set_cat(p, *c),
            Page::SetHome => self.draw_set_home(p),
            Page::OwnHome => self.draw_own_home(p),
            Page::Own(a) => self.draw_own(p, *a),
            Page::Item(app) => self.draw_item(p, app),
        }
    }

    fn view_toggle(&self, p: &mut Pen, y: i32) {
        let s = |v| sc(v, self.dpi);
        let right = p.x + p.w;
        let mut x = right;
        let opts = [(Hot::View(false), tr!("Small icons"), self.page == Page::All && !self.large), (Hot::View(true), tr!("Large icons"), self.page == Page::All && self.large), (Hot::Nav(Page::Home), tr!("Category"), self.page == Page::Home)];
        for (hot, label, on) in opts {
            let w = gfx::measure(p.dc, p.f.ui, label) + s(20);
            x -= w;
            let r = gfx::rcw(x, y, w, s(28));
            if on {
                gfx::round_fill(p.dc, &r, s(4), p.t.sel);
            } else if p.hover.as_ref() == Some(&hot) {
                gfx::round_fill(p.dc, &r, s(4), p.t.hover);
            }
            gfx::text(p.dc, label, &r, p.t.text, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            p.hots.push((r, hot));
            x -= s(4);
        }
        let w = gfx::measure(p.dc, p.f.ui, tr!("View by:")) + s(8);
        gfx::label(p.dc, tr!("View by:"), &gfx::rcw(x - w, y, w, s(28)), p.t.dim, p.f.ui);
    }

    fn draw_home(&self, p: &mut Pen) {
        let s = |v| sc(v, self.dpi);
        let top = p.y;
        p.title(tr!("Adjust your computer's settings"));
        self.view_toggle(p, top);
        p.gap(8);
        let pad = s(16);
        let tx = pad + s(48) + pad;
        let gap = s(12);
        let cols = if p.w > s(620) { 2 } else { 1 };
        let w = (p.w - gap * (cols - 1)) / cols;
        for row in CATEGORIES.chunks(cols as usize) {
            let h = s(52) + row.iter().map(|c| c.links.len()).max().unwrap_or(0) as i32 * s(26);
            for (i, c) in row.iter().enumerate() {
                let r = gfx::rcw(p.x + i as i32 * (w + gap), p.y, w, h);
                self.home_card(p, &r, c.name, c.glyph, Page::Category(c.id));
                let mut y = r.top + s(42);
                for (label, spec) in c.links {
                    y = p.task(r.left + tx, y, w - tx - pad, label, Hot::Act(catalog::parse_spec(spec)));
                }
            }
            p.y += h + gap;
        }
        if self.items.is_empty() && self.items_loading {
            p.para(tr!("Loading Control Panel items..."), p.t.dim);
        }
    }
    /// The categories of the Settings app, each with its first pages.
    fn draw_set_home(&self, p: &mut Pen) {
        let s = |v| sc(v, self.dpi);
        p.title(tr!("Settings"));
        let cats: Vec<_> = engine::catalogue().cats.iter().enumerate().map(|(i, c)| (i, c.glyph, self.set_pages(i))).collect();
        let (gap, pad) = (s(12), s(16));
        let cols = if p.w > s(620) { 2 } else { 1 };
        let w = (p.w - gap * (cols - 1)) / cols;
        for row in cats.chunks(cols as usize) {
            let h = s(52) + row.iter().map(|c| c.2.len().min(4)).max().unwrap_or(0) as i32 * s(26);
            for (n, (i, glyph, pages)) in row.iter().enumerate() {
                let r = gfx::rcw(p.x + n as i32 * (w + gap), p.y, w, h);
                self.home_card(p, &r, &self.page_title(&Page::SetCat(*i)), *glyph, Page::SetCat(*i));
                let mut y = r.top + s(42);
                for (_, title, _, key) in pages.iter().take(4) {
                    y = p.task(r.left + s(80), y, w - s(80) - pad, title, Hot::Nav(Page::Set((*key).into())));
                }
            }
            p.y += h + gap;
        }
    }
    /// A category on the home page: its icon and name, which open it. The tasks go below the name.
    fn home_card(&self, p: &mut Pen, r: &RECT, name: &str, glyph: char, page: Page) {
        let s = |v| sc(v, self.dpi);
        p.card(r, false);
        let hot = Hot::Nav(page.clone());
        // (beside the icon, which is taller than it)
        let top = gfx::rc(r.left + s(74), r.top + s(4), r.right - s(4), r.top + s(42));
        let hov = p.hover.as_ref() == Some(&hot);
        if hov {
            gfx::round_fill(p.dc, &top, s(4), p.t.hover);
        }
        let ir = gfx::rcw(r.left + s(16), r.top + s(10), s(48), s(48));
        if !self.page_icon(p.dc, &page, &ir, icons::Size::Xl) {
            p.plate(glyph, &ir);
        }
        gfx::label(p.dc, name, &gfx::rc(r.left + s(82), top.top, top.right - s(28), top.bottom), p.head(), p.f.title);
        gfx::glyph(p.dc, p.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rc(top.right - s(28), top.top, top.right, top.bottom), p.t.dim);
        p.hots.push((top, hot.clone()));
        p.hots.push((ir, hot));
    }

    fn draw_category(&self, p: &mut Pen, cat: u8) {
        let s = |v| sc(v, self.dpi);
        p.title(catalog::category_name(cat));
        let items: Vec<&CpItem> = self.items.iter().filter(|i| i.cats.contains(&cat)).collect();
        if items.is_empty() {
            p.para(if self.items_loading { tr!("Loading...") } else { tr!("No items in this category.") }, p.t.dim);
        }
        for it in items {
            let tasks: Vec<(String, Hot)> = catalog::tasks_of(&it.app).into_iter().filter(|(_, a)| a != &it.action).map(|(l, a)| (l.to_string(), Hot::Act(a))).collect();
            let (tx, tw) = (p.x + s(56), p.w - s(72));
            let th = if tasks.is_empty() { 0 } else { p.tasks_height(tasks.len(), tw) + s(8) };
            let r = gfx::rcw(p.x, p.y, p.w, s(48) + th);
            let hot = Hot::Act(it.action.clone());
            p.card(&r, false);
            let top = gfx::rcw(r.left, r.top, p.w, s(48));
            if p.hover.as_ref() == Some(&hot) {
                gfx::round_fill(p.dc, &gfx::inflate(&top, -s(4), -s(4)), s(4), p.t.hover);
            }
            let ir = gfx::rcw(r.left + s(12), r.top + s(8), s(32), s(32));
            if it.icon >= 0 {
                icons::draw_centered(p.dc, it.icon, &ir, icons::Size::Large);
            } else {
                p.plate(gfx::g::SETTINGS, &ir);
            }
            gfx::label(p.dc, &it.name, &gfx::rc(tx + s(4), top.top, top.right - s(48), top.bottom), p.head(), p.f.bold);
            gfx::glyph(p.dc, p.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(top.right - s(42), top.top, s(32), s(48)), p.t.dim);
            p.hots.push((top, hot));
            // (their text below the name, whatever is before it)
            let back = if p.look == CLASSIC { -s(2) } else { s(16) };
            p.tasks(tx - back, top.bottom - s(4), tw + back, tasks);
            p.y = r.bottom;
        }
    }

    fn item_grid(&self, p: &mut Pen, items: &[&CpItem], large: bool) {
        let s = |v| sc(v, self.dpi);
        let (cw, ch) = if large { (s(250), s(48)) } else { (s(230), s(28)) };
        let pad = s(8);
        let cols = ((p.w - 2 * pad) / cw).max(1);
        let cw = (p.w - 2 * pad) / cols;
        let rows = (items.len() as i32 + cols - 1) / cols;
        p.card(&gfx::rcw(p.x, p.y, p.w, rows * ch + 2 * pad), false);
        for (i, it) in items.iter().enumerate() {
            let x = p.x + pad + (i as i32 % cols) * cw;
            let y = p.y + pad + (i as i32 / cols) * ch;
            let r = gfx::rcw(x, y, cw - s(6), ch - s(4));
            let hot = Hot::Act(it.action.clone());
            if y + ch < p.clip.top || y > p.clip.bottom {
                p.hots.push((r, hot));
                continue;
            }
            if p.hover.as_ref() == Some(&hot) {
                gfx::round_fill(p.dc, &r, s(4), p.t.hover);
            }
            let size = if large { icons::Size::Large } else { icons::Size::Small };
            let ip = icons::px(size);
            if it.icon >= 0 {
                icons::draw(p.dc, it.icon, r.left + s(6), (r.top + r.bottom - ip) / 2, size);
            } else {
                gfx::glyph(p.dc, if large { p.f.icon_lg } else { p.f.icon }, gfx::g::SETTINGS, &gfx::rcw(r.left + s(6), r.top, ip, gfx::height(&r)), p.t.accent);
            }
            gfx::label(p.dc, &it.name, &gfx::rc(r.left + s(12) + ip, r.top, r.right - s(4), r.bottom), p.t.text, p.f.ui);
            p.hots.push((r, hot));
        }
        p.y += rows * ch + 2 * pad;
    }

    fn draw_all(&self, p: &mut Pen) {
        let top = p.y;
        p.title(tr!("All Control Panel Items"));
        self.view_toggle(p, top);
        p.gap(8);
        if self.items.is_empty() {
            p.para(if self.items_loading { tr!("Loading...") } else { tr!("No items found.") }, p.t.dim);
            return;
        }
        let items: Vec<&CpItem> = self.items.iter().collect();
        self.item_grid(p, &items, self.large);
    }

    fn draw_search(&self, p: &mut Pen) {
        let q = self.query.to_lowercase();
        let words: Vec<&str> = q.split_whitespace().collect();
        let matches = |hay: &str| {
            let h = hay.to_lowercase();
            words.iter().all(|w| h.contains(w))
        };
        p.title(&tf!("Search results for \"{0}\"", self.query.trim()));
        let mine: Vec<Found> = own::matches(&words)
            .into_iter()
            .map(|(name, on, i)| Found { name: name.into(), on: if on.is_empty() { tr!("Rustify My Windows").into() } else { tf!("Rustify My Windows  ›  {0}", on) }, icon: FoundIcon::Glyph(own::areas()[i].glyph), hot: Hot::Nav(Page::Own(i)) })
            .chain(plugins::found(&matches))
            .collect();
        let (settings, whole) = pages::matches(&words);
        let settings: Vec<Found> = settings
            .into_iter()
            .map(|(name, on, key)| {
                let page = Page::Set(key.into());
                let cat = engine::cat_of(key).map(|c| self.page_title(&Page::SetCat(c))).unwrap_or_default();
                Found { name, on: if on.is_empty() { cat } else { format!("{cat}  \u{203a}  {on}") }, icon: FoundIcon::Page(page.clone()), hot: Hot::Nav(page) }
            })
            .collect();
        // the items of the Control Panel, then what can be done in them
        let mut rest: Vec<Found> = self
            .items
            .iter()
            .filter(|i| matches(&format!("{} {} {}", i.name, i.tip, i.app)))
            .map(|i| Found { name: i.name.clone(), on: if i.tip == i.name { String::new() } else { i.tip.clone() }, icon: FoundIcon::Item(i.icon), hot: Hot::Act(i.action.clone()) })
            .collect();
        let mut add = |label: &str, on: String, icon: i32, spec: &str| {
            let hot = Hot::Act(catalog::parse_spec(spec));
            if matches(&format!("{label} {on}")) && !rest.iter().any(|f| f.name == label || f.hot == hot) {
                rest.push(Found { name: label.into(), on, icon: FoundIcon::Item(icon), hot });
            }
        };
        for (app, label, spec) in catalog::TASKS {
            let it = self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app));
            add(label, it.map_or_else(|| app.trim_start_matches("Microsoft.").to_string(), |i| i.name.clone()), it.map_or(-1, |i| i.icon), spec);
        }
        for c in CATEGORIES.iter() {
            for (label, spec) in c.links {
                add(label, c.name.into(), catalog::category_icon(c.id).unwrap_or(-1), spec);
            }
        }
        let none = mine.is_empty() && settings.is_empty() && rest.is_empty();
        self.found(p, tr!("Rustify My Windows"), mine);
        self.found(p, tr!("Settings"), settings);
        self.found(p, tr!("Control Panel"), rest);
        if !whole || self.items_loading {
            p.gap(6);
            p.para(tr!("Still looking..."), p.t.dim);
        } else if none {
            p.para(tr!("No results. Try different words."), p.t.dim);
        }
    }
    /// A group of results, the first ones unless all are asked for.
    fn found(&self, p: &mut Pen, group: &'static str, mut v: Vec<Found>) {
        const FEW: usize = 8;
        if v.is_empty() {
            return;
        }
        let n = v.len();
        p.section(&format!("{group}  ({n})"));
        if n > FEW + 1 && !self.all_found.contains(&group) {
            v.truncate(FEW);
        }
        let s = |v| sc(v, self.dpi);
        let few = v.len() < n;
        for f in v {
            let r = gfx::rcw(p.x, p.y, p.w, s(46));
            p.y = r.bottom;
            if r.bottom < p.clip.top || r.top > p.clip.bottom {
                p.hots.push((r, f.hot));
                continue;
            }
            p.card(&r, p.hover.as_ref() == Some(&f.hot));
            let ir = gfx::rcw(r.left + s(12), r.top + s(8), s(30), s(30));
            match &f.icon {
                FoundIcon::Page(page) if self.page_icon(p.dc, page, &ir, icons::Size::Small) => {}
                FoundIcon::Item(i) if *i >= 0 => icons::draw_centered(p.dc, *i, &ir, icons::Size::Small),
                FoundIcon::Glyph(g) => p.plate(*g, &ir),
                _ => p.plate(gfx::g::SETTINGS, &ir),
            }
            let (x, right) = (r.left + s(54), r.right - s(44));
            if f.on.is_empty() {
                gfx::label(p.dc, &f.name, &gfx::rc(x, r.top, right, r.bottom), p.t.text, p.f.ui);
            } else {
                gfx::label(p.dc, &f.name, &gfx::rc(x, r.top + s(4), right, r.top + s(25)), p.t.text, p.f.ui);
                gfx::label(p.dc, &f.on, &gfx::rc(x, r.top + s(24), right, r.bottom - s(4)), p.t.dim, p.f.small);
            }
            gfx::glyph(p.dc, p.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(r.right - s(42), r.top, s(32), s(46)), p.t.dim);
            p.hots.push((r, f.hot));
        }
        if few {
            p.nav_row(&tf!("Show all {0}", n), "", 0, Hot::More(group));
        }
    }

    fn draw_item(&self, p: &mut Pen, app: &str) {
        let it = self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app));
        p.title(&self.page_title(&Page::Item(app.to_string())));
        if let Some(it) = it {
            if !it.tip.is_empty() && it.tip != it.name {
                p.para(&it.tip, p.t.dim);
            }
        }
        p.para(tr!("In Windows this page is part of Windows Explorer. Rusty Explorer opens its tasks directly:"), p.t.text);
        for (label, a) in catalog::tasks_of(app) {
            p.nav_row(label, "", 0, Hot::Act(a));
        }
        if let Some(it) = it.filter(|i| !i.parsing.is_empty() && i.hosted) {
            p.section(tr!("In Windows Explorer"));
            p.nav_row(tr!("Open the classic page"), tr!("The full page is only available in Explorer, which starts for it"), 0, Hot::Act(Action::Explorer(it.parsing.clone())));
        }
    }

    // ---- programs
    fn draw_programs(&self, p: &mut Pen) {
        let s = |v| sc(v, self.dpi);
        p.title(tr!("Uninstall or change a program"));
        p.para(tr!("To uninstall a program, select it from the list and then click Uninstall, Change, or Repair."), p.t.dim);
        let links = vec![
            (tr!("View installed updates").to_string(), Hot::Act(catalog::parse_spec("uri:ms-settings:windowsupdate-history"))),
            (tr!("Turn Windows features on or off").to_string(), Hot::Act(catalog::parse_spec("run:optionalfeatures.exe"))),
            (tr!("Installed apps (Settings)").to_string(), Hot::Act(catalog::parse_spec("uri:ms-settings:appsfeatures"))),
            (tr!("Refresh").to_string(), Hot::Refresh),
        ];
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(progs) = &self.programs else {
            p.para(tr!("Loading installed programs..."), p.t.dim);
            return;
        };
        // toolbar
        let bar_y = p.y;
        let mut x = p.x;
        if let Some(sel) = self.selected_program() {
            let mut btns: Vec<(&str, Hot)> = Vec::new();
            let un = sysdata::command_for(sel, Verb::Uninstall, |_| false).is_some();
            let ch = sysdata::command_for(sel, Verb::Change, |_| false).is_some();
            let rp = sysdata::command_for(sel, Verb::Repair, |_| false).is_some();
            if un {
                btns.push((if ch || sel.msi.is_some() { tr!("Uninstall") } else { "Uninstall/Change" }, Hot::Verb(Verb::Uninstall)));
            }
            if ch {
                btns.push((tr!("Change"), Hot::Verb(Verb::Change)));
            }
            if rp {
                btns.push((tr!("Repair"), Hot::Verb(Verb::Repair)));
            }
            if !sel.location.is_empty() {
                btns.push((tr!("Open install location"), Hot::Location));
            }
            for (label, hot) in btns {
                let w = gfx::measure(p.dc, p.f.ui, label) + s(28);
                let r = gfx::rcw(x, bar_y, w, s(32));
                let hov = p.hover.as_ref() == Some(&hot);
                gfx::round_fill(p.dc, &r, s(4), if hov { p.t.hover } else { p.t.surface });
                gfx::round_frame(p.dc, &r, s(4), p.t.border);
                gfx::text(p.dc, label, &r, p.t.text, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
                p.hots.push((r, hot));
                x = r.right + s(8);
            }
        } else {
            gfx::label(p.dc, tr!("Select a program to uninstall, change or repair it."), &gfx::rcw(x, bar_y, p.w / 2, s(32)), p.t.dim, p.f.ui);
        }
        let total: u64 = self.prog_view.iter().map(|&i| progs[i].size_kb).sum();
        let summary = tf!("{0} programs   Total size: {1}", self.prog_view.len(), fmt_size(total * 1024));
        gfx::text(p.dc, &summary, &gfx::rc(p.x, bar_y, p.x + p.w, bar_y + s(32)), p.t.dim, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
        p.y = bar_y + s(42);
        // columns
        let (wd, wsz, wv) = (s(100), s(84), s(130));
        let rem = (p.w - wd - wsz - wv).max(s(240));
        let wp = rem * 36 / 100;
        let wn = rem - wp;
        let cols: [(&str, i32, bool); 5] = [(tr!("Name"), wn, false), (tr!("Publisher"), wp, false), (tr!("Installed On"), wd, false), (tr!("Size"), wsz, true), (tr!("Version"), wv, false)];
        let header_y = p.y;
        let hh = s(30);
        let rh = s(30);
        p.y += hh;
        let ip = icons::px(icons::Size::Small);
        for (n, &pi) in self.prog_view.iter().enumerate() {
            let y = p.y + n as i32 * rh;
            if y + rh < p.clip.top || y > p.clip.bottom {
                p.hots.push((gfx::rc(p.x, y, p.x + p.w, y + rh), Hot::Row(pi)));
                continue;
            }
            let pr = &progs[pi];
            let r = gfx::rc(p.x, y, p.x + p.w, y + rh);
            let hot = Hot::Row(pi);
            if self.prog_sel == Some(pi) {
                gfx::round_fill(p.dc, &r, s(4), if p.hover.as_ref() == Some(&hot) { p.t.sel_hover } else { p.t.sel });
            } else if p.hover.as_ref() == Some(&hot) {
                gfx::round_fill(p.dc, &r, s(4), p.t.hover);
            }
            let mut cx = p.x;
            let vals = [pr.name.clone(), pr.publisher.clone(), sysdata::fmt_ymd(pr.date), if pr.size_kb > 0 { fmt_size(pr.size_kb * 1024) } else { String::new() }, pr.version.clone()];
            for (ci, (_, w, right)) in cols.iter().enumerate() {
                let mut tr = gfx::rc(cx + s(8), y, cx + w - s(8), y + rh);
                if ci == 0 {
                    if pr.icon >= 0 {
                        icons::draw(p.dc, pr.icon, tr.left, y + (rh - ip) / 2, icons::Size::Small);
                    } else {
                        gfx::glyph(p.dc, p.f.icon_sm, gfx::g::APPS, &gfx::rcw(tr.left, y, ip, rh), p.t.dim);
                    }
                    tr.left += ip + s(8);
                }
                let col = if ci == 0 { p.t.text } else { p.t.dim };
                gfx::text(p.dc, &vals[ci], &tr, col, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | if *right { DT_RIGHT } else { 0 });
                cx += w;
            }
            p.hots.push((r, hot));
        }
        p.y += self.prog_view.len() as i32 * rh;
        if self.prog_view.is_empty() {
            p.para(if self.query.is_empty() { tr!("No programs found.") } else { tr!("No programs match your search.") }, p.t.dim);
        }
        // sticky header
        let hy = header_y.max(p.clip.top);
        let hr = gfx::rc(p.x - s(4), hy, p.x + p.w + s(4), hy + hh);
        gfx::fill(p.dc, &hr, p.t.bg);
        gfx::hline(p.dc, p.x, p.x + p.w, hy + hh - 1, p.t.border);
        let mut cx = p.x;
        for (ci, (label, w, right)) in cols.iter().enumerate() {
            let r = gfx::rc(cx, hy, cx + w, hy + hh);
            let hot = Hot::Sort(ci as u8);
            if p.hover.as_ref() == Some(&hot) {
                gfx::fill(p.dc, &r, p.t.hover);
            }
            let tr = gfx::rc(cx + s(8), hy, cx + w - s(8), hy + hh);
            gfx::text(p.dc, label, &tr, p.t.dim, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | if *right { DT_RIGHT } else { 0 });
            if self.prog_sort.0 == ci as u8 {
                let ch = if self.prog_sort.1 { gfx::g::CHEVRON_UP } else { gfx::g::CHEVRON_DOWN };
                let lw = gfx::measure(p.dc, p.f.ui, label);
                let ax = if *right { tr.right - lw - s(20) } else { tr.left + lw + s(4) };
                gfx::glyph(p.dc, p.f.icon_sm, ch, &gfx::rcw(ax, hy, s(16), hh), p.t.dim);
            }
            if ci > 0 {
                gfx::vline(p.dc, cx, hy + s(6), hy + hh - s(6), p.t.border);
            }
            p.hots.push((r, hot));
            cx += w;
        }
    }

    // ---- system
    fn draw_system(&self, p: &mut Pen) {
        p.title(tr!("View basic information about your computer"));
        let links: Vec<(String, Hot)> = [
            (tr!("Device Manager"), "run:mmc.exe devmgmt.msc"),
            (tr!("Remote settings"), "run:SystemPropertiesRemote.exe"),
            (tr!("System protection"), "run:SystemPropertiesProtection.exe"),
            (tr!("Advanced system settings"), "run:SystemPropertiesAdvanced.exe"),
            (tr!("About (Settings)"), "uri:ms-settings:about"),
        ]
        .iter()
        .map(|(l, s)| (l.to_string(), Hot::Act(catalog::parse_spec(s))))
        .collect();
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(si) = &self.sys else {
            p.para(tr!("Loading..."), p.t.dim);
            return;
        };
        p.heading(tr!("Windows edition"));
        p.kv(tr!("Edition"), &si.edition);
        if !si.display_version.is_empty() {
            p.kv(tr!("Version"), &si.display_version);
        }
        p.kv(tr!("OS build"), &si.build);
        if !si.owner.is_empty() {
            p.kv(tr!("Registered to"), &si.owner);
        }
        p.heading(tr!("System"));
        p.kv(tr!("Processor"), &si.processor);
        p.kv(tr!("Logical processors"), &si.cores.to_string());
        let ram = if si.ram_installed > 0 { tf!("{0} ({1} usable)", fmt_size(si.ram_installed), fmt_size(si.ram_usable)) } else { fmt_size(si.ram_usable) };
        p.kv(tr!("Installed RAM"), &ram);
        p.kv(tr!("System type"), &si.system_type);
        p.heading(tr!("Computer name, domain, and workgroup settings"));
        p.kv(tr!("Computer name"), &si.computer);
        p.kv(tr!("Full computer name"), &si.full_name);
        if !si.join_kind.is_empty() {
            p.kv(if si.join_kind == "Domain" { tr!("Domain") } else { tr!("Workgroup") }, &si.join_name);
        }
        p.nav_row(tr!("Change settings"), "", 0, Hot::Act(catalog::parse_spec("run:SystemPropertiesComputerName.exe")));
        p.heading(tr!("Windows activation"));
        p.kv(tr!("Status"), &si.activation);
        if !si.product_id.is_empty() {
            p.kv(tr!("Product ID"), &si.product_id);
        }
        p.nav_row(tr!("Change product key"), "", 0, Hot::Act(catalog::parse_spec("uri:ms-settings:activation")));
    }

    // ---- network
    fn draw_network(&self, p: &mut Pen) {
        p.title(tr!("View your basic network information and set up connections"));
        let links: Vec<(String, Hot)> = vec![
            (tr!("Change adapter settings").into(), Hot::Act(catalog::parse_spec("uri:ms-settings:network-advancedsettings"))),
            (tr!("Network & internet settings").into(), Hot::Act(catalog::parse_spec("uri:ms-settings:network"))),
            (tr!("Network Connections (classic)").into(), Hot::Act(Action::Explorer(format!("::{}", catalog::CLSID_CONNECTIONS)))),
            (tr!("Internet Options").into(), Hot::Act(catalog::parse_spec("cpl:inetcpl.cpl"))),
            (tr!("Windows Defender Firewall").into(), Hot::Act(catalog::parse_spec("uri:windowsdefender://network"))),
            (tr!("Troubleshoot problems").into(), Hot::Act(catalog::parse_spec("uri:ms-settings:troubleshoot"))),
            (tr!("Refresh").into(), Hot::Refresh),
        ];
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(ni) = &self.net else {
            p.para(tr!("Loading..."), p.t.dim);
            return;
        };
        p.heading(tr!("View your active networks"));
        if ni.networks.is_empty() {
            p.para(tr!("You are currently not connected to any networks."), p.t.dim);
        }
        for n in &ni.networks {
            p.sub_heading(&n.name, &n.category);
            p.kv(tr!("Access type"), &n.access);
            p.kv(tr!("Connections"), &n.adapters.join(", "));
            p.gap(6);
        }
        p.heading(tr!("Network adapters"));
        for a in &ni.adapters {
            p.sub_heading(&a.name, if a.up { tr!("Connected") } else { tr!("Disconnected") });
            p.kv(tr!("Description"), &a.description);
            p.kv(tr!("Type"), &a.kind);
            if a.up {
                let sp = sysdata::fmt_speed(a.speed);
                if !sp.is_empty() {
                    p.kv(tr!("Speed"), &sp);
                }
                if !a.ipv4.is_empty() {
                    p.kv("IPv4 address", &a.ipv4.join(", "));
                }
                if !a.ipv6.is_empty() {
                    p.kv("IPv6 address", &a.ipv6.join("\n"));
                }
                if !a.gateways.is_empty() {
                    p.kv(tr!("Default gateway"), &a.gateways.join(", "));
                }
                if !a.dns.is_empty() {
                    p.kv(tr!("DNS servers"), &a.dns.join(", "));
                }
            }
            if !a.mac.is_empty() {
                p.kv(tr!("Physical address"), &a.mac);
            }
            p.gap(6);
        }
    }

    // ---- devices
    fn tile(&self, p: &mut Pen, i: usize, glyph: char, name: &str, sub: &str, hot: Hot) {
        let s = |v| sc(v, self.dpi);
        let cols = (p.w / s(260)).max(1);
        let tw = (p.w + s(8)) / cols;
        let x = p.x + (i as i32 % cols) * tw;
        let y = p.y + (i as i32 / cols) * s(64);
        let r = gfx::rcw(x, y, tw - s(8), s(56));
        p.card(&r, p.hover.as_ref() == Some(&hot));
        p.plate(glyph, &gfx::rcw(r.left + s(8), r.top + s(10), s(36), s(36)));
        gfx::label(p.dc, name, &gfx::rc(r.left + s(52), r.top + s(6), r.right - s(4), r.top + s(28)), p.t.text, p.f.ui);
        gfx::label(p.dc, sub, &gfx::rc(r.left + s(52), r.top + s(28), r.right - s(4), r.bottom - s(4)), p.t.dim, p.f.small);
        p.hots.push((r, hot));
    }
    fn tiles_height(&self, p: &Pen, n: usize) -> i32 {
        let s = |v| sc(v, self.dpi);
        let cols = (p.w / s(260)).max(1) as usize;
        (n.div_ceil(cols)) as i32 * s(64)
    }
    fn draw_devices(&self, p: &mut Pen) {
        p.title(tr!("Devices and Printers"));
        let links: Vec<(String, Hot)> = [
            (tr!("Add a device"), "uri:ms-settings:bluetooth"),
            ("Printers & scanners", "uri:ms-settings:printers"),
            (tr!("Device Manager"), "run:mmc.exe devmgmt.msc"),
            (tr!("Mouse settings"), "cpl:main.cpl"),
            (tr!("Sound"), "cpl:mmsys.cpl"),
        ]
        .iter()
        .map(|(l, s)| (l.to_string(), Hot::Act(catalog::parse_spec(s))))
        .chain(std::iter::once((tr!("Refresh").to_string(), Hot::Refresh)))
        .collect();
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(di) = &self.dev else {
            p.para(tr!("Loading..."), p.t.dim);
            return;
        };
        p.heading(&tf!("Printers ({0})", di.printers.len()));
        if di.printers.is_empty() {
            p.para(tr!("No printers are installed."), p.t.dim);
        }
        for (i, pr) in di.printers.iter().enumerate() {
            let sub = if pr.default { format!("Default  \u{2022}  {}", pr.status) } else if pr.jobs > 0 { format!("{}  \u{2022}  {} documents", pr.status, pr.jobs) } else { pr.status.clone() };
            self.tile(p, i, '\u{E749}', &pr.name, &sub, Hot::Printer(i));
        }
        p.y += self.tiles_height(p, di.printers.len());
        for (class, heading) in sysdata::DEVICE_CLASSES {
            let devs: Vec<(usize, &sysdata::Device)> = di.devices.iter().enumerate().filter(|(_, d)| d.class.eq_ignore_ascii_case(class)).collect();
            if devs.is_empty() {
                continue;
            }
            p.heading(&format!("{heading} ({})", devs.len()));
            let glyph = match class {
                "Monitor" => '\u{E7F4}',
                "Keyboard" => '\u{E765}',
                "Mouse" => '\u{E962}',
                "AudioEndpoint" => '\u{E767}',
                "Bluetooth" => '\u{E702}',
                "Camera" | "Image" => '\u{E722}',
                "WPD" => '\u{E8EA}',
                _ => '\u{E772}',
            };
            for (n, (i, d)) in devs.iter().enumerate() {
                self.tile(p, n, glyph, &d.name, tr!("Properties"), Hot::Device(*i));
            }
            p.y += self.tiles_height(p, devs.len());
        }
    }

    // ---- power
    fn draw_power(&self, p: &mut Pen) {
        let s = |v| sc(v, self.dpi);
        p.title(tr!("Choose or customize a power plan"));
        p.para(tr!("A power plan is a collection of hardware and system settings (like display brightness, sleep, etc.) that manages how your computer uses power."), p.t.dim);
        let links: Vec<(String, Hot)> = [
            (tr!("Change advanced power settings"), "cpl:powercfg.cpl,,3"),
            (tr!("Power & sleep settings"), "uri:ms-settings:powersleep"),
            (tr!("Choose what the power buttons do"), "uri:ms-settings:powersleep"),
            (tr!("Battery saver"), "uri:ms-settings:batterysaver"),
        ]
        .iter()
        .map(|(l, s)| (l.to_string(), Hot::Act(catalog::parse_spec(s))))
        .collect();
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(pi) = &self.power else {
            p.para(tr!("Loading..."), p.t.dim);
            return;
        };
        p.heading(tr!("Power plans"));
        if pi.plans.is_empty() {
            p.para(tr!("No power plans are available."), p.t.dim);
        }
        for (i, (_, name, active)) in pi.plans.iter().enumerate() {
            let r = gfx::rcw(p.x, p.y, p.w, s(44));
            let hot = Hot::Plan(i);
            p.card(&r, p.hover.as_ref() == Some(&hot) && !active);
            let c = gfx::rcw(r.left + s(12), r.top + s(13), s(18), s(18));
            gfx::round_frame(p.dc, &c, s(9), if *active { p.t.accent } else { p.t.dim });
            if *active {
                gfx::round_fill(p.dc, &gfx::inflate(&c, -s(4), -s(4)), s(5), p.t.accent);
            }
            gfx::label(p.dc, name, &gfx::rc(r.left + s(40), r.top, r.right - s(110), r.bottom), p.t.text, if *active { p.f.bold } else { p.f.ui });
            if *active {
                gfx::text(p.dc, tr!("Active"), &gfx::rc(r.left, r.top, r.right - s(16), r.bottom), p.t.dim, p.f.small, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
            }
            p.hots.push((r, hot));
            p.y = r.bottom;
        }
    }

    // ------------------------------------------------------------------ messages
    fn on_key(&mut self, vk: u32) -> bool {
        let ctrl = key_down(VK_CONTROL);
        let shift = key_down(VK_SHIFT);
        if matches!(vk, VK_LEFT | VK_RIGHT | VK_PRIOR | VK_NEXT) {
            if let Some((_, h)) = self.focus.clone() {
                if matches!(h, Hot::Native(_, true) | Hot::Set(_, pages::Op::Slide)) {
                    let d = if matches!(vk, VK_LEFT | VK_PRIOR) { -1.0 } else { 1.0 };
                    self.slider_step(&h, d * if matches!(vk, VK_PRIOR | VK_NEXT) { 0.20 } else { 0.05 });
                    return true;
                }
            }
        }
        match vk {
            VK_TAB => self.move_focus(shift),
            VK_F6 => {
                let zone = self.focus.as_ref().map(|f| f.0);
                let next = if zone == Some(Zone::Side) { Zone::Page } else { Zone::Side };
                let hot = if next == Zone::Side { self.side_start() } else { self.stops(Zone::Page).first().map(|x| x.1.clone()) };
                if let Some(h) = hot { self.set_focus_hot(next, h); }
            }
            0x53 | 0x45 | 0x46 if ctrl => unsafe {
                self.focus = None;
                self.keys = true;
                SetFocus(self.search);
                SendMessageW(self.search, EM_SETSEL, 0, -1);
            },
            VK_F3 => unsafe {
                self.focus = None;
                self.keys = true;
                SetFocus(self.search);
                SendMessageW(self.search, EM_SETSEL, 0, -1);
            },
            VK_BACK => self.go_back(),
            0x4C if ctrl => self.edit_address(),
            VK_F4 => self.edit_address(),
            VK_F5 => self.refresh(),
            VK_RETURN | VK_SPACE => self.press_focus(vk == VK_RETURN),
            VK_APPS => self.focus_menu(),
            VK_UP | VK_DOWN if self.page == Page::Programs && self.focus.as_ref().is_none_or(|f| f.0 == Zone::Page) && !self.prog_view.is_empty() => {
                let pos = self.prog_sel.and_then(|s| self.prog_view.iter().position(|&x| x == s));
                let n = self.prog_view.len();
                let np = match (pos, vk) {
                    (None, _) => 0,
                    (Some(p), VK_UP) => p.saturating_sub(1),
                    (Some(p), _) => (p + 1).min(n - 1),
                };
                let h = Hot::Row(self.prog_view[np]);
                self.prog_sel = Some(self.prog_view[np]);
                self.set_focus_hot(Zone::Page, h);
            }
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => self.arrow(vk),
            VK_DELETE if self.page == Page::Programs => self.program_verb(Verb::Uninstall),
            VK_PRIOR => {
                self.scroll.by(-self.scroll.view * 9 / 10);
                invalidate(self.hwnd);
            }
            VK_NEXT => {
                self.scroll.by(self.scroll.view * 9 / 10);
                invalidate(self.hwnd);
            }
            VK_HOME => {
                self.scroll.pos = 0;
                invalidate(self.hwnd);
            }
            VK_END => {
                self.scroll.pos = self.scroll.max();
                invalidate(self.hwnd);
            }
            _ => return false,
        }
        true
    }
}

fn control_exe() -> String {
    expand_env("%SystemRoot%\\System32\\control.exe")
}

/// The icons of the sidebar and the home page, which draw what is loaded by then.
fn load_icons() {
    winicons::load();
    catalog::load_category_icons();
    icons::path_icon_sync(&exe_path());
    icons::path_icon_sync(&control_exe());
    crate::appicons::load();
}

/// A result of the search: what, where, and what a click does.
struct Found {
    name: String,
    on: String,
    icon: FoundIcon,
    hot: Hot,
}
enum FoundIcon {
    Page(Page),
    /// Of the system's image list; -1 = none.
    Item(i32),
    Glyph(char),
}

/// The ways the window can look: its name and what it is like.
pub const LOOKS: [(&str, &str); 3] = [
    ("Forged", "Rusty Explorer's own: panels with colored icons, between the old and the new"),
    ("Classic", "Like the Control Panel: flat pages, headings and links"),
    ("Modern", "Like the Settings app: a card for each setting"),
];
const FORGED: u8 = 0;
const CLASSIC: u8 = 1;
const MODERN: u8 = 2;

/// The section of the sidebar a page is in.
fn section_of(p: &Page) -> usize {
    match p {
        Page::OwnHome | Page::Own(_) => 0,
        Page::SetHome | Page::SetCat(_) | Page::Set(_) => 1,
        _ => 2,
    }
}

/// A line of the sidebar: a section, or a page in one.
struct NavEntry {
    glyph: char,
    label: String,
    page: Page,
    /// The section this is the row of.
    section: Option<usize>,
    /// The title above it, of the group it begins.
    group: &'static str,
}
/// The three sections, with the pages of the open ones.
fn nav_entries(open: &[bool; 3]) -> Vec<NavEntry> {
    let mut v = vec![];
    let head = |glyph: char, label: &str, page: Page, i: usize| NavEntry { glyph, label: label.into(), page, section: Some(i), group: "" };
    let sub = |glyph: char, label: &str, page: Page| NavEntry { glyph, label: label.into(), page, section: None, group: "" };
    v.push(head(gfx::g::SETTINGS, tr!("Rustify My Windows"), Page::OwnHome, 0));
    if open[0] {
        let groups = own::groups();
        for (i, a) in own::areas().iter().enumerate() {
            let group = (1..groups.len()).find(|g| groups[g - 1].1 == i).map_or("", |g| groups[g].0);
            v.push(NavEntry { group, ..sub(a.glyph, crate::i18n::tr(a.name), Page::Own(i)) });
        }
    }
    v.push(head(gfx::g::SETTINGS, tr!("Settings"), Page::SetHome, 1));
    if open[1] {
        v.extend(engine::catalogue().cats.iter().enumerate().map(|(i, c)| sub(c.glyph, &engine::label(c.id).0.unwrap_or_default(), Page::SetCat(i))));
    }
    v.push(head(gfx::g::HOME, tr!("Control Panel"), Page::Home, 2));
    if open[2] {
        v.extend(CATEGORIES.iter().map(|c| sub(c.glyph, crate::i18n::tr(c.name), Page::Category(c.id))));
        v.push(sub('\u{E74C}', tr!("Programs and Features"), Page::Programs));
        v.push(sub('\u{E7F8}', tr!("System"), Page::System));
        v.push(sub(gfx::g::NETWORK, tr!("Network and Sharing Center"), Page::Network));
        v.push(sub('\u{E749}', tr!("Devices and Printers"), Page::Devices));
        v.push(sub(gfx::g::POWER, tr!("Power Options"), Page::Power));
        v.push(sub(gfx::g::APPS, tr!("All Control Panel Items"), Page::All));
    }
    v
}

// ------------------------------------------------------------------ flow layout pen
struct Pen<'a> {
    dc: HDC,
    t: Theme,
    f: &'a Fonts,
    dpi: u32,
    hots: &'a mut Vec<(RECT, Hot)>,
    hover: Option<Hot>,
    x: i32,
    w: i32,
    y: i32,
    clip: RECT,
    /// Width kept free right of the title (view toggle).
    reserve: i32,
    /// How it is drawn: one of `LOOKS`.
    look: u8,
    /// The names of the rows, when somebody collects them.
    names: Option<std::cell::RefCell<Vec<String>>>,
    /// The title has an icon, whose place it leaves in `icon_at`.
    titled: bool,
    icon_at: Option<RECT>,
    /// The rows drawn so far; `finish` puts the outlines around them.
    cards: std::cell::RefCell<Vec<RECT>>,
    sliders: std::cell::RefCell<Vec<(Hot, f64)>>,
}
impl Pen<'_> {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn gap(&mut self, v: i32) {
        self.y += self.s(v);
    }
    fn text_height(&self, s: &str, font: HFONT, w: i32) -> i32 {
        let ws = w_str(crate::i18n::drawn(s));
        let mut r = gfx::rc(0, 0, w.max(1), 0);
        unsafe {
            SelectObject(self.dc, font);
            DrawTextW(self.dc, ws.as_ptr(), ws.len() as i32, &mut r, DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX | DT_EDITCONTROL);
        }
        r.bottom
    }
    /// The color of titles: the accent, quietened.
    fn head(&self) -> COLORREF {
        gfx::blend(self.t.accent, self.t.text, [0.6, 1.0, 0.0][self.look.min(2) as usize])
    }
    /// The radius of corners.
    fn round(&self, v: i32) -> i32 {
        if self.look == CLASSIC { 0 } else { self.s(v) }
    }
    /// Text after a panel keeps some distance from it.
    fn leave(&mut self) {
        if self.cards.borrow().last().is_some_and(|r| r.bottom == self.y) {
            self.gap(10);
        }
    }
    /// The page's name, with its icon.
    fn title(&mut self, s: &str) {
        let s = &*crate::i18n::of(s);
        let h = self.s(40);
        let mut x = self.x;
        if self.titled {
            self.icon_at = Some(gfx::rcw(x, self.y, h, h));
            x += self.s(52);
        }
        gfx::label(self.dc, s, &gfx::rc(x, self.y, self.x + self.w - self.reserve, self.y + h), self.t.text, self.f.big);
        self.y += h + self.s(12);
    }
    fn heading(&mut self, s: &str) {
        self.section(s);
    }
    fn sub_heading(&mut self, s: &str, tag: &str) {
        let s = &*crate::i18n::of(s);
        self.leave();
        let h = self.s(28);
        let w = gfx::measure(self.dc, self.f.bold, s).min(self.w - self.s(160));
        gfx::label(self.dc, s, &gfx::rc(self.x, self.y, self.x + w, self.y + h), self.t.text, self.f.bold);
        if !tag.is_empty() {
            gfx::label(self.dc, tag, &gfx::rc(self.x + w + self.s(12), self.y, self.x + self.w, self.y + h), self.t.dim, self.f.ui);
        }
        self.y += h;
    }
    fn para(&mut self, s: &str, color: COLORREF) {
        let s = &*crate::i18n::of(s);
        if s.is_empty() {
            return;
        }
        self.leave();
        let h = self.text_height(s, self.f.ui, self.w);
        gfx::text(self.dc, s, &gfx::rc(self.x, self.y, self.x + self.w, self.y + h), color, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
        self.y += h + self.s(8);
    }
    /// A name and its value: a low row of a panel.
    fn kv(&mut self, k: &str, v: &str) {
        let (k, v) = (&*crate::i18n::of(k), &*crate::i18n::of(v));
        let (pad, lw) = (self.s(16), self.s(200));
        let vw = self.w - lw - 2 * pad;
        let th = self.text_height(v, self.f.ui, vw).max(self.s(18));
        let r = gfx::rcw(self.x, self.y, self.w, th + self.s(12));
        self.card(&r, false);
        let y = r.top + self.s(6);
        gfx::text(self.dc, k, &gfx::rcw(r.left + pad, y, lw - self.s(8), th), self.t.dim, self.f.ui, DT_SINGLELINE | DT_END_ELLIPSIS);
        gfx::text(self.dc, v, &gfx::rcw(r.left + pad + lw, y, vw, th), self.t.text, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
        self.y = r.bottom;
    }
    /// Something to do, on a line of its own `w` wide; returns the y below it.
    fn task(&mut self, x: i32, y: i32, w: i32, label: &str, hot: Hot) -> i32 {
        let label = &*crate::i18n::of(label);
        let r = gfx::rcw(x, y, w, self.s(26));
        let hov = self.hover.as_ref() == Some(&hot);
        if self.look == CLASSIC {
            let tr = gfx::rcw(r.left + self.s(2), r.top + self.s(2), gfx::measure(self.dc, self.f.ui, label).min(w - self.s(4)), self.s(20));
            gfx::label(self.dc, label, &tr, self.t.accent, self.f.ui);
            if hov {
                gfx::hline(self.dc, tr.left, tr.right, tr.bottom, self.t.accent);
            }
            self.hots.push((tr, hot));
            return r.bottom;
        }
        if hov {
            gfx::round_fill(self.dc, &r, self.s(4), self.t.hover);
        }
        gfx::glyph(self.dc, self.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(r.left, r.top, self.s(20), self.s(26)), self.t.accent);
        gfx::label(self.dc, label, &gfx::rc(r.left + self.s(22), r.top, r.right - self.s(4), r.bottom), if hov { self.head() } else { self.t.text }, self.f.ui);
        self.hots.push((r, hot));
        r.bottom
    }
    fn task_cols(&self, w: i32) -> i32 {
        (w / self.s(230)).clamp(1, 4)
    }
    /// The height `tasks` takes.
    fn tasks_height(&self, n: usize, w: i32) -> i32 {
        (n as i32 + self.task_cols(w) - 1) / self.task_cols(w) * self.s(26)
    }
    /// Tasks in columns.
    fn tasks(&mut self, x: i32, y: i32, w: i32, list: Vec<(String, Hot)>) {
        let cols = self.task_cols(w);
        let cw = w / cols;
        for (i, (label, hot)) in list.into_iter().enumerate() {
            let i = i as i32;
            self.task(x + i % cols * cw, y + i / cols * self.s(26), cw - self.s(6), &label, hot);
        }
    }
    /// What can be done on the page: buttons from left to right, wrapping.
    fn links_flow(&mut self, links: &[(String, Hot)], font: HFONT) {
        self.leave();
        let links: &[(String, Hot)] = &links.iter().map(|(l, h)| (crate::i18n::of(l), h.clone())).collect::<Vec<_>>();
        let rects = self.flow(self.x, self.y, self.w, links, font);
        for (r, (label, hot)) in rects.iter().zip(links) {
            self.button(r, label, hot, font);
        }
        self.y = rects.last().map_or(self.y + self.s(30), |r| r.bottom) + self.s(10);
    }
    /// Where such buttons go in a space `w` wide.
    fn flow(&self, left: i32, mut y: i32, w: i32, links: &[(String, Hot)], font: HFONT) -> Vec<RECT> {
        let (gap, h) = (self.s(6), self.s(30));
        let mut x = left;
        links
            .iter()
            .map(|(label, _)| {
                let bw = (gfx::measure(self.dc, font, label) + self.s(24)).min(w);
                if x > left && x + bw > left + w {
                    x = left;
                    y += h + gap;
                }
                let r = gfx::rcw(x, y, bw, h);
                x = r.right + gap;
                r
            })
            .collect()
    }
    fn button(&mut self, r: &RECT, label: &str, hot: &Hot, font: HFONT) {
        let hov = self.hover.as_ref() == Some(hot);
        gfx::round_fill(self.dc, r, self.round(4), if hov { self.t.hover } else { self.t.input });
        gfx::round_frame(self.dc, r, self.round(4), if hov { self.t.accent } else { self.t.border });
        gfx::text(self.dc, label, r, self.t.text, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS);
        self.hots.push((*r, hot.clone()));
    }
    /// The glyph of something without a picture, on a tinted plate.
    fn plate(&self, glyph: char, r: &RECT) {
        if self.look != FORGED {
            return gfx::glyph(self.dc, self.f.icon, glyph, r, if self.look == CLASSIC { self.t.accent } else { self.t.text });
        }
        gfx::round_fill(self.dc, r, self.s(7), gfx::blend(self.t.accent, self.t.bg, 0.16));
        gfx::glyph(self.dc, self.f.icon, glyph, r, self.head());
    }
    /// Pages to go to, as tiles: (glyph, name, what is there, where).
    fn page_grid(&mut self, pages: Vec<(char, String, String, Hot)>) {
        self.leave();
        let pages: Vec<_> = pages.into_iter().map(|(g, n, d, h)| (g, crate::i18n::of(&n), crate::i18n::of(&d), h)).collect();
        let gap = self.s(8);
        // the Settings app has them one below the other
        let cols = if self.look == MODERN { 1 } else { (self.w / self.s(320)).clamp(1, 3) };
        let gap = if self.look == MODERN { 0 } else { gap };
        let w = (self.w - gap * (cols - 1)) / cols;
        let h = self.s(if pages.iter().any(|p| !p.2.is_empty()) { 76 } else { 56 });
        let n = pages.len() as i32;
        for (i, (glyph, name, desc, hot)) in pages.into_iter().enumerate() {
            let i = i as i32;
            let r = gfx::rcw(self.x + i % cols * (w + gap), self.y + i / cols * (h + gap), w, h);
            self.card(&r, self.hover.as_ref() == Some(&hot));
            let d = self.s(36);
            self.plate(glyph, &gfx::rcw(r.left + self.s(12), r.top + (h - d) / 2, d, d));
            let (x, right) = (r.left + self.s(60), r.right - self.s(10));
            if desc.is_empty() {
                gfx::label(self.dc, &name, &gfx::rc(x, r.top, right, r.bottom), self.t.text, self.f.bold);
            } else {
                let dh = self.text_height(&desc, self.f.small, right - x).min(self.text_height("A\nA", self.f.small, 1000));
                let top = r.top + (h - self.s(22) - dh) / 2;
                gfx::label(self.dc, &name, &gfx::rcw(x, top, right - x, self.s(22)), self.t.text, self.f.bold);
                gfx::text(self.dc, &desc, &gfx::rcw(x, top + self.s(22), right - x, dh), self.t.dim, self.f.small, DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS);
            }
            if self.look == MODERN {
                gfx::glyph(self.dc, self.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(r.right - self.s(42), r.top, self.s(32), h), self.t.dim);
            }
            self.hots.push((r, hot));
        }
        self.y += (n + cols - 1) / cols * (h + gap);
    }
    /// The outlines of the panels: rows that touch make one, with round corners.
    fn finish(&self) {
        if self.look != FORGED {
            return;
        }
        let mut all: Vec<RECT> = vec![];
        for r in self.cards.borrow().iter() {
            match all.last_mut() {
                Some(l) if l.bottom == r.top && l.left == r.left && l.right == r.right => l.bottom = r.bottom,
                _ => all.push(*r),
            }
        }
        for r in &all {
            let (c, k) = (self.s(5), self.s(5) as f32);
            // what the square rows painted outside of the corners
            for y in 0..c {
                let dy = k - y as f32 - 0.5;
                let n = (k - (k * k - dy * dy).max(0.0).sqrt()) as i32;
                for y in [r.top + y, r.bottom - 1 - y] {
                    if n > 0 {
                        gfx::hline(self.dc, r.left, r.left + n, y, self.t.bg);
                        gfx::hline(self.dc, r.right - n, r.right, y, self.t.bg);
                    }
                }
            }
            gfx::round_frame(self.dc, r, c, self.t.border);
        }
    }
}
fn w_str(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

impl Wnd for Cp {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                self.create(hwnd);
                self.update_title();
                Some(0)
            }
            crate::comeback::WM_REMEMBER => {
                crate::comeback::write(hwnd, wp, &format!("page={}\n", self.page.key()));
                Some(1)
            }
            WM_SIZE => {
                self.layout();
                invalidate(hwnd);
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let mm = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mm.ptMinTrackSize = POINT { x: self.s(640), y: self.s(420) };
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, rc| {
                    if !self.set.busy {
                        self.draw(dc, rc);
                    }
                });
                self.bb = bb;
                Some(0)
            }
            WM_CTLCOLOREDIT => {
                let t = gfx::theme();
                unsafe {
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                }
                Some(self.brush_input)
            }
            WM_COMMAND => {
                let id = loword(wp) as usize;
                let code = hiword(wp);
                if id == ID_ADDR && code == EN_KILLFOCUS {
                    unsafe { ShowWindow(self.addr, SW_HIDE) };
                    invalidate(hwnd);
                }
                if id == ID_SEARCH {
                    if code == EN_CHANGE {
                        self.query = get_text(self.search);
                        self.all_found.clear();
                        self.update_title();
                        self.scroll.pos = 0;
                        self.rebuild_prog_view();
                        invalidate(hwnd);
                    } else if code == EN_SETFOCUS || code == EN_KILLFOCUS {
                        invalidate(hwnd);
                    }
                }
                Some(0)
            }
            WM_EDITKEY if lp as usize == ID_ADDR => {
                if wp == 6 {
                    self.on_key(VK_F3);
                    return Some(0);
                }
                let text = get_text(self.addr);
                unsafe { SetFocus(hwnd) };
                match wp {
                    1 => self.go_to(&text),
                    // the search box comes after the address
                    4 => {
                        self.on_key(VK_F3);
                    }
                    5 => {
                        if let Some((_, h)) = self.stops(Zone::Top).last().cloned() {
                            self.set_focus_hot(Zone::Top, h);
                        }
                    }
                    7 => {
                        self.on_key(VK_F6);
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_EDITKEY => {
                match wp {
                    2 => {
                        set_text(self.search, "");
                        unsafe { SetFocus(hwnd) };
                    }
                    3 => {
                        unsafe { SetFocus(hwnd) };
                        self.focus = None;
                        self.arrow(VK_DOWN);
                    }
                    4 => self.move_focus(false),
                    5 => self.move_focus(true),
                    6 => { self.on_key(VK_F3); }
                    7 => { self.on_key(VK_F6); }
                    _ => {}
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                let (x, y) = (x_of(lp), y_of(lp));
                if let Some((id, r, _)) = self.set.drag.clone() {
                    self.slide_to(&id, r, x);
                    return Some(0);
                }
                if self.scroll.dragging() {
                    if self.scroll.drag_to(y, &self.r_track) {
                        invalidate(hwnd);
                    }
                    return Some(0);
                }
                let h = self.hot_at(x, y);
                let over_track = gfx::hit(&self.r_track, x, y);
                if h != self.hover || over_track != self.scroll.hot {
                    self.hover = h;
                    self.scroll.hot = over_track;
                    invalidate(hwnd);
                }
                track_leave(hwnd);
                Some(0)
            }
            WM_MOUSELEAVE => {
                if self.hover.is_some() || self.scroll.hot {
                    self.hover = None;
                    self.scroll.hot = false;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_SETCURSOR => {
                if loword(lp as usize) == 1 && self.hover.as_ref().is_some_and(|h| h.is_link()) {
                    unsafe { SetCursor(LoadCursorW(0, IDC_HAND)) };
                    return Some(1);
                }
                None
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = (x_of(lp), y_of(lp));
                self.keys = false;
                let picked = self.hot_at(x, y);
                self.focus = picked.as_ref().and_then(|h| self.zone_of(h).map(|z| (z, h.clone())));
                if let Some((Zone::Side, h)) = &self.focus { self.side_focus = Some(h.clone()); }
                unsafe {
                    if GetFocus() == self.search && !gfx::hit(&self.r_search, x, y) {
                        SetFocus(hwnd);
                    } else if GetFocus() != self.search {
                        SetFocus(hwnd);
                    }
                }
                if gfx::hit(&self.r_search, x, y) {
                    unsafe { SetFocus(self.search) };
                    return Some(0);
                }
                if self.scroll.press(x, y, &self.r_track) {
                    unsafe { SetCapture(hwnd) };
                    invalidate(hwnd);
                    return Some(0);
                }
                let h = self.hot_at(x, y);
                if msg == WM_LBUTTONDBLCLK {
                    if let Some(Hot::Row(i)) = h {
                        self.prog_sel = Some(i);
                        self.program_verb(Verb::Uninstall);
                        return Some(0);
                    }
                }
                if let Some(Hot::Row(i)) = h {
                    // rows select on press
                    self.prog_sel = Some(i);
                    invalidate(hwnd);
                    return Some(0);
                }
                if let Some(Hot::Set(id, pages::Op::Slide)) = &h {
                    let r = self.hots.iter().find(|x| Some(&x.1) == h.as_ref()).map(|x| x.0).unwrap_or_default();
                    unsafe { SetCapture(hwnd) };
                    self.slide_to(&id.clone(), r, x);
                    return Some(0);
                }
                self.press = h;
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if self.set.drag.take().is_some() {
                    invalidate(hwnd);
                }
                None
            }
            WM_LBUTTONUP => {
                if self.set.drag.is_some() {
                    self.slide_end();
                    unsafe { ReleaseCapture() };
                    return Some(0);
                }
                if let Some(Hot::Native(id, true)) = self.press.clone() {
                    self.press = None;
                    if let Some(r) = self.hots.iter().find(|x| x.1 == Hot::Native(id, true)).map(|x| x.0) {
                        let f = ((x_of(lp) - r.left) as f64 / gfx::width(&r).max(1) as f64).clamp(0.0, 1.0);
                        if let Some(n) = &mut self.set.native {
                            n.slide(id, f, hwnd);
                        }
                        invalidate(hwnd);
                    }
                    return Some(0);
                }
                if self.scroll.release() {
                    unsafe { ReleaseCapture() };
                    invalidate(hwnd);
                    return Some(0);
                }
                let h = self.hot_at(x_of(lp), y_of(lp));
                if let (Some(p), Some(h)) = (self.press.take(), h) {
                    if p == h {
                        self.activate(h);
                    }
                }
                Some(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = (x_of(lp), y_of(lp));
                if let Some(Hot::Row(i)) = self.hot_at(x, y) {
                    self.program_menu(i, x, y);
                }
                Some(0)
            }
            WM_XBUTTONUP => {
                if hiword(wp) == 1 {
                    self.go_back();
                } else {
                    self.go_fwd();
                }
                Some(1)
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                let mut pt = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut pt) };
                if gfx::hit(&self.r_side, pt.x, pt.y) {
                    self.side_pos -= d * self.s(90) / 120;
                    invalidate(hwnd);
                    return Some(0);
                }
                if self.scroll.by(-d * self.s(90) / 120) {
                    let mut pt = POINT { x: x_of(lp), y: y_of(lp) };
                    unsafe { ScreenToClient(hwnd, &mut pt) };
                    self.hover = None;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_KEYDOWN => {
                if self.on_key(wp as u32) {
                    Some(0)
                } else {
                    None
                }
            }
            WM_CHAR => Some(0),
            WM_SYSKEYDOWN => {
                match wp as u32 {
                    VK_LEFT => self.go_back(),
                    VK_RIGHT => self.go_fwd(),
                    0x44 /*D*/ => self.edit_address(),
                    0x79 /*F10*/ if key_down(VK_SHIFT) => self.focus_menu(),
                    _ => return None,
                }
                Some(0)
            }
            WM_ACTIVATE => {
                // Coming back after an uninstaller ran: refresh the list.
                if loword(wp) != 0 && self.page == Page::Programs && self.programs.is_some() && self.progs_at.elapsed().as_secs() < 3600 && self.progs_at.elapsed().as_secs() >= 2 && !self.progs_loading {
                    self.progs_at = Instant::now() - std::time::Duration::from_secs(7200);
                    self.load_programs();
                }
                None
            }
            engine::WM_ENGINE => {
                engine::seen();
                invalidate(hwnd);
                Some(0)
            }
            WM_NAV => {
                let p = unsafe { take_box::<Page>(lp) };
                self.navigate(*p, true);
                Some(0)
            }
            WM_ITEMS => {
                let items = unsafe { take_box::<Vec<CpItem>>(lp) };
                self.items = *items;
                self.items_loading = false;
                self.update_title();
                invalidate(hwnd);
                Some(0)
            }
            WM_PROGS => {
                let progs = unsafe { take_box::<Vec<Program>>(lp) };
                if wp == self.progs_gen {
                    let sel_name = self.selected_program().map(|p| (p.name.clone(), p.version.clone()));
                    self.programs = Some(*progs);
                    self.prog_sel = sel_name.and_then(|(n, v)| self.programs.as_ref()?.iter().position(|p| p.name == n && p.version == v));
                    self.rebuild_prog_view();
                    self.progs_loading = false;
                    // Icons through the shared icon loader threads.
                    let mut paths: Vec<String> = self.programs.iter().flatten().map(|p| p.icon_path.clone()).filter(|p| !p.is_empty()).collect();
                    paths.sort_by_key(|p| p.to_ascii_lowercase());
                    paths.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
                    for path in paths.into_iter().rev() {
                        icons::request(icons::IconJob { hwnd, msg: WM_PROGICONS, tag: self.progs_gen, path });
                    }
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_PROGICONS => {
                let done = unsafe { take_box::<icons::IconDone>(lp) };
                if wp == self.progs_gen {
                    if let Some(progs) = &mut self.programs {
                        for p in progs.iter_mut().filter(|p| p.icon_path.eq_ignore_ascii_case(&done.path)) {
                            p.icon = done.icon;
                        }
                    }
                    unsafe { SetTimer(hwnd, 1, 60, std::ptr::null()) };
                }
                Some(0)
            }
            WM_TIMER => {
                unsafe { KillTimer(hwnd, wp) };
                invalidate(hwnd);
                Some(0)
            }
            WM_DICTATE_LANG => {
                let (pt, options) = *unsafe { take_box::<(POINT, Vec<(String, String)>)>(lp) };
                self.dictate_choices(pt, options);
                Some(0)
            }
            WM_OFFICE_APPS => {
                let (pt, n, apps) = *unsafe { take_box::<(POINT, usize, Vec<crate::startmenu::App>)>(lp) };
                self.office_choices(pt, n, apps);
                Some(0)
            }
            WM_SYSINFO => {
                self.sys = Some(*unsafe { take_box::<SysInfo>(lp) });
                self.loading &= !L_SYS;
                invalidate(hwnd);
                Some(0)
            }
            WM_NETINFO => {
                self.net = Some(*unsafe { take_box::<NetInfo>(lp) });
                self.loading &= !L_NET;
                invalidate(hwnd);
                Some(0)
            }
            WM_DEVINFO => {
                self.dev = Some(*unsafe { take_box::<DevInfo>(lp) });
                self.loading &= !L_DEV;
                invalidate(hwnd);
                Some(0)
            }
            WM_POWERINFO => {
                self.power = Some(*unsafe { take_box::<PowerInfo>(lp) });
                self.loading &= !L_POWER;
                invalidate(hwnd);
                Some(0)
            }
            WM_PLUGSETTINGS => {
                let id = SETTINGS_OF.lock().unwrap_or_else(|e| e.into_inner()).take();
                // (not over a dialog that is already open)
                if let Some(id) = id.filter(|_| unsafe { IsWindowEnabled(hwnd) } != 0) {
                    self.plug_act(plugins::Plug::Settings(id));
                }
                Some(0)
            }
            WM_PLUGDONE => {
                let r = unsafe { take_box::<Result<String, String>>(lp) };
                self.plug_done(*r);
                Some(0)
            }
            WM_UPDATES => {
                invalidate(hwnd);
                Some(0)
            }
            crate::plugins::WM_APP_PLUGINS => {
                if matches!(self.page, Page::Own(_)) {
                    invalidate(hwnd);
                }
                Some(0)
            }
            app::WM_APP_CONFIG => {
                // one of our own settings changed, here or elsewhere (taskbar menu, another process)
                invalidate(hwnd);
                Some(0)
            }
            WM_SETTINGCHANGE if lp != 0 && unsafe { from_ptr(lp as *const u16) } == "ImmersiveColorSet" => {
                crate::settings::windows_colors_changed();
                None
            }
            app::WM_APP_THEME => {
                let t = gfx::theme();
                set_dark_titlebar(hwnd, t.dark);
                unsafe {
                    DeleteObject(self.brush_input);
                    self.brush_input = CreateSolidBrush(t.input);
                    InvalidateRect(self.search, std::ptr::null(), 1);
                    InvalidateRect(self.addr, std::ptr::null(), 1);
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                for h in [self.search, self.addr] {
                    unsafe { SendMessageW(h, WM_SETFONT, self.fonts.ui as usize, 1) };
                }
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                self.layout();
                Some(0)
            }
            WM_CLOSE => {
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_DESTROY => {
                engine::stop();
                app::unregister(hwnd);
                icons::cancel(hwnd);
                unsafe {
                    DeleteObject(self.brush_input);
                    PostQuitMessage(0);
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
    use sysdata::{command_for, msi_product_code, split_cmdline};

    fn route(a: &str) -> Option<Route> {
        route_arg_with(a, &|c: &str| c == "{F2DDFC82-8F12-4CDD-B7DC-D4FE1425AA4D}")
    }

    #[test]
    fn control_panel_guids_route() {
        assert_eq!(route("shell:::{26EE0668-A00A-44D7-9371-BEB064C98683}"), Some(Route::Page(Page::Home)));
        assert_eq!(route("::{26EE0668-A00A-44D7-9371-BEB064C98683}"), Some(Route::Page(Page::Home)));
        assert_eq!(route("\"::{26ee0668-a00a-44d7-9371-beb064c98683}\\\""), Some(Route::Page(Page::Home)));
        assert_eq!(route("shell:ControlPanelFolder"), Some(Route::Page(Page::Home)));
        assert_eq!(route("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\0"), Some(Route::Page(Page::All)));
        assert_eq!(route("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\11"), Some(Route::Page(Page::All)));
        assert_eq!(route("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\1"), Some(Route::Page(Page::Category(1))));
        assert_eq!(route("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\4"), Some(Route::Page(Page::Category(2))));
        assert_eq!(route("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\10"), Some(Route::Page(Page::Category(5))));
        assert_eq!(route("shell:::{21EC2020-3AEA-1069-A2DD-08002B30309D}"), Some(Route::Page(Page::All)));
    }

    #[test]
    fn item_guids_route() {
        assert_eq!(route("shell:::{7b81be6a-ce2b-4676-a29e-eb907a5126c5}"), Some(Route::Page(Page::Programs)));
        assert_eq!(route("::{26EE0668-A00A-44D7-9371-BEB064C98683}\\8\\::{7B81BE6A-CE2B-4676-A29E-EB907A5126C5}"), Some(Route::Page(Page::Programs)));
        assert_eq!(route("::{21EC2020-3AEA-1069-A2DD-08002B30309D}\\::{BB06C0E4-D293-4F75-8A90-CB05B6477EEE}"), Some(Route::Page(Page::System)));
        assert_eq!(route("::{8E908FC9-BECC-40F6-915B-F4CA0E70D03D}"), Some(Route::Page(Page::Network)));
        assert_eq!(route("::{A8A91A66-3A7D-4424-8D24-04E180695C7A}"), Some(Route::Page(Page::Devices)));
        assert_eq!(route("::{025A5937-A6BE-4686-A844-36FE4BEC8B6D}"), Some(Route::Page(Page::Power)));
        assert_eq!(route("shell:PrintersFolder"), Some(Route::Page(Page::Devices)));
        assert_eq!(route("shell:ChangeRemoveProgramsFolder"), Some(Route::Page(Page::Programs)));
        // other Control Panel items are launched by CLSID
        assert_eq!(route("::{F2DDFC82-8F12-4CDD-B7DC-D4FE1425AA4D}"), Some(Route::Item("{F2DDFC82-8F12-4CDD-B7DC-D4FE1425AA4D}".into())));
        assert_eq!(route("::{21EC2020-3AEA-1069-A2DD-08002B30309D}\\::{E2E7934B-DCE5-43C4-9576-7FE4F75E7480}"), Some(Route::Item("{E2E7934B-DCE5-43C4-9576-7FE4F75E7480}".into())));
        assert_eq!(route("::{21EC2020-3AEA-1069-A2DD-08002B30309D}\\Fonts"), Some(Route::Named("Microsoft.Fonts".into())));
    }

    #[test]
    fn non_control_panel_args_are_not_routed() {
        assert_eq!(route("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"), None); // This PC
        assert_eq!(route("shell:downloads"), None);
        assert_eq!(route("C:\\Windows"), None);
        assert_eq!(route("/select,C:\\a.txt"), None);
        assert_eq!(route(""), None);
    }

    #[test]
    fn page_names() {
        assert_eq!(route_page_name(""), Route::Page(Page::Home));
        assert_eq!(route_page_name("programs"), Route::Page(Page::Programs));
        assert_eq!(route_page_name("appwiz.cpl"), Route::Page(Page::Programs));
        assert_eq!(route_page_name("Microsoft.ProgramsAndFeatures"), Route::Page(Page::Programs));
        assert_eq!(route_page_name("powercfg.cpl"), Route::Page(Page::Power));
        assert_eq!(route_page_name("Hardware and Sound"), Route::Page(Page::Category(2)));
        assert_eq!(route_page_name("category:9"), Route::Page(Page::Category(9)));
        assert_eq!(route_page_name("all"), Route::Page(Page::All));
        assert_eq!(route_page_name("Microsoft.Sound"), Route::Named("Microsoft.Sound".into()));
        assert_eq!(route_page_name("mmsys.cpl"), Route::Applet("mmsys.cpl".into()));
        assert_eq!(route_page_name("timedate.cpl,,1"), Route::Applet("timedate.cpl,,1".into()));
    }

    #[test]
    fn uninstall_strings() {
        let none = |_: &str| false;
        assert_eq!(split_cmdline("\"C:\\Program Files\\Foo\\unins000.exe\" /SILENT", none), ("C:\\Program Files\\Foo\\unins000.exe".into(), "/SILENT".into()));
        assert_eq!(split_cmdline("\"C:\\Program Files\\Foo\\uninstall.exe\"", none), ("C:\\Program Files\\Foo\\uninstall.exe".into(), "".into()));
        // unquoted path with spaces: resolved through the file system, then by ".exe"
        let exists = |p: &str| p == "C:\\Program Files\\App X\\uninst.exe";
        assert_eq!(split_cmdline("C:\\Program Files\\App X\\uninst.exe --remove now", exists), ("C:\\Program Files\\App X\\uninst.exe".into(), "--remove now".into()));
        assert_eq!(split_cmdline("C:\\Program Files\\App Y\\setup.exe /uninstall", none), ("C:\\Program Files\\App Y\\setup.exe".into(), "/uninstall".into()));
        assert_eq!(split_cmdline("rundll32.exe dfshim.dll,ShArpMaintain app.application", none), ("rundll32.exe".into(), "dfshim.dll,ShArpMaintain app.application".into()));

        let code = "{23170F69-40C1-2702-2301-000001000000}";
        assert_eq!(msi_product_code(&format!("MsiExec.exe /I{code}")), Some(code.to_string()));
        assert_eq!(msi_product_code(&format!("MsiExec.exe /X {}", code.to_lowercase())), Some(code.to_string()));
        assert_eq!(msi_product_code("\"C:\\x\\uninstall.exe\" /I{abc}"), None);

        let msi = Program { name: "7-Zip".into(), uninstall: format!("MsiExec.exe /I{code}"), msi: msi_product_code(&format!("MsiExec.exe /I{code}")), ..Default::default() };
        assert_eq!(command_for(&msi, Verb::Uninstall, none), Some(("msiexec.exe".into(), format!("/X{code}"))));
        assert_eq!(command_for(&msi, Verb::Change, none), Some(("msiexec.exe".into(), format!("/I{code}"))));
        assert_eq!(command_for(&msi, Verb::Repair, none), Some(("msiexec.exe".into(), format!("/f {code}"))));
        let mut nr = msi.clone();
        nr.no_repair = true;
        nr.no_modify = true;
        assert_eq!(command_for(&nr, Verb::Repair, none), None);
        assert_eq!(command_for(&nr, Verb::Change, none), None);

        let exe = Program { name: "App".into(), uninstall: "\"C:\\Program Files\\App\\uninstall.exe\" /S".into(), ..Default::default() };
        assert_eq!(command_for(&exe, Verb::Uninstall, none), Some(("C:\\Program Files\\App\\uninstall.exe".into(), "/S".into())));
        assert_eq!(command_for(&exe, Verb::Change, none), None);
        assert_eq!(command_for(&exe, Verb::Repair, none), None);
        let mut nrm = exe.clone();
        nrm.no_remove = true;
        assert_eq!(command_for(&nrm, Verb::Uninstall, none), None);
    }

    #[test]
    fn helpers() {
        assert_eq!(sysdata::parse_install_date("20240115"), 20240115);
        assert_eq!(sysdata::parse_install_date("2024-01-15"), 0);
        assert_eq!(sysdata::parse_install_date("20241315"), 0);
        assert_eq!(sysdata::icon_file("\"C:\\a b\\app.exe\",0"), "C:\\a b\\app.exe");
        assert_eq!(sysdata::icon_file("C:\\a\\app.ico"), "C:\\a\\app.ico");
        assert_eq!(sysdata::icon_file("C:\\a\\app.exe,-101"), "C:\\a\\app.exe");
        assert_eq!(sysdata::fix_product_name("Windows 10 Pro", 26200), "Windows 11 Pro");
        assert_eq!(sysdata::fix_product_name("Windows 10 Pro", 19045), "Windows 10 Pro");
        let mut v6 = [0u8; 16];
        v6[0] = 0xfe;
        v6[1] = 0x80;
        v6[15] = 1;
        assert_eq!(sysdata::fmt_ipv6(&v6), "fe80::1");
        assert_eq!(sysdata::fmt_speed(1_000_000_000), "1 Gbps");
        assert_eq!(sysdata::fmt_speed(100_000_000), "100 Mbps");
        assert_eq!(catalog::last_clsid("::{21EC2020-3AEA-1069-A2DD-08002B30309D}\\::{bb06c0e4-d293-4f75-8a90-cb05b6477eee}"), "{BB06C0E4-D293-4F75-8A90-CB05B6477EEE}");
    }

    /// The real window on a desktop nobody sees: the path becomes text, in the middle of its box.
    /// `RE_SHOT_DIR` saves a picture.
    #[test]
    fn path_is_text_in_the_middle() {
        #[link(name = "user32", kind = "raw-dylib")]
        extern "system" {
            fn CreateDesktopW(name: *const u16, dev: *const u16, mode: *const std::ffi::c_void, flags: u32, access: u32, sa: *const std::ffi::c_void) -> isize;
            fn SetThreadDesktop(d: isize) -> BOOL;
            fn PrintWindow(h: HWND, dc: HDC, flags: u32) -> BOOL;
        }
        std::thread::spawn(|| unsafe {
            com_init();
            let d = CreateDesktopW(wz("RustyPathTest").as_ptr(), std::ptr::null(), std::ptr::null(), 0, 0x1000_0000, std::ptr::null());
            assert!(d != 0 && SetThreadDesktop(d) != 0);
            register_class::<Cp>("BS_PathTest", CS_DBLCLKS, IDC_ARROW);
            let hwnd = create_window(Cp::new(Page::OwnHome), "BS_PathTest", "Control Panel", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 0, 0, 0, 1100, 500, 0);
            assert!(hwnd != 0);
            ShowWindow(hwnd, SW_SHOWNORMAL);
            let pump = || {
                let t0 = Instant::now();
                while t0.elapsed().as_millis() < 700 {
                    let mut m: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            };
            pump();
            // the other kinds of field: with a sunken edge (dialogs) and with a border (renaming)
            let mut fields = vec![];
            for (i, (ex, style, h)) in [(WS_EX_CLIENTEDGE, 0, 28), (0, WS_BORDER, 24), (0, 0, 60)].into_iter().enumerate() {
                let e = CreateWindowExW(ex, wz("EDIT").as_ptr(), wz("Typing gjpq").as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL | style, 300 + 200 * i as i32, 200, 180, h, hwnd, 50 + i as isize, hinst(), std::ptr::null_mut());
                gfx::center_edit(e);
                fields.push(e);
            }
            SendMessageW(hwnd, WM_KEYDOWN, 0x73, 0);
            let addr = GetFocus();
            assert_eq!(get_text(addr), "Control Panel\\Rustify My Windows");
            fields.push(addr);
            pump();
            for &e in &fields {
                let (w, mut c) = (window_rect(e), client_rect(e));
                MapWindowPoints(e, 0, &mut c as *mut RECT as *mut POINT, 2);
                let (above, below) = (c.top - w.top, w.bottom - c.bottom);
                assert!(above > 0 && (above - below).abs() <= 1, "{above} above, {below} below");
            }
            if let Ok(dir) = std::env::var("RE_SHOT_DIR") {
                let r = window_rect(hwnd);
                gfx::draw_to_png(&format!("{dir}\\path.png"), gfx::width(&r), gfx::height(&r), |dc, _| {
                    PrintWindow(hwnd, dc, 2);
                });
            }
            // Escape: the names come back
            SendMessageW(addr, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            pump();
            assert!(GetFocus() != addr && IsWindowVisible(addr) == 0);
            DestroyWindow(hwnd);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn typed_paths() {
        let c = Cp::new(Page::Home);
        assert!(c.page_at("control panel") == Some(Page::Home));
        // what the bar shows for a page leads back to a page with the same path
        for p in [Page::Programs, Page::OwnHome, Page::Own(1), Page::SetCat(2), Page::Set(engine::catalogue().pages[3].key.into())] {
            let path = |p: &Page| c.crumbs(p).into_iter().map(|c| c.0).collect::<Vec<_>>().join("\\");
            let found = c.page_at(&path(&p)).expect("page");
            assert_eq!(path(&found), path(&p));
        }
        assert!(matches!(c.page_at("ms-settings:dateandtime"), Some(Page::Set(_))));
        assert!(c.page_at("nothing like this").is_none());
    }

    #[test]
    fn classification() {
        use catalog::classify;
        // registered command wins for normal items
        let sound = classify("Microsoft.Sound", "{F2DD}", "::{x}", "rundll32.exe shell32.dll,Control_RunDLL mmsys.cpl", false);
        assert_eq!(sound, Action::Run("rundll32.exe shell32.dll,Control_RunDLL mmsys.cpl".into()));
        // explorer-hosted items get our pages
        assert_eq!(classify("Microsoft.ProgramsAndFeatures", "{7B}", "::{x}", "", true), Action::Page(Page::Programs));
        assert_eq!(classify("Microsoft.PowerOptions", "{02}", "::{x}", "", true), Action::Page(Page::Power));
        // hosted with known tasks: task page
        assert_eq!(classify("Microsoft.Recovery", "{9F}", "::{x}", "", true), Action::Page(Page::Item("Microsoft.Recovery".into())));
        // unknown third-party hosted folder: Explorer (asks first)
        assert_eq!(classify("Vendor.Thing", "{AA}", "::{p}", "", true), Action::Explorer("::{p}".into()));
        // classic applet without CLSID
        assert_eq!(classify("", "", "C:\\Windows\\System32\\x.cpl", "", false), Action::Shell("C:\\Windows\\System32\\x.cpl".into()));
        // every task spec parses to something runnable
        for (_, _, spec) in catalog::TASKS {
            assert!(!matches!(catalog::parse_spec(spec), Action::Run(ref s) if s.is_empty()), "{spec}");
        }
    }
}
