//! Persistent settings stored in %APPDATA%\RustyExplorer\config.ini using a tiny
//! hand-written INI dialect. FTP passwords are encrypted with DPAPI.
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SectionKind {
    /// User managed list of items.
    Custom,
    /// Automatically lists the drives of the computer.
    Drives,
    /// Automatically lists mapped drives, network locations and FTP servers.
    Network,
    /// What plugins add (OneDrive, Google Drive...): expandable folder trees.
    Cloud,
}

#[derive(Clone, Debug)]
pub struct SidebarItem {
    pub label: String,
    pub target: String,
}
#[derive(Clone, Debug)]
pub struct SidebarSection {
    pub title: String,
    pub kind: SectionKind,
    pub collapsed: bool,
    pub visible: bool,
    pub items: Vec<SidebarItem>,
}
#[derive(Clone, Debug, Default)]
pub struct FtpServerCfg {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub path: String,
}
#[derive(Clone, Debug)]
pub struct NetLocation {
    pub name: String,
    pub path: String,
}

#[derive(Clone, Debug)]
pub struct Config {
    /// 0 = follow system, 1 = dark, 2 = light
    pub theme: u8,
    // ---- file manager
    pub sidebar_width: i32,
    pub sections: Vec<SidebarSection>,
    pub show_hidden: bool,
    pub show_ext: bool,
    /// View of folders (and search results, Recycle Bin): 0 = details,
    /// 1 = large icons, 2 = extra large icons, 3 = medium icons,
    /// 4 = small icons, 5 = list, 6 = tiles, 7 = content.
    pub view_mode: u8,
    /// View of This PC (same values as `view_mode`; tiles by default).
    pub view_thispc: u8,
    /// View of Network and server share lists (same values as `view_mode`).
    pub view_network: u8,
    /// Right side panes of the file manager (at most one is shown).
    pub details_pane: bool,
    pub preview_pane: bool,
    /// Width of the details / preview pane (96 dpi px).
    pub pane_width: i32,
    /// The sidebar ("navigation pane") is shown.
    pub nav_pane: bool,
    /// Tighter rows in the list views.
    pub compact_view: bool,
    /// Check boxes to select items.
    pub item_checkboxes: bool,
    /// Collapsed groups of This PC (comma separated keys: drives, network, folders).
    pub collapsed_groups: String,
    /// Show thumbnails (images, videos, documents...) in the icon views.
    pub show_thumbnails: bool,
    /// The file manager draws a Windows 11 style title bar (tabs in the caption).
    pub modern_titlebar: bool,
    pub sort_col: u8,
    pub sort_asc: bool,
    /// Folders come before files also when sorted by date (sorted by anything else they always do).
    pub date_folders_first: bool,
    pub col_widths: Vec<i32>,
    /// How many threads each kind of work starts with (`Threads`); 0 = automatic.
    pub threads: [u32; 7],
    /// The Transfers window shows the speed graph.
    pub transfer_details: bool,
    /// Look of the Control Panel: 0 Forged, 1 Classic, 2 Modern.
    pub cp_look: u8,
    /// Log detail, 0 errors only .. 4 everything (logging::LEVEL_NAMES).
    pub log_level: u8,
    // ---- plugins (plugins/mod.rs)
    /// Plugins the user turned on / off (bundled plugins are on unless turned off).
    pub plugins_on: Vec<String>,
    pub plugins_off: Vec<String>,
    /// Accounts the user added to plugins, by id (plugins/accounts.rs).
    pub plugin_accounts: Vec<String>,
    /// GitHub repositories in the plugin store, "owner/name" (plugins/repos.rs).
    pub plugin_repos: Vec<String>,
    /// Safe mode after repeated crashes: DLL plugins stay off until the user turns them back on.
    pub plugins_safe_mode: bool,
    pub confirm_delete: bool,
    // ---- Folder Options (page "Folder Options" of cpanel/own.rs)
    /// Where a new window or tab opens: 0 This PC, 1 the user's folder, 2 Desktop, 3 Documents, 4 Downloads, 5 Recent.
    pub open_to: u8,
    /// A folder opens in a window of its own instead of the same one.
    pub own_window: bool,
    /// One click opens an item and pointing at it selects it.
    pub single_click: bool,
    /// With `single_click`: names are always underlined (off: only when pointed at).
    pub underline_always: bool,
    /// Remember and show the files opened last.
    pub recent_files: bool,
    /// Remember and show the folders opened most.
    pub frequent_folders: bool,
    /// The icon of the file's type in a corner of its thumbnail.
    pub thumb_type_icon: bool,
    /// A description pops up when pointing at an item.
    pub item_tips: bool,
    /// That description has the size and contents of folders.
    pub tip_sizes: bool,
    /// The title of the window is the whole path.
    pub title_full_path: bool,
    /// Show protected operating system files (hidden and system) too; needs `show_hidden`.
    pub show_system: bool,
    /// Drives without a disk or card in them aren't listed.
    pub hide_empty_drives: bool,
    /// Don't ask before merging folders with the same name.
    pub hide_merge_conflicts: bool,
    /// Open the folder windows again at the next sign-in.
    pub restore_windows: bool,
    /// Drives show their letter.
    pub drive_letters: bool,
    /// Names of compressed files in blue, encrypted ones in green.
    pub color_ntfs: bool,
    /// The preview pane uses the previews of installed programs (prevhost.rs).
    pub preview_handlers: bool,
    /// The bar at the bottom of the window.
    pub status_bar: bool,
    /// Typing in the list goes to the search box (off: selects the item).
    pub type_to_search: bool,
    /// Sidebar: cloud folders show whether they are on this PC.
    pub nav_cloud_status: bool,
    /// Sidebar: open the tree down to the current folder.
    pub nav_follow: bool,
    /// Sidebar: a tree with every folder of this PC.
    pub nav_all_folders: bool,
    /// Sidebar: the libraries of Windows.
    pub nav_libraries: bool,
    /// Search also looks in system folders (search.rs).
    pub search_system: bool,
    /// Search looks inside ZIP and CAB files.
    pub search_archives: bool,
    /// Search looks inside files, not only at their names.
    pub search_contents: bool,
    pub ftp: Vec<FtpServerCfg>,
    pub netlocs: Vec<NetLocation>,
    // ---- taskbar / shell
    pub pinned: Vec<String>,
    /// The pins of the Windows taskbar were taken over, or there was no need (winimport::first_time).
    pub taskbar_imported: bool,
    /// The same for the network locations of Windows (winimport::network_once).
    pub network_imported: bool,
    pub start_pins: Vec<String>,
    /// Files the user keeps in the jump list of a program: "its id|path".
    pub jump_pins: Vec<String>,
    // ---- what stays on the screen (floating.rs)
    /// Panels of plugins the user pinned: "is it open|place|plugin|panel" (plugpanel.rs).
    pub panel_pins: Vec<String>,
    pub live: bool,
    /// Where live notifications appear: an index in live::PLACES.
    pub live_at: u8,
    /// Who may not show any (live.rs).
    pub live_off: Vec<String>,
    /// What was typed in Run, the last one first.
    pub run_history: Vec<String>,
    /// Windows' own list was taken over.
    pub run_imported: bool,
    /// Those the user dragged somewhere else: "place|sender|kind".
    pub live_places: Vec<String>,
    /// Programs chosen with "Always" to open a type of file: extension, and the program (openwith.rs).
    pub openwith: Vec<(String, String)>,
    /// Ask again for a type of file with a default program when a new one for it was installed.
    pub openwith_new: bool,
    /// The ones that were already shown as new: extension, and the kind of file (ProgId) of the program.
    pub openwith_seen: Vec<(String, String)>,
    /// Programs a type of file was opened with by hand, the last one first: extension and program.
    pub openwith_used: Vec<(String, String)>,
    /// Notification area icons on the taskbar, in order (icon keys).
    pub tray_shown: Vec<String>,
    /// The icons beside the clock, from the start of the bar, as the user dragged them ("net", "volume",
    /// "plugin/<id>/<panel>"; see taskbar::order_icons). Empty: as they come.
    pub tb_icons: Vec<String>,
    /// Those of them that go before the hidden icons.
    pub tb_before: Vec<String>,
    /// And those at the start of the bar, before the Start button.
    pub tb_left: Vec<String>,
    /// The calendar pinned to the screen: see flyouts::Kept.
    pub cal_pin: String,
    /// The same of the notifications.
    pub bell_pin: String,
    /// Icons in the hidden-icons flyout, in order.
    pub tray_hidden: Vec<String>,
    /// Icons that appear for the first time go to the hidden-icons flyout.
    pub tray_new_hidden: bool,
    pub tb_autohide: bool,
    /// Screen edge: 0 bottom, 1 top, 2 left, 3 right.
    pub tb_edge: u8,
    /// Button alignment: 0 start (left / top), 1 center.
    pub tb_align: u8,
    /// Live window previews when hovering taskbar buttons.
    pub tb_previews: bool,
    pub tb_height: i32,
    pub tb_labels: bool,
    pub tb_all_monitors: bool,
    /// With a taskbar on every display, which ones show a window's button:
    /// 0 = all taskbars, 1 = main taskbar and the one where the window is,
    /// 2 = only the taskbar where the window is.
    pub tb_apps_on: u8,
    pub clock_seconds: bool,
    /// The watch above the calendar: watch::ANALOG, DIGITAL or BOTH.
    pub clock_face: u8,
    /// The calendar of new events (a key of calendar.rs; empty = the one on this PC).
    pub cal_default: String,
    /// Calendars whose events aren't shown.
    pub cal_hidden: Vec<String>,
    pub dnd: bool,
    /// What turns do not disturb on by itself (`quiet::Rules`); empty = Windows' defaults.
    pub dnd_rules: String,
    pub desktop_icons: bool,
    /// Desktop icons fill columns from the top left in name order (off: they stay where dragged).
    pub desktop_auto_arrange: bool,
    /// Windows' Calculator, Notepad and Snipping Tool open ours (standin.rs).
    pub our_calc: bool,
    pub our_notepad: bool,
    /// Rusty Shell in the place of Microsoft's ShellAppRuntime.exe, when it is installed (`apphost.rs`).
    pub own_shell: bool,
    pub our_snip: bool,
    /// Dragged desktop icons snap to the icon grid.
    pub desktop_grid: bool,
    /// Windows are drawn with the graphics card (shared/gpu.rs); read when a process starts.
    pub gpu: bool,
    // ---- window snapping (snap.rs)
    pub snap_enabled: bool,
    pub snap_assist: bool,
    /// Screen recording: record system (desktop) audio by default.
    pub rec_sys_audio: bool,
    /// Screen recording: record the microphone by default.
    pub rec_mic: bool,
    /// Screen recording video bitrate in Mbit/s; 0 = automatic (by resolution).
    pub rec_bitrate_mbps: u32,
    /// A screenshot opens in Rusty Snipping Tool at once, without its notification.
    pub snip_open: bool,
    /// What a new snip starts as: 0 = like the last one, 1 = a picture, 2 = a video.
    pub snip_start: u8,
    /// 0 = as Windows is set, 1 = always, 2 = never.
    pub animations: u8,
    /// The pop-up of the volume and brightness keys.
    pub osd: bool,
    /// The icon to remove drives safely, while there is one.
    pub tb_eject: bool,
    /// The last emoji used, newest first.
    pub emoji_recent: String,
    /// The language of dictation ("es-UY"); empty = the one of the keyboard.
    pub dictate_lang: String,
    pub clip_history: bool,
    /// Our Alt+Tab instead of the one of Windows.
    pub alt_tab: bool,
    /// "Show in folder" of other programs opens our file manager.
    pub show_folder: bool,
    /// Screenshots open in the window of it that is there, instead of a new one.
    pub snip_reuse: bool,
    // ---- our own tools (hotkeys.rs has their shortcuts, as "Win+Shift+C")
    /// Command Palette (palette.rs).
    pub pal_on: bool,
    pub pal_key: String,
    /// Color Picker (colorpick.rs).
    pub pick_on: bool,
    pub pick_key: String,
    /// The format that is copied, one of `colorpick::IDS`; and the ones its window lists.
    pub pick_format: String,
    pub pick_formats: Vec<String>,
    /// The name of the color beside the mouse.
    pub pick_name: bool,
    /// The last colors, "rrggbb", newest first.
    pub pick_recent: Vec<String>,
    /// Always on top (ontop.rs).
    pub top_on: bool,
    pub top_key: String,
    pub top_border: bool,
    /// "rrggbb"; empty = the accent color.
    pub top_color: String,
    /// In percent.
    pub top_opacity: u32,
    /// In pixels at 96 DPI.
    pub top_width: u32,
    pub top_round: bool,
    pub top_sound: bool,
    /// Also while a game or another program fills the screen.
    pub top_games: bool,
    /// Programs that are never pinned ("outlook.exe").
    pub top_excluded: Vec<String>,
    /// Shows the calendar.
    pub cal_key: String,
    /// The Office key (officekeys.rs), and what its shortcuts open: the id of one, "<name>\t<target>".
    pub office_keys: bool,
    pub office_apps: Vec<(String, String)>,
    // ---- audio (audio/)
    /// The tab the volume panel opens on: the id of the plugin it is of, empty for the apps.
    pub mixer_tab: String,
}

