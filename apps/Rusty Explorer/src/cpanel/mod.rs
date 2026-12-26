//! Rusty Explorer Control Panel: a replacement for the Explorer-hosted Control
//! Panel views. Category home, category pages with tasks, "All items" with every
//! item of the real namespace (third-party included), search, and native pages
//! for the views Windows hosts inside Explorer: Programs and Features, System,
//! Network and Sharing Center, Devices and Printers and Power Options.
//!
//! Entry points: `open(page)` and `route_arg` (explorer-style arguments such as
//! "shell:::{26EE0668-...}" or "::{7b81be6a-...}").
mod catalog;
mod engine;
pub mod host;
mod native;
pub use native::keep_aliases_off;
pub use native::elevated as settings_do;
pub use native::behavior::focus_until;
pub use native::devices::{choices as autoplay_choices, reg_keys, AUTOPLAY, CHOSEN as AUTOPLAY_CHOSEN};
pub use native::display::{night_light, set_night_light};
pub use native::personalization::{background_changes, background_credit, place_icon, next_background, remove_slideshow_task, start_dark_mode, ICONS_CHANGED};
pub use native::set_energy_saver;
mod own;
mod pages;
mod sysdata;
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

const CLASS: &str = "BS_ControlPanel";
const WM_ITEMS: u32 = WM_APP + 40;
const WM_PROGS: u32 = WM_APP + 41;
const WM_PROGICONS: u32 = WM_APP + 42;
const WM_SYSINFO: u32 = WM_APP + 43;
const WM_NETINFO: u32 = WM_APP + 44;
const WM_DEVINFO: u32 = WM_APP + 45;
const WM_POWERINFO: u32 = WM_APP + 46;
const WM_NAV: u32 = WM_APP + 47;
const WM_EDITKEY: u32 = WM_APP + 48;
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
        "rusty" | "rusty explorer" => return Route::Page(Page::OwnHome),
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
                (false, _) => "Not connected".to_string(),
                (true, Some(ip)) => format!("{}, {ip}", access.unwrap_or_else(|| "Connected".into())),
                (true, None) => access.unwrap_or_else(|| "Connected".into()),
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

/// Open Rusty Explorer's own settings, at the page with this name if there is one.
pub fn open_own(name: &str) {
    open_window(own::page(name));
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
        Some("") => open_window(Page::SetCat(0)),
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
            _ => nth("cat:").map(Page::SetCat).or(nth("own:").map(Page::Own)).unwrap_or_else(|| Page::Set(k.to_string())),
        };
        let mut c = Cp::new(page);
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
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
        }
        force_foreground(h);
        return;
    }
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
            let hwnd = create_window(Cp::new(page), CLASS, "Control Panel", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 0, x, y, w, h, 0);
            if hwnd != 0 {
                WINDOWS.lock().unwrap().push(hwnd);
                unsafe {
                    ShowWindow(hwnd, SW_SHOWNORMAL);
                    SetForegroundWindow(hwnd);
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
    Refresh,
}
impl Hot {
    fn is_link(&self) -> bool {
        !matches!(self, Hot::Row(_))
    }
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
    /// How far the sidebar is scrolled, and its height.
    side_pos: i32,
    side_h: i32,
    large: bool,
    hots: Vec<(RECT, Hot)>,
    hover: Option<Hot>,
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
                _ => 0,
            };
            if action != 0 {
                PostMessageW(parent as HWND, WM_EDITKEY, action, id as isize);
                return 0;
            }
        }
        WM_CHAR if wp == 13 || wp == 27 => return 0,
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
            side_pos: 0,
            side_h: 0,
            large: true,
            hots: vec![],
            hover: None,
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
        self.dpi = dpi_of(hwnd);
        self.fonts = Fonts::new(self.dpi);
        let t = gfx::theme();
        set_dark_titlebar(hwnd, t.dark);
        unsafe {
            self.brush_input = CreateSolidBrush(t.input);
            self.search = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, ID_SEARCH as isize, hinst(), std::ptr::null_mut());
            SetWindowSubclass(self.search, edit_proc, ID_SEARCH, hwnd as usize);
            SendMessageW(self.search, EM_SETCUEBANNER, 1, wz("Search Control Panel").as_ptr() as isize);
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
        self.scroll.pos = 0;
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
            Page::Home => "Control Panel".into(),
            Page::Category(c) => catalog::category_name(*c).into(),
            Page::All => "All Control Panel Items".into(),
            Page::Programs => "Programs and Features".into(),
            Page::System => "System".into(),
            Page::Network => "Network and Sharing Center".into(),
            Page::Devices => "Devices and Printers".into(),
            Page::Power => "Power Options".into(),
            Page::OwnHome => "Rusty Explorer".into(),
            Page::Own(i) => own::areas().get(*i).map_or("", |a| a.name).into(),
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
                Some("") => Some(Page::SetCat(0)),
                Some(k) => Some(Page::Set(k.into())),
                None => engine::cat_of_uri(t).map(Page::SetCat),
            };
        }
        let want = t.to_lowercase();
        let c = engine::catalogue();
        let mut all = vec![Page::Home, Page::OwnHome, Page::All, Page::Programs, Page::System, Page::Network, Page::Devices, Page::Power];
        all.extend((0..own::areas().len()).map(Page::Own));
        all.extend((0..c.cats.len()).map(Page::SetCat));
        all.extend(CATEGORIES.iter().map(|c| Page::Category(c.id)));
        all.extend(c.pages.iter().map(|p| Page::Set(p.key.into())));
        all.extend(self.items.iter().map(|i| Page::Item(i.app.clone())).filter(|_| !want.is_empty()));
        // the page on the screen first: some share their name
        all.insert(0, self.page.clone());
        let path = |p: &Page| self.crumbs(p).into_iter().map(|c| c.0).collect::<Vec<_>>().join("\\").to_lowercase();
        all.iter().find(|p| path(p) == want).or_else(|| all.iter().find(|p| !want.is_empty() && self.page_title(p).to_lowercase() == want)).cloned()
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
                    crate::dialogs::error(self.hwnd, &format!("There is no page or folder called '{t}'. Check the spelling and try again."));
                }
            }
            Some(l) => {
                catalog::run(self.hwnd, &Action::Folder(l.key()));
            }
            None => crate::dialogs::error(self.hwnd, &format!("There is no page or folder called '{t}'. Check the spelling and try again.")),
        }
    }
    fn crumbs(&self, page: &Page) -> Vec<(String, Page)> {
        let mut v = vec![("Control Panel".to_string(), Page::Home)];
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
            Page::Category(_) | Page::All | Page::Set(_) | Page::SetCat(_) | Page::OwnHome => Some(None),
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
        let t = if self.page == Page::Home { "Control Panel".to_string() } else { format!("{} - Control Panel", self.page_title(&self.page)) };
        set_text(self.hwnd, &t);
    }

    // ------------------------------------------------------------------ actions
    fn activate(&mut self, h: Hot) {
        match h {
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
            Verb::Uninstall => ("Uninstall a program", format!("Do you want to uninstall {}?", p.name)),
            Verb::Change => ("Change a program", format!("Do you want to change the installation of {}?", p.name)),
            Verb::Repair => ("Repair a program", format!("Do you want to repair {}?", p.name)),
        };
        let msg = format!("{what}\n\nThis starts the program's own setup:\n{exe} {args}");
        if !crate::dialogs::confirm(self.hwnd, title, &msg) {
            return;
        }
        if !sysdata::run_verb(self.hwnd, &p, v) {
            crate::dialogs::error(self.hwnd, &format!("Couldn't start the setup of {}.\n{}", p.name, last_error()));
        }
        self.progs_at = Instant::now();
    }
    fn program_menu(&mut self, i: usize, x: i32, y: i32) {
        self.prog_sel = Some(i);
        invalidate(self.hwnd);
        let Some(p) = self.selected_program().cloned() else { return };
        let m = Menu::new();
        m.item_if(1, "Uninstall", sysdata::command_for(&p, Verb::Uninstall, path_exists).is_some());
        m.item_if(2, "Change", sysdata::command_for(&p, Verb::Change, path_exists).is_some());
        m.item_if(3, "Repair", sysdata::command_for(&p, Verb::Repair, path_exists).is_some());
        m.sep();
        m.item_if(4, "Open install location", !p.location.is_empty() && is_dir(&p.location));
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
            crate::dialogs::error(self.hwnd, &format!("Couldn't switch to the power plan \"{name}\"."));
        }
        self.load(L_POWER, WM_POWERINFO, sysdata::power_info);
    }
    fn printer_menu(&mut self, i: usize) {
        let Some(p) = self.dev.as_ref().and_then(|d| d.printers.get(i)).cloned() else { return };
        let m = Menu::new();
        m.item(1, "See what's printing");
        m.item(2, "Printing preferences");
        m.item(3, "Printer properties");
        m.sep();
        m.item_if(4, "Set as default printer", !p.default);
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
                    crate::dialogs::error(self.hwnd, &format!("Couldn't make \"{}\" the default printer.", p.name));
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

    // ------------------------------------------------------------------ drawing
    fn draw(&mut self, dc: HDC, rc: RECT) {
        let t = gfx::theme();
        let s = |v| sc(v, self.dpi);
        gfx::fill(dc, &rc, t.bg);
        let mut hots: Vec<(RECT, Hot)> = Vec::new();
        // ---- content
        let cr = self.r_content;
        let pad = s(32);
        let content_h;
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, cr.left, cr.top, cr.right, cr.bottom);
            let mut pen = Pen { dc, t, f: &self.fonts, dpi: self.dpi, hots: &mut hots, hover: self.hover.clone(), x: cr.left + pad, w: (gfx::width(&cr) - 2 * pad - s(12)).max(s(200)), y: cr.top + s(20) - self.scroll.pos, clip: cr, reserve: if matches!(self.page, Page::Home | Page::All) && self.query.trim().is_empty() { s(330) } else { 0 } };
            let y0 = pen.y;
            self.draw_page(&mut pen);
            content_h = pen.y - y0 + s(40);
            RestoreDC(dc, saved);
        }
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
        let here = match &self.page {
            Page::Set(k) => engine::cat_of(k).map(Page::SetCat),
            p => Some(p.clone()),
        };
        let first_side = hots.len();
        for e in nav_entries(matches!(self.page, Page::OwnHome | Page::Own(_))) {
            let Some(p) = e.page else {
                y += s(8);
                gfx::hline(dc, sr.left + s(16), sr.right - s(16), y, t.border);
                y += s(8);
                if !e.label.is_empty() {
                    gfx::label(dc, &e.label, &gfx::rc(sr.left + s(20), y, sr.right - s(8), y + s(24)), t.dim, self.fonts.small);
                    y += s(24);
                }
                continue;
            };
            let r = gfx::rc(sr.left + s(8), y, sr.right - s(8), y + s(34));
            let active = self.query.is_empty() && here.as_ref() == Some(&p);
            let hot = Hot::Nav(p.clone());
            if active {
                gfx::round_fill(dc, &r, s(4), t.sel);
                gfx::round_fill(dc, &gfx::rc(r.left, r.top + s(9), r.left + s(3), r.bottom - s(9)), s(1), t.accent);
            } else if self.hover.as_ref() == Some(&hot) {
                gfx::round_fill(dc, &r, s(4), t.hover);
            }
            let ind = if matches!(p, Page::Own(_)) { s(18) } else { 0 };
            let ir = gfx::rcw(r.left + s(8) + ind, r.top, s(28), gfx::height(&r));
            if !self.nav_icon(dc, &p, &ir) {
                gfx::glyph(dc, self.fonts.icon, e.glyph, &ir, if active { t.accent } else { t.text });
            }
            gfx::label(dc, &e.label, &gfx::rc(r.left + s(42) + ind, r.top, r.right - s(6), r.bottom), t.text, self.fonts.ui);
            hots.push((r, hot));
            y += s(36);
        }
        self.side_h = y - y0 + s(24);
        for (r, _) in hots[first_side..].iter_mut() {
            r.top = r.top.max(sr.top);
            r.bottom = r.bottom.min(foot);
        }
        hots.retain(|(r, _)| r.bottom > r.top);
        // Windows' own two windows
        gfx::fill(dc, &gfx::rc(sr.left, foot, sr.right, sr.bottom), t.sidebar);
        gfx::hline(dc, sr.left + s(16), sr.right - s(16), foot, t.border);
        for (i, (label, a)) in [("Original Control Panel", Action::WindowsControlPanel), ("Original Settings", Action::WindowsSettings("ms-settings:".into()))].into_iter().enumerate() {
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
        hots.push((ar, Hot::Address));
        if !editing {
            gfx::glyph(dc, self.fonts.icon_sm, '\u{E80F}', &gfx::rcw(ar.left + s(6), ar.top, s(26), gfx::height(&ar)), t.dim);
        }
        let mut cx = ar.left + s(34);
        let crumbs = if self.query.trim().is_empty() || self.page == Page::Programs { self.crumbs(&self.page) } else { vec![("Control Panel".to_string(), Page::Home), ("Search results".to_string(), self.page.clone())] };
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
        let item = |app: &str| self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app)).map(|i| i.icon);
        let icon = match p {
            Page::Home => return self.settings_icon(dc, "Home", r),
            Page::SetCat(c) => return engine::catalogue().cats.get(*c).is_some_and(|c| self.settings_icon(dc, winicons::of_group(c.id), r)),
            Page::OwnHome => return self.path_icon(dc, &exe_path(), r),
            Page::All => return self.path_icon(dc, &control_exe(), r),
            Page::Category(c) => catalog::category_icon(*c),
            Page::Programs => item("Microsoft.ProgramsAndFeatures"),
            Page::System => item("Microsoft.System"),
            Page::Network => item("Microsoft.NetworkAndSharingCenter"),
            Page::Devices => item("Microsoft.DevicesAndPrinters"),
            Page::Power => item("Microsoft.PowerOptions"),
            _ => None,
        };
        let Some(i) = icon.filter(|i| *i >= 0) else { return false };
        icons::draw_centered(dc, i, r, icons::Size::Small);
        true
    }

    fn draw_page(&self, p: &mut Pen) {
        if !self.query.trim().is_empty() && self.page != Page::Programs {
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
            Page::OwnHome => self.draw_own_home(p),
            Page::Own(a) => self.draw_own(p, *a),
            Page::Item(app) => self.draw_item(p, app),
        }
    }

    fn view_toggle(&self, p: &mut Pen, y: i32) {
        let s = |v| sc(v, self.dpi);
        let right = p.x + p.w;
        let mut x = right;
        let opts = [(Hot::View(false), "Small icons", self.page == Page::All && !self.large), (Hot::View(true), "Large icons", self.page == Page::All && self.large), (Hot::Nav(Page::Home), "Category", self.page == Page::Home)];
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
        let w = gfx::measure(p.dc, p.f.ui, "View by:") + s(8);
        gfx::label(p.dc, "View by:", &gfx::rcw(x - w, y, w, s(28)), p.t.dim, p.f.ui);
    }

    fn draw_home(&self, p: &mut Pen) {
        let s = |v| sc(v, self.dpi);
        let top = p.y;
        p.title("Adjust your computer's settings");
        self.view_toggle(p, top);
        p.gap(8);
        // Rusty Explorer's own settings, then Windows' categories
        let y0 = p.y;
        let (x, w) = (p.x, p.w);
        let ir = gfx::rcw(x, y0, s(52), s(52));
        match icons::cached_path_icon(&exe_path()).filter(|i| *i >= 0) {
            Some(i) => icons::draw_centered(p.dc, i, &ir, icons::Size::Xl),
            None => gfx::glyph(p.dc, p.f.icon_lg, gfx::g::SETTINGS, &ir, p.t.accent),
        }
        p.link_at(x + s(68), y0, w - s(68), "Rusty Explorer", p.f.title, Hot::Nav(Page::OwnHome));
        (p.x, p.w, p.y) = (x + s(68), w - s(68), y0 + s(26));
        let links: Vec<(String, Hot)> = own::areas().iter().enumerate().map(|(i, a)| (a.name.to_string(), Hot::Nav(Page::Own(i)))).collect();
        p.links_flow(&links, p.f.ui);
        (p.x, p.w, p.y) = (x, w, p.y.max(y0 + s(60)) + s(6));
        gfx::hline(p.dc, x, x + w, p.y, p.t.border);
        p.y += s(18);
        let cols = if p.w > s(620) { 2 } else { 1 };
        let colw = (p.w - s(24) * (cols - 1)) / cols;
        let mut row_y = p.y;
        let mut row_h = 0;
        for (i, c) in CATEGORIES.iter().enumerate() {
            let col = i as i32 % cols;
            if col == 0 && i > 0 {
                row_y += row_h + s(18);
                row_h = 0;
            }
            let x = p.x + col * (colw + s(24));
            let ir = gfx::rcw(x, row_y, s(52), s(52));
            if let Some(i) = catalog::category_icon(c.id) {
                icons::draw_centered(p.dc, i, &ir, icons::Size::Xl);
            } else {
                gfx::round_fill(p.dc, &ir, s(8), gfx::blend(p.t.accent, p.t.bg, 0.14));
                gfx::glyph(p.dc, p.f.icon_lg, c.glyph, &ir, p.t.accent);
            }
            let tx = x + s(68);
            let tw = colw - s(68);
            let mut y = row_y;
            p.link_at(tx, y, tw, c.name, p.f.title, Hot::Nav(Page::Category(c.id)));
            y += s(26);
            for (label, spec) in c.links {
                let r = p.link_at(tx, y, tw, label, p.f.ui, Hot::Act(catalog::parse_spec(spec)));
                y = r.bottom + s(4);
            }
            row_h = row_h.max(y - row_y).max(s(60));
        }
        p.y = row_y + row_h + s(18);
        if self.items.is_empty() {
            p.para(if self.items_loading { "Loading Control Panel items..." } else { "" }, p.t.dim);
        }
    }

    fn draw_category(&self, p: &mut Pen, cat: u8) {
        let s = |v| sc(v, self.dpi);
        p.title(catalog::category_name(cat));
        p.gap(4);
        let items: Vec<&CpItem> = self.items.iter().filter(|i| i.cats.contains(&cat)).collect();
        if items.is_empty() {
            p.para(if self.items_loading { "Loading..." } else { "No items in this category." }, p.t.dim);
        }
        for it in items {
            let y0 = p.y;
            if it.icon >= 0 {
                icons::draw(p.dc, it.icon, p.x, y0 + s(2), icons::Size::Large);
            } else {
                gfx::glyph(p.dc, p.f.icon_lg, gfx::g::SETTINGS, &gfx::rcw(p.x, y0, s(32), s(32)), p.t.accent);
            }
            let tx = p.x + s(48);
            let tw = p.w - s(48);
            p.link_at(tx, y0, tw, &it.name, p.f.title, Hot::Act(it.action.clone()));
            p.y = y0 + s(26);
            let tasks: Vec<(String, Hot)> = catalog::tasks_of(&it.app).into_iter().filter(|(_, a)| a != &it.action).map(|(l, a)| (l.to_string(), Hot::Act(a))).collect();
            if !tasks.is_empty() {
                let (x, w) = (p.x, p.w);
                p.x = tx;
                p.w = tw;
                p.links_flow(&tasks, p.f.ui);
                p.x = x;
                p.w = w;
            }
            p.y = p.y.max(y0 + s(40)) + s(14);
        }
    }

    fn item_grid(&self, p: &mut Pen, items: &[&CpItem], large: bool) {
        let s = |v| sc(v, self.dpi);
        let (cw, ch) = if large { (s(250), s(48)) } else { (s(230), s(28)) };
        let cols = (p.w / cw).max(1);
        let cw = p.w / cols;
        for (i, it) in items.iter().enumerate() {
            let x = p.x + (i as i32 % cols) * cw;
            let y = p.y + (i as i32 / cols) * ch;
            if y + ch < p.clip.top || y > p.clip.bottom {
                continue;
            }
            let r = gfx::rcw(x, y, cw - s(6), ch - s(4));
            let hot = Hot::Act(it.action.clone());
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
        let rows = (items.len() as i32 + cols - 1) / cols;
        p.y += rows * ch + s(8);
    }

    fn draw_all(&self, p: &mut Pen) {
        let top = p.y;
        p.title("All Control Panel Items");
        self.view_toggle(p, top);
        p.gap(8);
        if self.items.is_empty() {
            p.para(if self.items_loading { "Loading..." } else { "No items found." }, p.t.dim);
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
        p.title(&format!("Search results for \"{}\"", self.query.trim()));
        let items: Vec<&CpItem> = self.items.iter().filter(|i| matches(&format!("{} {} {}", i.name, i.tip, i.app))).collect();
        let mut tasks: Vec<(String, Hot)> = Vec::new();
        for (app, label, spec) in catalog::TASKS {
            let owner = self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app)).map_or_else(|| app.trim_start_matches("Microsoft.").to_string(), |i| i.name.clone());
            if matches(&format!("{label} {owner}")) && !tasks.iter().any(|t| t.0.starts_with(label)) {
                tasks.push((format!("{label}  ({owner})"), Hot::Act(catalog::parse_spec(spec))));
            }
        }
        for c in CATEGORIES.iter() {
            for (label, spec) in c.links {
                if matches(&format!("{label} {}", c.name)) && !tasks.iter().any(|t| t.0.starts_with(label)) {
                    tasks.push((format!("{label}  ({})", c.name), Hot::Act(catalog::parse_spec(spec))));
                }
            }
        }
        let settings = self.set_matches(&words);
        let mine = own::matches(&words);
        if !mine.is_empty() {
            p.heading("Rusty Explorer");
            for (name, on, i) in &mine {
                let label = if on.is_empty() { name.to_string() } else { format!("{name}  ({on})") };
                let r = p.link_at(p.x, p.y, p.w, &label, p.f.ui, Hot::Nav(Page::Own(*i)));
                p.y = r.bottom + sc(6, self.dpi);
            }
        }
        if mine.is_empty() && items.is_empty() && tasks.is_empty() && settings.as_ref().is_some_and(|s| s.is_empty()) {
            p.para("No results. Try different words.", p.t.dim);
            return;
        }
        match settings {
            None => p.para("Searching the settings...", p.t.dim),
            Some(v) if !v.is_empty() => {
                p.heading("Settings");
                for (name, on, key) in v {
                    let label = if on.is_empty() { name } else { format!("{name}  ({on})") };
                    let r = p.link_at(p.x, p.y, p.w, &label, p.f.ui, Hot::Nav(Page::Set(key.into())));
                    p.y = r.bottom + sc(6, self.dpi);
                }
            }
            _ => {}
        }
        if !items.is_empty() {
            p.heading("Items");
            self.item_grid(p, &items, false);
        }
        if !tasks.is_empty() {
            p.heading("Tasks");
            for (label, hot) in tasks {
                let r = p.link_at(p.x, p.y, p.w, &label, p.f.ui, hot);
                p.y = r.bottom + sc(6, self.dpi);
            }
        }
    }

    fn draw_item(&self, p: &mut Pen, app: &str) {
        let s = |v| sc(v, self.dpi);
        let it = self.items.iter().find(|i| i.app.eq_ignore_ascii_case(app));
        p.title(&self.page_title(&Page::Item(app.to_string())));
        if let Some(it) = it {
            if !it.tip.is_empty() && it.tip != it.name {
                p.para(&it.tip, p.t.dim);
            }
        }
        p.para("In Windows this page is part of Windows Explorer. Rusty Explorer opens its tasks directly:", p.t.text);
        p.gap(4);
        for (label, a) in catalog::tasks_of(app) {
            let r = p.link_at(p.x + s(8), p.y, p.w - s(8), label, p.f.ui, Hot::Act(a));
            p.y = r.bottom + s(8);
        }
        if let Some(it) = it.filter(|i| !i.parsing.is_empty() && i.hosted) {
            p.gap(12);
            p.para("The full page is only available in Explorer:", p.t.dim);
            let r = p.link_at(p.x + s(8), p.y, p.w - s(8), "Open the classic page (starts Windows Explorer)", p.f.ui, Hot::Act(Action::Explorer(it.parsing.clone())));
            p.y = r.bottom + s(8);
        }
    }

    // ---- programs
    fn draw_programs(&self, p: &mut Pen) {
        let s = |v| sc(v, self.dpi);
        p.title("Uninstall or change a program");
        p.para("To uninstall a program, select it from the list and then click Uninstall, Change, or Repair.", p.t.dim);
        let links = vec![
            ("View installed updates".to_string(), Hot::Act(catalog::parse_spec("uri:ms-settings:windowsupdate-history"))),
            ("Turn Windows features on or off".to_string(), Hot::Act(catalog::parse_spec("run:optionalfeatures.exe"))),
            ("Installed apps (Settings)".to_string(), Hot::Act(catalog::parse_spec("uri:ms-settings:appsfeatures"))),
            ("Refresh".to_string(), Hot::Refresh),
        ];
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(progs) = &self.programs else {
            p.para("Loading installed programs...", p.t.dim);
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
                btns.push((if ch || sel.msi.is_some() { "Uninstall" } else { "Uninstall/Change" }, Hot::Verb(Verb::Uninstall)));
            }
            if ch {
                btns.push(("Change", Hot::Verb(Verb::Change)));
            }
            if rp {
                btns.push(("Repair", Hot::Verb(Verb::Repair)));
            }
            if !sel.location.is_empty() {
                btns.push(("Open install location", Hot::Location));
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
            gfx::label(p.dc, "Select a program to uninstall, change or repair it.", &gfx::rcw(x, bar_y, p.w / 2, s(32)), p.t.dim, p.f.ui);
        }
        let total: u64 = self.prog_view.iter().map(|&i| progs[i].size_kb).sum();
        let summary = format!("{} programs   Total size: {}", self.prog_view.len(), fmt_size(total * 1024));
        gfx::text(p.dc, &summary, &gfx::rc(p.x, bar_y, p.x + p.w, bar_y + s(32)), p.t.dim, p.f.ui, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
        p.y = bar_y + s(42);
        // columns
        let (wd, wsz, wv) = (s(100), s(84), s(130));
        let rem = (p.w - wd - wsz - wv).max(s(240));
        let wp = rem * 36 / 100;
        let wn = rem - wp;
        let cols: [(&str, i32, bool); 5] = [("Name", wn, false), ("Publisher", wp, false), ("Installed On", wd, false), ("Size", wsz, true), ("Version", wv, false)];
        let header_y = p.y;
        let hh = s(30);
        let rh = s(30);
        p.y += hh;
        let ip = icons::px(icons::Size::Small);
        for (n, &pi) in self.prog_view.iter().enumerate() {
            let y = p.y + n as i32 * rh;
            if y + rh < p.clip.top || y > p.clip.bottom {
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
            p.para(if self.query.is_empty() { "No programs found." } else { "No programs match your search." }, p.t.dim);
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
        p.title("View basic information about your computer");
        let links: Vec<(String, Hot)> = [
            ("Device Manager", "run:mmc.exe devmgmt.msc"),
            ("Remote settings", "run:SystemPropertiesRemote.exe"),
            ("System protection", "run:SystemPropertiesProtection.exe"),
            ("Advanced system settings", "run:SystemPropertiesAdvanced.exe"),
            ("About (Settings)", "uri:ms-settings:about"),
        ]
        .iter()
        .map(|(l, s)| (l.to_string(), Hot::Act(catalog::parse_spec(s))))
        .collect();
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(si) = &self.sys else {
            p.para("Loading...", p.t.dim);
            return;
        };
        p.heading("Windows edition");
        p.kv("Edition", &si.edition);
        if !si.display_version.is_empty() {
            p.kv("Version", &si.display_version);
        }
        p.kv("OS build", &si.build);
        if !si.owner.is_empty() {
            p.kv("Registered to", &si.owner);
        }
        p.heading("System");
        p.kv("Processor", &si.processor);
        p.kv("Logical processors", &si.cores.to_string());
        let ram = if si.ram_installed > 0 { format!("{} ({} usable)", fmt_size(si.ram_installed), fmt_size(si.ram_usable)) } else { fmt_size(si.ram_usable) };
        p.kv("Installed RAM", &ram);
        p.kv("System type", &si.system_type);
        p.heading("Computer name, domain, and workgroup settings");
        p.kv("Computer name", &si.computer);
        p.kv("Full computer name", &si.full_name);
        if !si.join_kind.is_empty() {
            p.kv(&si.join_kind, &si.join_name);
        }
        let r = p.link_at(p.x, p.y, p.w, "Change settings", p.f.ui, Hot::Act(catalog::parse_spec("run:SystemPropertiesComputerName.exe")));
        p.y = r.bottom + sc(4, self.dpi);
        p.heading("Windows activation");
        p.kv("Status", &si.activation);
        if !si.product_id.is_empty() {
            p.kv("Product ID", &si.product_id);
        }
        let r = p.link_at(p.x, p.y, p.w, "Change product key", p.f.ui, Hot::Act(catalog::parse_spec("uri:ms-settings:activation")));
        p.y = r.bottom + sc(4, self.dpi);
    }

    // ---- network
    fn draw_network(&self, p: &mut Pen) {
        p.title("View your basic network information and set up connections");
        let links: Vec<(String, Hot)> = vec![
            ("Change adapter settings".into(), Hot::Act(catalog::parse_spec("uri:ms-settings:network-advancedsettings"))),
            ("Network & internet settings".into(), Hot::Act(catalog::parse_spec("uri:ms-settings:network"))),
            ("Network Connections (classic)".into(), Hot::Act(Action::Explorer(format!("::{}", catalog::CLSID_CONNECTIONS)))),
            ("Internet Options".into(), Hot::Act(catalog::parse_spec("cpl:inetcpl.cpl"))),
            ("Windows Defender Firewall".into(), Hot::Act(catalog::parse_spec("uri:windowsdefender://network"))),
            ("Troubleshoot problems".into(), Hot::Act(catalog::parse_spec("uri:ms-settings:troubleshoot"))),
            ("Refresh".into(), Hot::Refresh),
        ];
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(ni) = &self.net else {
            p.para("Loading...", p.t.dim);
            return;
        };
        p.heading("View your active networks");
        if ni.networks.is_empty() {
            p.para("You are currently not connected to any networks.", p.t.dim);
        }
        for n in &ni.networks {
            p.sub_heading(&n.name, &n.category);
            p.kv("Access type", &n.access);
            p.kv("Connections", &n.adapters.join(", "));
            p.gap(6);
        }
        p.heading("Network adapters");
        for a in &ni.adapters {
            p.sub_heading(&a.name, if a.up { "Connected" } else { "Disconnected" });
            p.kv("Description", &a.description);
            p.kv("Type", &a.kind);
            if a.up {
                let sp = sysdata::fmt_speed(a.speed);
                if !sp.is_empty() {
                    p.kv("Speed", &sp);
                }
                if !a.ipv4.is_empty() {
                    p.kv("IPv4 address", &a.ipv4.join(", "));
                }
                if !a.ipv6.is_empty() {
                    p.kv("IPv6 address", &a.ipv6.join("\n"));
                }
                if !a.gateways.is_empty() {
                    p.kv("Default gateway", &a.gateways.join(", "));
                }
                if !a.dns.is_empty() {
                    p.kv("DNS servers", &a.dns.join(", "));
                }
            }
            if !a.mac.is_empty() {
                p.kv("Physical address", &a.mac);
            }
            p.gap(6);
        }
    }

    // ---- devices
    fn tile(&self, p: &mut Pen, i: usize, glyph: char, name: &str, sub: &str, hot: Hot) {
        let s = |v| sc(v, self.dpi);
        let (tw, th) = (s(260), s(64));
        let cols = (p.w / tw).max(1);
        let x = p.x + (i as i32 % cols) * tw;
        let y = p.y + (i as i32 / cols) * th;
        let r = gfx::rcw(x, y, tw - s(8), th - s(8));
        if p.hover.as_ref() == Some(&hot) {
            gfx::round_fill(p.dc, &r, s(6), p.t.hover);
        }
        gfx::glyph(p.dc, p.f.icon_lg, glyph, &gfx::rcw(r.left + s(8), r.top, s(36), gfx::height(&r)), p.t.accent);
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
        p.title("Devices and Printers");
        let links: Vec<(String, Hot)> = [
            ("Add a device", "uri:ms-settings:bluetooth"),
            ("Printers & scanners", "uri:ms-settings:printers"),
            ("Device Manager", "run:mmc.exe devmgmt.msc"),
            ("Mouse settings", "cpl:main.cpl"),
            ("Sound", "cpl:mmsys.cpl"),
        ]
        .iter()
        .map(|(l, s)| (l.to_string(), Hot::Act(catalog::parse_spec(s))))
        .chain(std::iter::once(("Refresh".to_string(), Hot::Refresh)))
        .collect();
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(di) = &self.dev else {
            p.para("Loading...", p.t.dim);
            return;
        };
        p.heading(&format!("Printers ({})", di.printers.len()));
        if di.printers.is_empty() {
            p.para("No printers are installed.", p.t.dim);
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
                self.tile(p, n, glyph, &d.name, "Properties", Hot::Device(*i));
            }
            p.y += self.tiles_height(p, devs.len());
        }
    }

    // ---- power
    fn draw_power(&self, p: &mut Pen) {
        let s = |v| sc(v, self.dpi);
        p.title("Choose or customize a power plan");
        p.para("A power plan is a collection of hardware and system settings (like display brightness, sleep, etc.) that manages how your computer uses power.", p.t.dim);
        let links: Vec<(String, Hot)> = [
            ("Change advanced power settings", "cpl:powercfg.cpl,,3"),
            ("Power & sleep settings", "uri:ms-settings:powersleep"),
            ("Choose what the power buttons do", "uri:ms-settings:powersleep"),
            ("Battery saver", "uri:ms-settings:batterysaver"),
        ]
        .iter()
        .map(|(l, s)| (l.to_string(), Hot::Act(catalog::parse_spec(s))))
        .collect();
        p.links_flow(&links, p.f.ui);
        p.gap(8);
        let Some(pi) = &self.power else {
            p.para("Loading...", p.t.dim);
            return;
        };
        p.heading("Power plans");
        if pi.plans.is_empty() {
            p.para("No power plans are available.", p.t.dim);
        }
        for (i, (_, name, active)) in pi.plans.iter().enumerate() {
            let r = gfx::rcw(p.x, p.y, p.w.min(s(520)), s(40));
            let hot = Hot::Plan(i);
            if p.hover.as_ref() == Some(&hot) && !active {
                gfx::round_fill(p.dc, &r, s(4), p.t.hover);
            }
            let c = gfx::rcw(r.left + s(10), r.top + s(11), s(18), s(18));
            gfx::round_frame(p.dc, &c, s(9), if *active { p.t.accent } else { p.t.dim });
            if *active {
                gfx::round_fill(p.dc, &gfx::inflate(&c, -s(4), -s(4)), s(5), p.t.accent);
            }
            gfx::label(p.dc, name, &gfx::rc(r.left + s(40), r.top, r.right - s(110), r.bottom), p.t.text, if *active { p.f.bold } else { p.f.ui });
            if *active {
                gfx::text(p.dc, "Active", &gfx::rc(r.left, r.top, r.right - s(10), r.bottom), p.t.dim, p.f.small, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
            }
            p.hots.push((r, hot));
            p.y += s(44);
        }
    }

    // ------------------------------------------------------------------ messages
    fn on_key(&mut self, vk: u32) -> bool {
        let ctrl = key_down(VK_CONTROL);
        match vk {
            VK_BACK => self.go_back(),
            0x4C if ctrl => self.edit_address(),
            0x73 /*VK_F4*/ => self.edit_address(),
            0x46 if ctrl => unsafe {
                SetFocus(self.search);
                SendMessageW(self.search, EM_SETSEL, 0, -1);
            },
            VK_F3 => unsafe {
                SetFocus(self.search);
            },
            VK_F5 => self.refresh(),
            VK_UP | VK_DOWN if self.page == Page::Programs && !self.prog_view.is_empty() => {
                let pos = self.prog_sel.and_then(|s| self.prog_view.iter().position(|&x| x == s));
                let n = self.prog_view.len();
                let np = match (pos, vk) {
                    (None, _) => 0,
                    (Some(p), VK_UP) => p.saturating_sub(1),
                    (Some(p), _) => (p + 1).min(n - 1),
                };
                self.prog_sel = Some(self.prog_view[np]);
                // keep the row visible (rows start after the header; approximate by index)
                invalidate(self.hwnd);
            }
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
}

/// A line of the sidebar; without a page, a separator with a heading.
struct NavEntry {
    glyph: char,
    label: String,
    page: Option<Page>,
}
/// `own`: show the pages of our own settings, too.
fn nav_entries(own: bool) -> Vec<NavEntry> {
    let mut v = vec![];
    let mut add = |glyph: char, label: &str, page: Option<Page>| v.push(NavEntry { glyph, label: label.into(), page });
    add(gfx::g::HOME, "Control Panel Home", Some(Page::Home));
    add(gfx::g::SETTINGS, "Rusty Explorer", Some(Page::OwnHome));
    if own {
        for (i, a) in own::areas().iter().enumerate() {
            add(a.glyph, a.name, Some(Page::Own(i)));
        }
    }
    add(' ', "Settings", None);
    for (i, c) in engine::catalogue().cats.iter().enumerate() {
        add(c.glyph, &engine::label(c.id).0.unwrap_or_default(), Some(Page::SetCat(i)));
    }
    add(' ', "Control Panel", None);
    for c in CATEGORIES.iter() {
        add(c.glyph, c.name, Some(Page::Category(c.id)));
    }
    add(' ', "", None);
    add(gfx::g::APPS, "All Control Panel Items", Some(Page::All));
    add(' ', "", None);
    add('\u{E74C}', "Programs and Features", Some(Page::Programs));
    add('\u{E7F8}', "System", Some(Page::System));
    add(gfx::g::NETWORK, "Network and Sharing Center", Some(Page::Network));
    add('\u{E749}', "Devices and Printers", Some(Page::Devices));
    add(gfx::g::POWER, "Power Options", Some(Page::Power));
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
}
impl Pen<'_> {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn gap(&mut self, v: i32) {
        self.y += self.s(v);
    }
    fn text_height(&self, s: &str, font: HFONT, w: i32) -> i32 {
        let ws = w_str(s);
        let mut r = gfx::rc(0, 0, w.max(1), 0);
        unsafe {
            SelectObject(self.dc, font);
            DrawTextW(self.dc, ws.as_ptr(), ws.len() as i32, &mut r, DT_WORDBREAK | DT_CALCRECT | DT_NOPREFIX | DT_EDITCONTROL);
        }
        r.bottom
    }
    fn title(&mut self, s: &str) {
        let h = self.s(36);
        gfx::label(self.dc, s, &gfx::rc(self.x, self.y, self.x + self.w - self.reserve, self.y + h), self.t.text, self.f.big);
        self.y += h + self.s(6);
    }
    fn heading(&mut self, s: &str) {
        self.y += self.s(10);
        let h = self.s(28);
        gfx::label(self.dc, s, &gfx::rc(self.x, self.y, self.x + self.w, self.y + h), self.t.text, self.f.title);
        self.y += h;
        gfx::hline(self.dc, self.x, self.x + self.w, self.y, self.t.border);
        self.y += self.s(8);
    }
    fn sub_heading(&mut self, s: &str, tag: &str) {
        let h = self.s(26);
        let w = gfx::measure(self.dc, self.f.bold, s).min(self.w - self.s(160));
        gfx::label(self.dc, s, &gfx::rc(self.x, self.y, self.x + w, self.y + h), self.t.text, self.f.bold);
        if !tag.is_empty() {
            gfx::label(self.dc, tag, &gfx::rc(self.x + w + self.s(12), self.y, self.x + self.w, self.y + h), self.t.dim, self.f.ui);
        }
        self.y += h;
    }
    fn para(&mut self, s: &str, color: COLORREF) {
        if s.is_empty() {
            return;
        }
        let h = self.text_height(s, self.f.ui, self.w);
        gfx::text(self.dc, s, &gfx::rc(self.x, self.y, self.x + self.w, self.y + h), color, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
        self.y += h + self.s(8);
    }
    fn kv(&mut self, k: &str, v: &str) {
        let lw = self.s(190);
        let vw = self.w - lw;
        let h = self.text_height(v, self.f.ui, vw).max(self.s(18));
        gfx::text(self.dc, k, &gfx::rc(self.x, self.y, self.x + lw - self.s(8), self.y + h), self.t.dim, self.f.ui, DT_SINGLELINE | DT_END_ELLIPSIS);
        gfx::text(self.dc, v, &gfx::rc(self.x + lw, self.y, self.x + self.w, self.y + h), self.t.text, self.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
        self.y += h + self.s(6);
    }
    /// A single line link; returns its rect.
    fn link_at(&mut self, x: i32, y: i32, maxw: i32, s: &str, font: HFONT, hot: Hot) -> RECT {
        let tw = gfx::measure(self.dc, font, s).min(maxw.max(1));
        let th = self.text_height("Ag", font, 10_000);
        let r = gfx::rcw(x, y, tw, th + self.s(2));
        let hov = self.hover.as_ref() == Some(&hot);
        gfx::text(self.dc, s, &r, self.t.accent, font, DT_SINGLELINE | DT_END_ELLIPSIS);
        if hov {
            gfx::hline(self.dc, r.left, r.right, r.top + th, self.t.accent);
        }
        self.hots.push((r, hot));
        r
    }
    /// Links laid out left to right, wrapping.
    fn links_flow(&mut self, links: &[(String, Hot)], font: HFONT) {
        let gap = self.s(22);
        let mut x = self.x;
        let mut bottom = self.y;
        for (label, hot) in links {
            let w = gfx::measure(self.dc, font, label);
            if x > self.x && x + w > self.x + self.w {
                x = self.x;
                self.y = bottom + self.s(6);
            }
            let r = self.link_at(x, self.y, self.w, label, font, hot.clone());
            bottom = bottom.max(r.bottom);
            x = r.right + gap;
        }
        self.y = bottom + self.s(8);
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
                        if !self.query.trim().is_empty() {
                            self.build_index();
                        }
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
                let text = get_text(self.addr);
                // takes the focus from it, which hides it
                unsafe { SetFocus(hwnd) };
                if wp == 1 {
                    self.go_to(&text);
                }
                Some(0)
            }
            WM_EDITKEY => {
                match wp {
                    2 => {
                        set_text(self.search, "");
                        unsafe { SetFocus(hwnd) };
                    }
                    3 => unsafe {
                        SetFocus(hwnd);
                    },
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
            WM_SYSKEYDOWN => {
                match wp as u32 {
                    VK_LEFT => self.go_back(),
                    VK_RIGHT => self.go_fwd(),
                    0x44 /*D*/ => self.edit_address(),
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
            assert_eq!(get_text(addr), "Control Panel\\Rusty Explorer");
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