/// Work that is shared out between threads: the places in `Config::threads`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Threads {
    Copy,
    Move,
    Delete,
    Recycle,
    Ftp,
    Search,
    Thumbnails,
}
pub const MAX_THREADS: u32 = 32;
/// What "Automatic" means on this PC.
pub fn auto_threads(k: Threads) -> usize {
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    match k {
        Threads::Search => (cores / 2).clamp(2, 6),
        Threads::Thumbnails => (cores / 2).clamp(2, 8),
        _ => cores.clamp(2, 8),
    }
}
/// How many threads this kind of work starts with.
pub fn threads(k: Threads) -> usize {
    let n = get().threads[k as usize];
    if n == 0 { auto_threads(k) } else { n.min(MAX_THREADS) as usize }
}

pub const EDGE_BOTTOM: u8 = 0;
pub const EDGE_TOP: u8 = 1;
pub const EDGE_LEFT: u8 = 2;
pub const EDGE_RIGHT: u8 = 3;

impl Config {
    pub fn tb_vertical(&self) -> bool {
        self.tb_edge == EDGE_LEFT || self.tb_edge == EDGE_RIGHT
    }
}

impl Default for Config {
    fn default() -> Self {
        let mut quick = vec![];
        let home = known_folder(&folders::PROFILE).unwrap_or_else(|| expand_env("%USERPROFILE%"));
        quick.push(SidebarItem { label: "Home".into(), target: home });
        for (label, id) in [
            ("Desktop", folders::DESKTOP),
            ("Downloads", folders::DOWNLOADS),
            ("Documents", folders::DOCUMENTS),
            ("Pictures", folders::PICTURES),
            ("Music", folders::MUSIC),
            ("Videos", folders::VIDEOS),
        ] {
            if let Some(p) = known_folder(&id) {
                quick.push(SidebarItem { label: label.into(), target: p });
            }
        }
        Config {
            theme: 0,
            sidebar_width: 230,
            sections: vec![
                SidebarSection { title: "Quick access".into(), kind: SectionKind::Custom, collapsed: false, visible: true, items: quick },
                SidebarSection {
                    title: "Places".into(),
                    kind: SectionKind::Custom,
                    collapsed: false,
                    visible: true,
                    items: vec![
                        SidebarItem { label: "This PC".into(), target: "shell:thispc".into() },
                        SidebarItem { label: "Network".into(), target: "shell:network".into() },
                        SidebarItem { label: "Recycle Bin".into(), target: "shell:recycle".into() },
                    ],
                },
                SidebarSection { title: "Cloud".into(), kind: SectionKind::Cloud, collapsed: false, visible: true, items: vec![] },
                SidebarSection { title: "Drives".into(), kind: SectionKind::Drives, collapsed: false, visible: true, items: vec![] },
                SidebarSection { title: "Network".into(), kind: SectionKind::Network, collapsed: false, visible: true, items: vec![] },
            ],
            show_hidden: false,
            show_ext: true,
            view_mode: 0,
            view_thispc: 6,
            view_network: 6,
            details_pane: false,
            preview_pane: false,
            pane_width: 320,
            nav_pane: true,
            compact_view: false,
            item_checkboxes: false,
            collapsed_groups: "folders".into(),
            show_thumbnails: true,
            modern_titlebar: true,
            sort_col: 0,
            sort_asc: true,
            date_folders_first: false,
            col_widths: vec![300, 190, 140, 100],
            log_level: 3,
            plugins_on: vec![],
            plugins_off: vec![],
            plugin_accounts: vec![],
            plugin_repos: vec![],
            plugins_safe_mode: false,
            transfer_details: false,
            cp_look: 0,
            threads: [0; 7],
            confirm_delete: true,
            open_to: 0,
            own_window: false,
            single_click: false,
            underline_always: false,
            recent_files: false,
            frequent_folders: false,
            thumb_type_icon: true,
            item_tips: true,
            tip_sizes: true,
            title_full_path: false,
            show_system: false,
            hide_empty_drives: true,
            hide_merge_conflicts: true,
            restore_windows: false,
            drive_letters: true,
            color_ntfs: false,
            preview_handlers: true,
            status_bar: true,
            type_to_search: false,
            nav_cloud_status: false,
            nav_follow: false,
            nav_all_folders: false,
            nav_libraries: false,
            search_system: true,
            search_archives: false,
            search_contents: false,
            ftp: vec![],
            netlocs: vec![],
            pinned: vec![],
            taskbar_imported: false,
            network_imported: false,
            start_pins: vec![],
            jump_pins: vec![],
            panel_pins: vec![],
            live: true,
            live_at: crate::live::TOP_RIGHT,
            live_off: vec![],
            run_history: vec![],
            run_imported: false,
            live_places: vec![],
            openwith: vec![],
            openwith_new: true,
            openwith_seen: vec![],
            openwith_used: vec![],
            tray_shown: vec![],
            tb_icons: vec![],
            tb_before: vec![],
            tb_left: vec![],
            cal_pin: String::new(),
            bell_pin: String::new(),
            tray_hidden: vec![],
            tray_new_hidden: false,
            tb_autohide: false,
            tb_edge: 0,
            tb_align: 0,
            tb_previews: true,
            tb_height: 44,
            tb_labels: false,
            tb_all_monitors: true,
            tb_apps_on: 0,
            clock_seconds: false,
            clock_face: crate::watch::BOTH,
            cal_default: String::new(),
            cal_hidden: vec![],
            dnd: false,
            dnd_rules: String::new(),
            desktop_icons: true,
            desktop_auto_arrange: false,
            our_calc: true,
            our_notepad: true,
            own_shell: true,
            our_snip: true,
            desktop_grid: true,
            gpu: false,
            snap_enabled: true,
            snap_assist: true,
            rec_sys_audio: true,
            rec_mic: false,
            rec_bitrate_mbps: 0,
            snip_open: false,
            snip_start: 0,
            animations: 0,
            osd: true,
            tb_eject: true,
            emoji_recent: String::new(),
            dictate_lang: String::new(),
            clip_history: true,
            alt_tab: true,
            show_folder: true,
            snip_reuse: false,
            pal_on: true,
            pal_key: "Win+Alt+Space".into(),
            pick_on: true,
            pick_key: "Win+Shift+C".into(),
            pick_format: "hex".into(),
            pick_formats: ["hex", "rgb", "hsl"].map(String::from).to_vec(),
            pick_name: false,
            pick_recent: vec![],
            top_on: true,
            top_key: "Win+Ctrl+T".into(),
            top_border: true,
            top_color: String::new(),
            top_opacity: 100,
            top_width: 6,
            top_round: true,
            top_sound: true,
            top_games: false,
            top_excluded: vec![],
            cal_key: "Win+Ctrl+C".into(),
            office_keys: true,
            office_apps: vec![],
            mixer_tab: String::new(),
        }
    }
}

static CONFIG: OnceLock<Mutex<Config>> = OnceLock::new();
static GENERATION: AtomicU64 = AtomicU64::new(1);

pub fn config_dir() -> String {
    // Separate settings folder (portable installs, tests).
    if let Some(d) = std::env::var_os("BS_CONFIG_DIR") {
        return d.to_string_lossy().to_string();
    }
    let base = known_folder(&folders::ROAMING_APPDATA).unwrap_or_else(|| expand_env("%APPDATA%"));
    let dir = join_path(&base, "RustyExplorer");
    // Settings from when the app was called BetterShell move to the new folder once.
    static MIGRATE: std::sync::Once = std::sync::Once::new();
    MIGRATE.call_once(|| {
        let legacy = join_path(&base, "BetterShell");
        if !std::path::Path::new(&dir).exists() && std::path::Path::new(&legacy).is_dir() {
            let _ = std::fs::rename(&legacy, &dir);
        }
    });
    dir
}
fn config_path() -> String {
    join_path(&config_dir(), "config.ini")
}

pub fn get() -> ConfigGuard {
    // A second `get()` on a thread that already holds the guard (easy to write by accident:
    // a guard used inside a struct literal or `if let` lives to the end of it) would wait on
    // itself forever, and every other thread reading the settings would freeze behind it.
    // Fail loudly instead: the panic is logged with a backtrace and the window procedure
    // trampoline survives it.
    if HELD.with(|h| h.replace(true)) {
        error!("config::get() called while this thread already holds the config lock\r\n{}", crate::logging::current_stack());
        panic!("config::get() re-entered on the same thread (would deadlock)");
    }
    ConfigGuard(CONFIG.get_or_init(|| Mutex::new(load())).lock().unwrap_or_else(|e| e.into_inner()), false)
}

thread_local! {
    static HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The locked configuration (see `get`).
pub struct ConfigGuard(MutexGuard<'static, Config>, bool);
impl Drop for ConfigGuard {
    fn drop(&mut self) {
        // (it may have been changed; the lock is still ours here)
        if self.1 {
            *SHARED.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        let _ = HELD.try_with(|h| h.set(false));
    }
}
impl std::ops::Deref for ConfigGuard {
    type Target = Config;
    fn deref(&self) -> &Config {
        &self.0
    }
}
impl std::ops::DerefMut for ConfigGuard {
    fn deref_mut(&mut self) -> &mut Config {
        self.1 = true;
        &mut self.0
    }
}
static SHARED: Mutex<Option<Arc<Config>>> = Mutex::new(None);
/// The configuration to read, one copy for everybody until it changes: for what is drawn or asked often.
pub fn shared() -> Arc<Config> {
    let c = get();
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| Arc::new(c.clone())).clone()
}
/// Snapshot of the configuration.
pub fn snapshot() -> Config {
    get().clone()
}
/// Mutate, persist and broadcast the change to all windows.
pub fn update(f: impl FnOnce(&mut Config)) {
    let data = {
        let mut c = get();
        f(&mut c);
        crate::logging::set_level(c.log_level);
        crate::standin::set(&c);
        crate::hotkeys::set(&c);
        crate::util::set_animations(c.animations);
        crate::switcher::set(c.alt_tab);
        serialize(&c)
    };
    let _ = std::fs::create_dir_all(config_dir());
    let tmp = format!("{}.tmp", config_path());
    if std::fs::write(&tmp, data).is_ok() {
        unsafe { MoveFileExW(wz(&tmp).as_ptr(), wz(&config_path()).as_ptr(), MOVEFILE_REPLACE_EXISTING) };
    }
    GENERATION.fetch_add(1, Ordering::Relaxed);
    crate::app::broadcast(crate::app::WM_APP_CONFIG, 0, 0);
    tell_others();
}

/// Re-read config.ini (another Rusty Explorer process changed it) and tell
/// this process's windows.
pub fn reload() {
    let fresh = load();
    crate::util::set_animations(fresh.animations);
    *get() = fresh;
    GENERATION.fetch_add(1, Ordering::Relaxed);
    crate::app::broadcast(crate::app::WM_APP_CONFIG, 0, 0);
}

/// Every Rusty Explorer process has a message-only IPC window; ask the others
/// to reload (e.g. settings changed from a file manager process must update
/// the shell's taskbar right away).
pub fn tell_others() {
    let own = crate::app::IPC_HWND.load(Ordering::SeqCst);
    let class = wz(crate::notify::IPC_CLASS);
    let mut after = 0;
    for _ in 0..64 {
        let h = unsafe { FindWindowExW(HWND_MESSAGE, after, class.as_ptr(), std::ptr::null()) };
        if h == 0 {
            break;
        }
        if h != own {
            unsafe { PostMessageW(h, crate::app::WM_APP_CONFIG_RELOAD, 0, 0) };
        }
        after = h;
    }
}

fn load() -> Config {
    let c = match std::fs::read_to_string(config_path()) {
        Ok(s) => parse(&s),
        Err(_) => Config::default(),
    };
    crate::logging::set_level(c.log_level);
    crate::standin::set(&c);
    crate::hotkeys::set(&c);
    crate::util::set_animations(c.animations);
    crate::switcher::set(c.alt_tab);
    c
}

fn b(v: &str) -> bool {
    matches!(v.trim(), "1" | "true" | "yes")
}
fn bs(v: bool) -> &'static str {
    if v {
        "1"
    } else {
        "0"
    }
}
fn clean(s: &str) -> String {
    s.replace(['\r', '\n', '|'], " ")
}

pub(crate) fn parse(text: &str) -> Config {
    let mut c = Config::default();
    let mut blocks: Vec<(String, Vec<(String, String)>)> = vec![];
    for line in text.lines() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        if l.starts_with('[') && l.ends_with(']') {
            blocks.push((l[1..l.len() - 1].trim().to_ascii_lowercase(), vec![]));
            continue;
        }
        if let (Some(i), Some(last)) = (l.find('='), blocks.last_mut()) {
            last.1.push((l[..i].trim().to_ascii_lowercase(), l[i + 1..].trim().to_string()));
        }
    }
    let mut sections = vec![];
    let mut saw_sections = false;
    for (name, kv) in blocks {
        match name.as_str() {
            "general" => {
                for (k, v) in kv {
                    match k.as_str() {
                        "theme" => c.theme = v.parse().unwrap_or(0),
                        "sidebar_width" => c.sidebar_width = v.parse().unwrap_or(230),
                        "show_hidden" => c.show_hidden = b(&v),
                        "show_ext" => c.show_ext = b(&v),
                        "view_mode" => c.view_mode = v.parse::<u8>().unwrap_or(0).min(7),
                        "view_thispc" => c.view_thispc = v.parse::<u8>().unwrap_or(6).min(7),
                        "view_network" => c.view_network = v.parse::<u8>().unwrap_or(6).min(7),
                        "details_pane" => c.details_pane = b(&v),
                        "preview_pane" => c.preview_pane = b(&v),
                        "pane_width" => c.pane_width = v.parse::<i32>().unwrap_or(320).clamp(160, 900),
                        "nav_pane" => c.nav_pane = b(&v),
                        "compact_view" => c.compact_view = b(&v),
                        "item_checkboxes" => c.item_checkboxes = b(&v),
                        "collapsed_groups" => c.collapsed_groups = v,
                        "show_thumbnails" => c.show_thumbnails = b(&v),
                        "modern_titlebar" => c.modern_titlebar = b(&v),
                        "sort_col" => c.sort_col = v.parse().unwrap_or(0),
                        "sort_asc" => c.sort_asc = b(&v),
                        "date_folders_first" => c.date_folders_first = b(&v),
                        "col_widths" => {
                            let w: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                            if w.len() == 4 {
                                c.col_widths = w;
                            }
                        }
                        "log_level" => c.log_level = v.trim().parse::<u8>().unwrap_or(3).min(4),
                        "plugins_on" => c.plugins_on = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "plugins_off" => c.plugins_off = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "plugin_repos" => c.plugin_repos = v.split(',').filter_map(crate::plugins::repos::parse_repo).collect(),
                        "plugin_accounts" => c.plugin_accounts = v.split(',').map(|x| x.trim().to_string()).filter(|x| crate::plugins::accounts::valid(x)).collect(),
                        "plugins_safe_mode" => c.plugins_safe_mode = b(&v),
                        "transfer_details" => c.transfer_details = b(&v),
                        "cp_look" => c.cp_look = v.parse().unwrap_or(0).min(2),
                        "threads" => {
                            for (t, x) in c.threads.iter_mut().zip(v.split(',')) {
                                *t = x.trim().parse::<u32>().unwrap_or(0).min(MAX_THREADS);
                            }
                        }
                        // one number for all transfers, before there was one for each kind
                        "transfer_threads" => {
                            let n = v.trim().parse::<u32>().unwrap_or(0).min(MAX_THREADS);
                            if n as usize != auto_threads(Threads::Copy) {
                                for k in [Threads::Copy, Threads::Move, Threads::Delete, Threads::Ftp] {
                                    c.threads[k as usize] = n;
                                }
                            }
                        }
                        "confirm_delete" => c.confirm_delete = b(&v),
                        "open_to" => c.open_to = v.trim().parse::<u8>().unwrap_or(0).min(5),
                        "own_window" => c.own_window = b(&v),
                        "single_click" => c.single_click = b(&v),
                        "underline_always" => c.underline_always = b(&v),
                        "recent_files" => c.recent_files = b(&v),
                        "frequent_folders" => c.frequent_folders = b(&v),
                        "thumb_type_icon" => c.thumb_type_icon = b(&v),
                        "item_tips" => c.item_tips = b(&v),
                        "tip_sizes" => c.tip_sizes = b(&v),
                        "title_full_path" => c.title_full_path = b(&v),
                        "show_system" => c.show_system = b(&v),
                        "hide_empty_drives" => c.hide_empty_drives = b(&v),
                        "hide_merge_conflicts" => c.hide_merge_conflicts = b(&v),
                        "restore_windows" => c.restore_windows = b(&v),
                        "drive_letters" => c.drive_letters = b(&v),
                        "color_ntfs" => c.color_ntfs = b(&v),
                        "preview_handlers" => c.preview_handlers = b(&v),
                        "status_bar" => c.status_bar = b(&v),
                        "type_to_search" => c.type_to_search = b(&v),
                        "nav_cloud_status" => c.nav_cloud_status = b(&v),
                        "nav_follow" => c.nav_follow = b(&v),
                        "nav_all_folders" => c.nav_all_folders = b(&v),
                        "nav_libraries" => c.nav_libraries = b(&v),
                        "search_system" => c.search_system = b(&v),
                        "search_archives" => c.search_archives = b(&v),
                        "search_contents" => c.search_contents = b(&v),
                        "tb_autohide" => c.tb_autohide = b(&v),
                        "tb_top" => {
                            // Settings from before tb_edge existed.
                            if b(&v) {
                                c.tb_edge = 1
                            }
                        }
                        "tb_edge" => c.tb_edge = v.parse::<u8>().unwrap_or(0).min(3),
                        "tb_align" => c.tb_align = v.parse::<u8>().unwrap_or(0).min(1),
                        "tb_previews" => c.tb_previews = b(&v),
                        "tb_height" => c.tb_height = v.parse::<i32>().unwrap_or(44).clamp(28, 96),
                        "tb_titles" => c.tb_labels = b(&v),
                        "tb_icons" => c.tb_icons = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "tb_before" => c.tb_before = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "tb_left" => c.tb_left = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "cal_pin" => c.cal_pin = v.trim().to_string(),
                        "bell_pin" => c.bell_pin = v.trim().to_string(),
                        "tb_all_monitors" => c.tb_all_monitors = b(&v),
                        "tb_apps_on" => c.tb_apps_on = v.trim().parse::<u8>().unwrap_or(0).min(2),
                        "clock_seconds" => c.clock_seconds = b(&v),
                        "clock_face" => c.clock_face = v.trim().parse::<u8>().unwrap_or(crate::watch::BOTH).min(2),
                        "cal_default" => c.cal_default = v.clone(),
                        "cal_hidden" => c.cal_hidden = v.split('\t').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "dnd" => c.dnd = b(&v),
                        "live" => c.live = b(&v),
                        "live_at" => c.live_at = v.trim().parse::<u8>().ok().filter(|n| (*n as usize) < crate::live::PLACES.len()).unwrap_or(crate::live::TOP_RIGHT),
                        "dnd_rules" => c.dnd_rules = v.clone(),
                        "desktop_icons" => c.desktop_icons = b(&v),
                        "desktop_auto_arrange" => c.desktop_auto_arrange = b(&v),
                        "our_calculator" => c.our_calc = b(&v),
                        "our_notepad" => c.our_notepad = b(&v),
                        "own_shell" => c.own_shell = b(&v),
                        "openwith_new" => c.openwith_new = b(&v),
                        "our_snipping_tool" => c.our_snip = b(&v),
                        "desktop_grid" => c.desktop_grid = b(&v),
                        "gpu" => c.gpu = b(&v),
                        "snap_enabled" => c.snap_enabled = b(&v),
                        "snap_assist" => c.snap_assist = b(&v),
                        "taskbar_imported" => c.taskbar_imported = b(&v),
                        "run_imported" => c.run_imported = b(&v),
                        "network_imported" => c.network_imported = b(&v),
                        "tray_new_hidden" => c.tray_new_hidden = b(&v),
                        "rec_sys_audio" => c.rec_sys_audio = b(&v),
                        "rec_mic" => c.rec_mic = b(&v),
                        "animations" => c.animations = v.trim().parse().unwrap_or(0).min(2),
                        "osd" => c.osd = b(&v),
                        "tb_eject" => c.tb_eject = b(&v),
                        "emoji_recent" => c.emoji_recent = v,
                        "dictate_lang" => c.dictate_lang = v,
                        "clip_history" => c.clip_history = b(&v),
                        "alt_tab" => c.alt_tab = b(&v),
                        "show_folder" => c.show_folder = b(&v),
                        "snip_start" => c.snip_start = v.trim().parse().unwrap_or(0).min(2),
                        "snip_open" => c.snip_open = b(&v),
                        "snip_reuse" => c.snip_reuse = b(&v),
                        "pal_on" => c.pal_on = b(&v),
                        "pal_key" => c.pal_key = v.trim().to_string(),
                        "pick_on" => c.pick_on = b(&v),
                        "pick_key" => c.pick_key = v.trim().to_string(),
                        "pick_format" => c.pick_format = v.trim().to_string(),
                        "pick_formats" => c.pick_formats = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "pick_name" => c.pick_name = b(&v),
                        "pick_recent" => c.pick_recent = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "top_on" => c.top_on = b(&v),
                        "top_key" => c.top_key = v.trim().to_string(),
                        "top_border" => c.top_border = b(&v),
                        "top_color" => c.top_color = v.trim().to_string(),
                        "top_opacity" => c.top_opacity = v.trim().parse::<u32>().unwrap_or(100).clamp(10, 100),
                        "top_width" => c.top_width = v.trim().parse::<u32>().unwrap_or(6).clamp(1, 30),
                        "top_round" => c.top_round = b(&v),
                        "top_sound" => c.top_sound = b(&v),
                        "top_games" => c.top_games = b(&v),
                        "top_excluded" => c.top_excluded = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect(),
                        "cal_key" => c.cal_key = v.trim().to_string(),
                        "office_keys" => c.office_keys = b(&v),
                        "rec_bitrate_mbps" => c.rec_bitrate_mbps = v.trim().parse::<u32>().unwrap_or(0).min(100),
                        "mixer_tab" => c.mixer_tab = v.trim().to_string(),
                        _ => {}
                    }
                }
            }
            "section" => {
                saw_sections = true;
                let mut s = SidebarSection { title: "Section".into(), kind: SectionKind::Custom, collapsed: false, visible: true, items: vec![] };
                for (k, v) in kv {
                    match k.as_str() {
                        "title" => s.title = v,
                        "kind" => {
                            s.kind = match v.as_str() {
                                "drives" => SectionKind::Drives,
                                "network" => SectionKind::Network,
                                "cloud" => SectionKind::Cloud,
                                _ => SectionKind::Custom,
                            }
                        }
                        "collapsed" => s.collapsed = b(&v),
                        "visible" => s.visible = b(&v),
                        "item" => {
                            if let Some(i) = v.find('|') {
                                s.items.push(SidebarItem { label: v[..i].to_string(), target: v[i + 1..].to_string() });
                            }
                        }
                        _ => {}
                    }
                }
                sections.push(s);
            }
            "ftp" => {
                let mut f = FtpServerCfg { port: 21, path: "/".into(), ..Default::default() };
                for (k, v) in kv {
                    match k.as_str() {
                        "id" => f.id = v,
                        "name" => f.name = v,
                        "host" => f.host = v,
                        "port" => f.port = v.parse().unwrap_or(21),
                        "user" => f.user = v,
                        "pass" => f.pass = unprotect(&v).unwrap_or_default(),
                        "path" => f.path = v,
                        _ => {}
                    }
                }
                if !f.host.is_empty() {
                    if f.id.is_empty() {
                        f.id = new_id();
                    }
                    c.ftp.push(f);
                }
            }
            "netloc" => {
                let mut n = NetLocation { name: String::new(), path: String::new() };
                for (k, v) in kv {
                    match k.as_str() {
                        "name" => n.name = v,
                        "path" => n.path = v,
                        _ => {}
                    }
                }
                if !n.path.is_empty() {
                    if n.name.is_empty() {
                        n.name = n.path.clone();
                    }
                    c.netlocs.push(n);
                }
            }
            "pinned" => c.pinned = kv.into_iter().filter(|(k, _)| k == "app").map(|(_, v)| v).collect(),
            "startpins" => c.start_pins = kv.into_iter().filter(|(k, _)| k == "app").map(|(_, v)| v).collect(),
            "jumppins" => c.jump_pins = kv.into_iter().filter(|(k, _)| k == "item").map(|(_, v)| v).collect(),
            "panelpins" => c.panel_pins = kv.into_iter().filter(|(k, _)| k == "item").map(|(_, v)| v).collect(),
            "runhistory" => c.run_history = kv.into_iter().filter(|(k, _)| k == "item").map(|(_, v)| v).collect(),
            "liveoff" => c.live_off = kv.into_iter().filter(|(k, _)| k == "item").map(|(_, v)| v).collect(),
            "liveplaces" => c.live_places = kv.into_iter().filter(|(k, _)| k == "item").map(|(_, v)| v).collect(),
            "openwith" => c.openwith = kv,
            "openwithseen" => c.openwith_seen = kv,
            "openwithused" => c.openwith_used = kv,
            "officeapps" => c.office_apps = kv,
            "trayshown" => c.tray_shown = kv.into_iter().filter(|(k, _)| k == "icon").map(|(_, v)| v).collect(),
            "trayhidden" => c.tray_hidden = kv.into_iter().filter(|(k, _)| k == "icon").map(|(_, v)| v).collect(),
            _ => {}
        }
    }
    if saw_sections {
        // configs from before plugins: add the Cloud section above Drives
        if !sections.iter().any(|s| s.kind == SectionKind::Cloud) {
            let at = sections.iter().position(|s| s.kind == SectionKind::Drives).unwrap_or(sections.len());
            sections.insert(at, SidebarSection { title: "Cloud".into(), kind: SectionKind::Cloud, collapsed: false, visible: true, items: vec![] });
        }
        c.sections = sections;
    }
    c
}

pub(crate) fn serialize(c: &Config) -> String {
    let mut s = String::from("# Rusty Explorer configuration. Edited by the application; safe to edit by hand.\n\n[general]\n");
    let mut kv = |k: &str, v: String| {
        s.push_str(k);
        s.push('=');
        s.push_str(&v);
        s.push('\n');
    };
    kv("theme", c.theme.to_string());
    kv("sidebar_width", c.sidebar_width.to_string());
    kv("show_hidden", bs(c.show_hidden).into());
    kv("show_ext", bs(c.show_ext).into());
    kv("view_mode", c.view_mode.to_string());
    kv("view_thispc", c.view_thispc.to_string());
    kv("view_network", c.view_network.to_string());
    kv("details_pane", bs(c.details_pane).into());
    kv("preview_pane", bs(c.preview_pane).into());
    kv("pane_width", c.pane_width.to_string());
    kv("nav_pane", bs(c.nav_pane).into());
    kv("compact_view", bs(c.compact_view).into());
    kv("item_checkboxes", bs(c.item_checkboxes).into());
    kv("collapsed_groups", clean(&c.collapsed_groups));
    kv("show_thumbnails", bs(c.show_thumbnails).into());
    kv("modern_titlebar", bs(c.modern_titlebar).into());
    kv("sort_col", c.sort_col.to_string());
    kv("sort_asc", bs(c.sort_asc).into());
    kv("date_folders_first", bs(c.date_folders_first).into());
    kv("col_widths", c.col_widths.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(","));
    kv("transfer_details", (c.transfer_details as u8).to_string());
    kv("cp_look", c.cp_look.to_string());
    kv("threads", c.threads.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(","));
    kv("log_level", c.log_level.to_string());
    kv("plugins_on", c.plugins_on.join(","));
    kv("plugins_off", c.plugins_off.join(","));
    kv("plugin_repos", c.plugin_repos.join(","));
    kv("plugin_accounts", c.plugin_accounts.join(","));
    kv("plugins_safe_mode", bs(c.plugins_safe_mode).into());
    kv("confirm_delete", bs(c.confirm_delete).into());
    kv("open_to", c.open_to.to_string());
    kv("own_window", bs(c.own_window).into());
    kv("single_click", bs(c.single_click).into());
    kv("underline_always", bs(c.underline_always).into());
    kv("recent_files", bs(c.recent_files).into());
    kv("frequent_folders", bs(c.frequent_folders).into());
    kv("thumb_type_icon", bs(c.thumb_type_icon).into());
    kv("item_tips", bs(c.item_tips).into());
    kv("tip_sizes", bs(c.tip_sizes).into());
    kv("title_full_path", bs(c.title_full_path).into());
    kv("show_system", bs(c.show_system).into());
    kv("hide_empty_drives", bs(c.hide_empty_drives).into());
    kv("hide_merge_conflicts", bs(c.hide_merge_conflicts).into());
    kv("restore_windows", bs(c.restore_windows).into());
    kv("drive_letters", bs(c.drive_letters).into());
    kv("color_ntfs", bs(c.color_ntfs).into());
    kv("preview_handlers", bs(c.preview_handlers).into());
    kv("status_bar", bs(c.status_bar).into());
    kv("type_to_search", bs(c.type_to_search).into());
    kv("nav_cloud_status", bs(c.nav_cloud_status).into());
    kv("nav_follow", bs(c.nav_follow).into());
    kv("nav_all_folders", bs(c.nav_all_folders).into());
    kv("nav_libraries", bs(c.nav_libraries).into());
    kv("search_system", bs(c.search_system).into());
    kv("search_archives", bs(c.search_archives).into());
    kv("search_contents", bs(c.search_contents).into());
    kv("tb_autohide", bs(c.tb_autohide).into());
    kv("tb_edge", c.tb_edge.to_string());
    kv("tb_align", c.tb_align.to_string());
    kv("tb_previews", bs(c.tb_previews).into());
    kv("tb_height", c.tb_height.to_string());
    kv("tb_titles", bs(c.tb_labels).into());
    kv("tb_icons", c.tb_icons.join(","));
    kv("tb_before", c.tb_before.join(","));
    kv("tb_left", c.tb_left.join(","));
    kv("cal_pin", c.cal_pin.replace(['\r', '\n'], ""));
    kv("bell_pin", c.bell_pin.replace(['\r', '\n'], ""));
    kv("tb_all_monitors", bs(c.tb_all_monitors).into());
    kv("tb_apps_on", c.tb_apps_on.to_string());
    kv("clock_seconds", bs(c.clock_seconds).into());
    kv("clock_face", c.clock_face.to_string());
    kv("cal_default", c.cal_default.replace(['\r', '\n'], ""));
    kv("cal_hidden", c.cal_hidden.join("\t").replace(['\r', '\n'], ""));
    kv("dnd", bs(c.dnd).into());
    kv("live", bs(c.live).into());
    kv("live_at", c.live_at.to_string());
    kv("dnd_rules", c.dnd_rules.clone());
    kv("desktop_icons", bs(c.desktop_icons).into());
    kv("desktop_auto_arrange", bs(c.desktop_auto_arrange).into());
    kv("our_calculator", bs(c.our_calc).into());
    kv("our_notepad", bs(c.our_notepad).into());
    kv("own_shell", bs(c.own_shell).into());
    kv("openwith_new", bs(c.openwith_new).into());
    kv("our_snipping_tool", bs(c.our_snip).into());
    kv("desktop_grid", bs(c.desktop_grid).into());
    kv("gpu", bs(c.gpu).into());
    kv("snap_enabled", bs(c.snap_enabled).into());
    kv("snap_assist", bs(c.snap_assist).into());
    kv("taskbar_imported", bs(c.taskbar_imported).into());
    kv("run_imported", bs(c.run_imported).into());
    kv("network_imported", bs(c.network_imported).into());
    kv("tray_new_hidden", bs(c.tray_new_hidden).into());
    kv("rec_sys_audio", bs(c.rec_sys_audio).into());
    kv("rec_mic", bs(c.rec_mic).into());
    kv("snip_start", c.snip_start.to_string());
    kv("animations", c.animations.to_string());
    kv("osd", bs(c.osd).into());
    kv("tb_eject", bs(c.tb_eject).into());
    kv("emoji_recent", c.emoji_recent.clone());
    kv("dictate_lang", c.dictate_lang.clone());
    kv("clip_history", bs(c.clip_history).into());
    kv("alt_tab", bs(c.alt_tab).into());
    kv("show_folder", bs(c.show_folder).into());
    kv("snip_open", bs(c.snip_open).into());
    kv("snip_reuse", bs(c.snip_reuse).into());
    kv("pal_on", bs(c.pal_on).into());
    kv("pal_key", clean(&c.pal_key));
    kv("pick_on", bs(c.pick_on).into());
    kv("pick_key", clean(&c.pick_key));
    kv("pick_format", clean(&c.pick_format));
    kv("pick_formats", clean(&c.pick_formats.join(",")));
    kv("pick_name", bs(c.pick_name).into());
    kv("pick_recent", clean(&c.pick_recent.join(",")));
    kv("top_on", bs(c.top_on).into());
    kv("top_key", clean(&c.top_key));
    kv("top_border", bs(c.top_border).into());
    kv("top_color", clean(&c.top_color));
    kv("top_opacity", c.top_opacity.to_string());
    kv("top_width", c.top_width.to_string());
    kv("top_round", bs(c.top_round).into());
    kv("top_sound", bs(c.top_sound).into());
    kv("top_games", bs(c.top_games).into());
    kv("top_excluded", clean(&c.top_excluded.join(",")));
    kv("cal_key", clean(&c.cal_key));
    kv("office_keys", bs(c.office_keys).into());
    kv("rec_bitrate_mbps", c.rec_bitrate_mbps.to_string());
    kv("mixer_tab", clean(&c.mixer_tab));
    for sec in &c.sections {
        s.push_str("\n[section]\n");
        s.push_str(&format!("title={}\n", clean(&sec.title)));
        s.push_str(&format!(
            "kind={}\n",
            match sec.kind {
                SectionKind::Custom => "custom",
                SectionKind::Drives => "drives",
                SectionKind::Network => "network",
                SectionKind::Cloud => "cloud",
            }
        ));
        s.push_str(&format!("collapsed={}\nvisible={}\n", bs(sec.collapsed), bs(sec.visible)));
        for it in &sec.items {
            s.push_str(&format!("item={}|{}\n", clean(&it.label), it.target.replace(['\r', '\n'], "")));
        }
    }
    for f in &c.ftp {
        s.push_str(&format!(
            "\n[ftp]\nid={}\nname={}\nhost={}\nport={}\nuser={}\npass={}\npath={}\n",
            f.id,
            clean(&f.name),
            clean(&f.host),
            f.port,
            clean(&f.user),
            protect(&f.pass),
            clean(&f.path)
        ));
    }
    for n in &c.netlocs {
        s.push_str(&format!("\n[netloc]\nname={}\npath={}\n", clean(&n.name), clean(&n.path)));
    }
    s.push_str("\n[pinned]\n");
    for p in &c.pinned {
        s.push_str(&format!("app={}\n", clean(p)));
    }
    s.push_str("\n[startpins]\n");
    for p in &c.start_pins {
        s.push_str(&format!("app={}\n", clean(p)));
    }
    // (these have a | of their own between their parts)
    for (name, list) in [("jumppins", &c.jump_pins), ("panelpins", &c.panel_pins), ("liveoff", &c.live_off), ("runhistory", &c.run_history), ("liveplaces", &c.live_places)] {
        s.push_str(&format!("\n[{name}]\n"));
        for p in list {
            s.push_str(&format!("item={}\n", p.replace(['\r', '\n'], " ")));
        }
    }
    for (name, list) in [("openwith", &c.openwith), ("openwithseen", &c.openwith_seen), ("openwithused", &c.openwith_used), ("officeapps", &c.office_apps)] {
        s.push_str(&format!("\n[{name}]\n"));
        for (ext, program) in list {
            s.push_str(&format!("{}={}\n", clean(ext), clean(program)));
        }
    }
    s.push_str("\n[trayshown]\n");
    for p in &c.tray_shown {
        s.push_str(&format!("icon={}\n", clean(p)));
    }
    s.push_str("\n[trayhidden]\n");
    for p in &c.tray_hidden {
        s.push_str(&format!("icon={}\n", clean(p)));
    }
    s
}

pub fn new_id() -> String {
    format!("{:x}", now_filetime() ^ (std::process::id() as u64) << 32)
}

// ------------------------------------------------------------------ DPAPI
pub(crate) fn protect(plain: &str) -> String {
    if plain.is_empty() {
        return String::new();
    }
    unsafe {
        let data = plain.as_bytes();
        let input = DATA_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = DATA_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), 1, &mut out) == 0 {
            return String::new();
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize);
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        LocalFree(out.pbData as isize);
        format!("dpapi:{0}", hex)
    }
}
pub(crate) fn unprotect(s: &str) -> Option<String> {
    let hex = s.strip_prefix("dpapi:")?;
    let bytes: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()).collect();
    unsafe {
        let input = DATA_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr() as *mut u8 };
        let mut out = DATA_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        if CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), 1, &mut out) == 0 {
            return None;
        }
        let r = String::from_utf8_lossy(std::slice::from_raw_parts(out.pbData, out.cbData as usize)).into_owned();
        LocalFree(out.pbData as isize);
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_settings_roundtrip() {
        let d = Config::default();
        assert_eq!((d.view_mode, d.view_thispc), (0, 6), "folders in Details, This PC in Tiles");
        let mut c = d.clone();
        c.view_mode = 5;
        c.view_thispc = 7;
        c.view_network = 3;
        c.details_pane = true;
        c.pane_width = 410;
        c.nav_pane = false;
        c.compact_view = true;
        c.item_checkboxes = true;
        c.collapsed_groups = "network,folders".into();
        let r = parse(&serialize(&c));
        assert_eq!((r.view_mode, r.view_thispc, r.view_network), (5, 7, 3));
        assert!(r.details_pane && !r.preview_pane && !r.nav_pane && r.compact_view && r.item_checkboxes);
        assert_eq!(r.pane_width, 410);
        assert_eq!(r.collapsed_groups, "network,folders");
        // Old files: view_mode 0..2 keep their meaning, new fields default.
        let old = parse("[general]\nview_mode=2\n");
        assert_eq!((old.view_mode, old.view_thispc, old.nav_pane), (2, 6, true));
        assert_eq!(parse("[general]\nview_mode=42\n").view_mode, 7);
    }
}
