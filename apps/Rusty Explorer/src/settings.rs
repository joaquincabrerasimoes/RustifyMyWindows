//! Settings dialog and Windows integration (login shell, default folder handler).
use crate::config;
use crate::sys::*;
use crate::util::*;

const WINLOGON: &str = "Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon";

/// Per-user shell override: Windows starts Rusty Explorer instead of explorer.exe at sign-in.
pub fn install_shell(enable: bool) -> bool {
    if enable {
        reg_set_string(HKEY_CURRENT_USER, WINLOGON, "Shell", &format!("\"{}\" --session", exe_path()))
    } else {
        reg_delete_value(HKEY_CURRENT_USER, WINLOGON, "Shell");
        true
    }
}
pub fn is_installed_shell() -> bool {
    reg_get_string(HKEY_CURRENT_USER, WINLOGON, "Shell").is_some_and(|s| is_own_exe(&s))
}

/// A command line that starts this app, under its current name or the one it had before
/// (BetterShell), so an old registration is still recognised and removed.
pub fn is_own_exe(cmd: &str) -> bool {
    let c = cmd.to_ascii_lowercase();
    c.contains("rusty-explorer") || c.contains("bettershell")
}

/// Verb key under Directory\shell and Drive\shell.
const FOLDER_VERB: &str = "RustyExplorer";
const LEGACY_FOLDER_VERB: &str = "BetterShell";

/// Make Rusty Explorer the default handler for opening folders and drives.
pub fn set_folder_handler(enable: bool) -> bool {
    let cmd = format!("\"{}\" \"%1\"", exe_path());
    let mut ok = true;
    for cls in ["Directory", "Drive"] {
        let base = format!("Software\\Classes\\{cls}\\shell");
        reg_delete_tree(HKEY_CURRENT_USER, &format!("{base}\\{LEGACY_FOLDER_VERB}"));
        if enable {
            ok &= reg_set_string(HKEY_CURRENT_USER, &base, "", FOLDER_VERB);
            ok &= reg_set_string(HKEY_CURRENT_USER, &format!("{base}\\{FOLDER_VERB}"), "", "Open in Rusty Explorer");
            ok &= reg_set_string(HKEY_CURRENT_USER, &format!("{base}\\{FOLDER_VERB}\\command"), "", &cmd);
        } else {
            reg_delete_tree(HKEY_CURRENT_USER, &format!("{base}\\{FOLDER_VERB}"));
            if reg_get_string(HKEY_CURRENT_USER, &base, "").is_some_and(|s| s == FOLDER_VERB || s == LEGACY_FOLDER_VERB) {
                reg_delete_value(HKEY_CURRENT_USER, &base, "");
            }
        }
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, std::ptr::null(), std::ptr::null()) };
    ok
}
pub fn is_folder_handler() -> bool {
    reg_get_string(HKEY_CURRENT_USER, "Software\\Classes\\Directory\\shell", "").is_some_and(|s| s == FOLDER_VERB || s == LEGACY_FOLDER_VERB)
}

/// Re-evaluate the theme from config + system and tell every window.
pub fn apply_theme() {
    let t = config::get().theme;
    let force = match t {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    };
    crate::gfx::refresh_theme(force);
    crate::app::broadcast(crate::app::WM_APP_THEME, 0, 0);
}

/// Initialise the theme from config without notifying windows (startup).
pub fn apply_theme_quiet() {
    let force = match config::get().theme {
        1 => Some(true),
        2 => Some(false),
        _ => None,
    };
    crate::gfx::refresh_theme(force);
}

// ================================================================== settings window
//
// A non-modal, single-instance window in the style of Windows 11 Settings:
// categories on the left, cards with switches / drop-downs on the right.
// Every change is applied immediately (config::update persists it and every
// window, including the taskbars of other Rusty Explorer processes, re-reads it).

use crate::gfx::{self, sc, Fonts};
use crate::config::Config;

#[derive(Clone, Copy)]
enum Ctl {
    /// Group heading inside a page.
    Header,
    Toggle(fn(&Config) -> bool, fn(&mut Config, bool)),
    Choice(&'static [&'static str], fn(&Config) -> usize, fn(&mut Config, usize)),
    /// A Windows integration switch that is not stored in config.ini.
    SysToggle(fn() -> bool, fn(bool)),
    Button(&'static str, fn(HWND)),
    /// A card with text only.
    Info,
}

#[derive(Clone, Copy)]
struct Row {
    title: &'static str,
    desc: &'static str,
    ctl: Ctl,
}

struct Page {
    name: &'static str,
    glyph: char,
    rows: Vec<Row>,
}

const fn row(title: &'static str, desc: &'static str, ctl: Ctl) -> Row {
    Row { title, desc, ctl }
}
const fn header(title: &'static str) -> Row {
    Row { title, desc: "", ctl: Ctl::Header }
}

const TB_HEIGHTS: [i32; 3] = [36, 44, 52];
/// File manager views in Explorer's menu order, and their config values.
const VIEW_ORDER: [u8; 8] = [2, 1, 3, 4, 5, 0, 6, 7];
const VIEW_LABELS: &[&str] = &["Extra large icons", "Large icons", "Medium icons", "Small icons", "List", "Details", "Tiles", "Content"];
fn view_pos(v: u8) -> usize {
    VIEW_ORDER.iter().position(|&x| x == v).unwrap_or(5)
}
/// Screen recording bitrates in Mbit/s (0 = automatic) and their labels.
const BITRATES: [u32; 10] = [0, 2, 4, 6, 8, 12, 16, 24, 32, 50];
const BITRATE_LABELS: &[&str] = &["Automatic", "2 Mbps", "4 Mbps", "6 Mbps", "8 Mbps", "12 Mbps", "16 Mbps", "24 Mbps", "32 Mbps", "50 Mbps"];

/// Voicemeeter buses the volume slider can drive (Potato names; smaller
/// editions fall back to A1 for buses they don't have).
const VM_BUSES: &[&str] = &["A1", "A2", "A3", "A4", "A5", "B1", "B2", "B3"];

fn pages() -> Vec<Page> {
    vec![
        Page {
            name: "Personalization",
            glyph: '\u{E771}',
            rows: vec![
                row("App mode", "Choose the colors of Rusty Explorer", Ctl::Choice(&["Follow Windows", "Dark", "Light"], |c| c.theme as usize, |c, v| c.theme = v as u8)),
                row("Show desktop icons", "Icons from your Desktop folders, This PC and Recycle Bin", Ctl::Toggle(|c| c.desktop_icons, |c, v| c.desktop_icons = v)),
                row("Auto arrange desktop icons", "Keep icons in columns from the top left, sorted by name. Turn off to drag them anywhere", Ctl::Toggle(|c| c.desktop_auto_arrange, |c, v| c.desktop_auto_arrange = v)),
                row("Align desktop icons to grid", "Icons you drag snap to an even grid", Ctl::Toggle(|c| c.desktop_grid, |c, v| c.desktop_grid = v)),
            ],
        },
        Page {
            name: "Taskbar",
            glyph: '\u{E7F4}',
            rows: vec![
                header("Taskbar behaviors"),
                row("Taskbar position", "The screen edge the taskbar is attached to", Ctl::Choice(&["Bottom", "Top", "Left", "Right"], |c| c.tb_edge as usize, |c, v| c.tb_edge = v.min(3) as u8)),
                row("Taskbar alignment", "Where the Start button and apps sit", Ctl::Choice(&["Left / top", "Center"], |c| c.tb_align as usize, |c, v| c.tb_align = v.min(1) as u8)),
                row("Taskbar size", "Height (or width, on the side) of the taskbar", Ctl::Choice(&["Small", "Medium", "Large"], |c| TB_HEIGHTS.iter().position(|&h| h >= c.tb_height).unwrap_or(1), |c, v| c.tb_height = TB_HEIGHTS[v.min(2)])),
                row("Automatically hide the taskbar", "Slides in when the pointer touches the screen edge", Ctl::Toggle(|c| c.tb_autohide, |c, v| c.tb_autohide = v)),
                row("Show my taskbar on all displays", "One taskbar per monitor", Ctl::Toggle(|c| c.tb_all_monitors, |c, v| c.tb_all_monitors = v)),
                row("Show my taskbar apps on", "With a taskbar on every display, where open windows get a button", Ctl::Choice(&["All taskbars", "Main taskbar and taskbar where window is open", "Taskbar where window is open"], |c| c.tb_apps_on as usize, |c, v| c.tb_apps_on = v.min(2) as u8)),
                header("Taskbar buttons"),
                row("Show window titles", "Label the buttons instead of showing icons only", Ctl::Toggle(|c| c.tb_labels, |c, v| c.tb_labels = v)),
                row("Show window previews", "Live thumbnails when hovering a running app", Ctl::Toggle(|c| c.tb_previews, |c, v| c.tb_previews = v)),
                header("Notification area"),
                row("Hide new icons", "Icons of newly installed apps go to the hidden icons. Drag icons between the taskbar and the hidden icons (^) to arrange them", Ctl::Toggle(|c| c.tray_new_hidden, |c, v| c.tray_new_hidden = v)),
                header("Windows taskbar"),
                row("Import from the Windows taskbar", "Pinned apps in their order, and which notification area icons are shown or hidden", Ctl::Button("Import", |h| crate::winimport::import(h))),
                header("Clock"),
                row("Show seconds in the clock", "Uses slightly more power", Ctl::Toggle(|c| c.clock_seconds, |c, v| c.clock_seconds = v)),
            ],
        },
        Page {
            name: "Notifications",
            glyph: '\u{EA8F}',
            rows: vec![row("Do not disturb", "Notifications go straight to the notification center", Ctl::Toggle(|c| c.dnd, |c, v| c.dnd = v))],
        },
        Page {
            name: "File Explorer",
            glyph: '\u{E8B7}',
            rows: vec![
                header("Appearance"),
                row("Modern title bar", "Tabs in the title bar with Windows 11 style caption buttons. Turn off for the standard Windows title bar", Ctl::Toggle(|c| c.modern_titlebar, |c, v| c.modern_titlebar = v)),
                row("Show thumbnails", "Previews of pictures, videos and documents instead of icons", Ctl::Toggle(|c| c.show_thumbnails, |c, v| c.show_thumbnails = v)),
                row("Default view", "How folders are shown", Ctl::Choice(VIEW_LABELS, |c| view_pos(c.view_mode), |c, v| c.view_mode = VIEW_ORDER[v.min(7)])),
                row("This PC view", "How drives and network locations are shown", Ctl::Choice(VIEW_LABELS, |c| view_pos(c.view_thispc), |c, v| c.view_thispc = VIEW_ORDER[v.min(7)])),
                header("Files"),
                row("Show hidden files and folders", "", Ctl::Toggle(|c| c.show_hidden, |c, v| c.show_hidden = v)),
                row("Show file name extensions", "", Ctl::Toggle(|c| c.show_ext, |c, v| c.show_ext = v)),
                row("Ask before permanently deleting files", "", Ctl::Toggle(|c| c.confirm_delete, |c, v| c.confirm_delete = v)),
                header("Transfers"),
                row("Parallel transfer threads", "More threads copy many small files faster; spinning disks always use one", Ctl::Choice(&["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16"], |c| (c.transfer_threads.clamp(1, 16) - 1) as usize, |c, v| c.transfer_threads = v as u32 + 1)),
            ],
        },
        Page {
            name: "Screen capture",
            glyph: '\u{E722}',
            rows: vec![
                header("Screen recording"),
                row("Record desktop audio by default", "Sound playing on this PC. You can still switch it in the capture toolbar", Ctl::Toggle(|c| c.rec_sys_audio, |c, v| c.rec_sys_audio = v)),
                row("Record microphone by default", "Your voice. You can still switch it in the capture toolbar", Ctl::Toggle(|c| c.rec_mic, |c, v| c.rec_mic = v)),
                row("Video bitrate", "Higher looks sharper and makes bigger files. Automatic picks by the recorded size", Ctl::Choice(BITRATE_LABELS, |c| BITRATES.iter().position(|&b| b == c.rec_bitrate_mbps).unwrap_or(0), |c, v| c.rec_bitrate_mbps = BITRATES[v.min(BITRATES.len() - 1)])),
                header("Shortcuts"),
                row("Win + Shift + S", "Opens the capture toolbar: screenshot or video, area / window / full screen / free form. Click the notification to draw on the result", Ctl::Info),
            ],
        },
        Page {
            name: "Multitasking",
            glyph: '\u{E8A9}',
            rows: vec![
                row("Snap windows", "Drag windows to the edges, corners or the layouts bar at the top of the screen", Ctl::Toggle(|c| c.snap_enabled, |c, v| c.snap_enabled = v)),
                row("Snap assist", "After snapping, suggest other windows to fill the rest of the screen", Ctl::Toggle(|c| c.snap_assist, |c, v| c.snap_assist = v)),
            ],
        },
        Page {
            name: "Audio",
            glyph: '\u{E767}',
            rows: vec![
                header("Voicemeeter"),
                row("Control Voicemeeter", "While Voicemeeter runs, the volume icon and the sound mixer drive its buses and strips", Ctl::Toggle(|c| c.vm_enabled, |c, v| c.vm_enabled = v)),
                row("Volume slider controls", "The Voicemeeter bus the volume icon and the volume keys change", Ctl::Choice(VM_BUSES, |c| VM_BUSES.iter().position(|b| b.eq_ignore_ascii_case(&c.vm_master)).unwrap_or(0), |c, v| c.vm_master = VM_BUSES[v.min(VM_BUSES.len() - 1)].to_string())),
                row("Maximum volume", "Bus gain at the top of the volume slider", Ctl::Choice(&["0 dB", "+6 dB", "+12 dB"], |c| (c.vm_max_gain.clamp(0, 12) / 6) as usize, |c, v| c.vm_max_gain = v.min(2) as i32 * 6)),
            ],
        },
        Page {
            name: "Plugins",
            glyph: '\u{EA86}',
            rows: vec![
                header("Plugins"),
                row("Manage plugins", "Turn plugins on or off, set them up, and get new ones (cloud drives, calendars...)", Ctl::Button("Open", |_| crate::plugins::window::show())),
                row("Safe mode", "On after repeated crashes: plugins that run inside Rusty Explorer (DLLs) stay off", Ctl::Toggle(|c| c.plugins_safe_mode, |c, v| c.plugins_safe_mode = v)),
                row("Plugin developers", "How to write a plugin, in any language", Ctl::Button("Read", |h| {
                    shell_exec(h, "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/plugins.md", "", None, None);
                })),
            ],
        },
        Page {
            name: "System",
            glyph: '\u{E770}',
            rows: vec![
                header("Windows integration"),
                row("Open folders with Rusty Explorer", "Make Rusty Explorer the default file manager for folders and drives", Ctl::SysToggle(is_folder_handler, |v| {
                    set_folder_handler(v);
                })),
                row("Open and Save As dialogs", "Apps show Rusty Explorer when you open or save a file (apps running as administrator keep the Windows dialog)", Ctl::SysToggle(crate::filedialog::is_enabled, |v| {
                    crate::filedialog::set_enabled(v);
                })),
                row("Use Rusty Explorer as my shell", "Start Rusty Explorer instead of explorer.exe when you sign in", Ctl::SysToggle(is_installed_shell, |v| {
                    install_shell(v);
                })),
                header("Default apps"),
                row("Rusty Calculator is my calculator", "Comes first in Start, and opens with \"calc\" and the keyboard's calculator key", Ctl::Toggle(|c| c.default_calc, |c, v| c.default_calc = v)),
                header("Shell"),
                row("Context menu", "Choose the commands in the right-click menu of files, folders and the desktop", Ctl::Button("Customize", |h| crate::ctxedit::open_editor(h))),
                row("Control Panel", "Programs and Features, System, Network, Devices and Printers, Power Options", Ctl::Button("Open", |_| crate::cpanel::open(None))),
                header("Maintenance"),
                row("Settings folder", "config.ini and the Rusty Explorer data", Ctl::Button("Open", |_| {
                    crate::fm::open_window(crate::vfs::Loc::Local(crate::config::config_dir()), None);
                })),
                row("Windows Settings", "Display, sound, network, accounts and more", Ctl::Button("Open", |h| {
                    let _ = h;
                    crate::taskbar::launch("ms-settings:");
                })),
                header("Diagnostics"),
                row("Log detail", "How much Rusty Explorer writes to its log files. Detailed is best for reporting problems", Ctl::Choice(&crate::logging::LEVEL_NAMES, |c| c.log_level.min(4) as usize, |c, v| c.log_level = v.min(4) as u8)),
                row("Log files", "One file per process, with crash and hang reports. Send these when reporting a problem", Ctl::Button("Open", |_| {
                    let d = crate::logging::dir();
                    let _ = std::fs::create_dir_all(&d);
                    crate::fm::open_window(crate::vfs::Loc::Local(d), None);
                })),
                row("Restart Rusty Explorer", "Reloads the taskbar, desktop and tray", Ctl::Button("Restart", |_| {
                    if crate::app::is_shell() {
                        crate::shell::restart();
                    }
                })),
            ],
        },
        Page {
            name: "About",
            glyph: '\u{E946}',
            rows: vec![row("Rusty Explorer", concat!("Version ", env!("CARGO_PKG_VERSION"), ". A replacement for explorer.exe written in Rust, with no external crates"), Ctl::Info)],
        },
    ]
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    None,
    Nav(usize),
    /// (page, row)
    Row(usize, usize),
}

struct SettingsWnd {
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    pages: Vec<Page>,
    page: usize,
    hot: Hit,
    scroll: gfx::VScroll,
    edit: HWND,
    brush: HBRUSH,
    query: String,
    /// Hit rects of the current layout, in client coordinates.
    rects: Vec<(RECT, Hit)>,
    /// Control rect (switch / drop-down / button) of each visible row.
    ctl_rects: Vec<(RECT, usize, usize)>,
}

const ID_SEARCH: usize = 300;
static SETTINGS_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

pub fn is_open() -> bool {
    let h = SETTINGS_HWND.load(std::sync::atomic::Ordering::SeqCst);
    h != 0 && unsafe { IsWindow(h) } != 0
}

pub fn show(owner: HWND) {
    let _ = owner;
    let h = SETTINGS_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if h != 0 && unsafe { IsWindow(h) } != 0 {
        unsafe {
            if IsIconic(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
        }
        force_foreground(h);
        return;
    }
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<SettingsWnd>("BS_Settings", CS_DBLCLKS, IDC_ARROW));
    let monitor = unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTOPRIMARY) };
    let dpi = crate::taskbar::monitor_dpi(monitor);
    let (w, hh) = (sc(1000, dpi), sc(720, dpi));
    let wa = crate::taskbar::usable_area(monitor);
    let (w, hh) = (w.min(gfx::width(&wa)), hh.min(gfx::height(&wa)));
    let x = wa.left + (gfx::width(&wa) - w) / 2;
    let y = wa.top + (gfx::height(&wa) - hh) / 2;
    let st = SettingsWnd {
        dpi,
        fonts: Fonts::new(dpi),
        bb: Default::default(),
        pages: pages(),
        page: 0,
        hot: Hit::None,
        scroll: Default::default(),
        edit: 0,
        brush: 0,
        query: String::new(),
        rects: vec![],
        ctl_rects: vec![],
    };
    let h = create_window(st, "BS_Settings", "Rusty Explorer settings", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 0, x, y, w, hh, 0);
    if h == 0 {
        return;
    }
    SETTINGS_HWND.store(h, std::sync::atomic::Ordering::SeqCst);
    unsafe { ShowWindow(h, SW_SHOW) };
    force_foreground(h);
}

/// Posted to the settings window: show the page `wp`.
const WM_SHOW_PAGE: u32 = WM_APP + 71;
/// Switch the open settings window to a page by its name.
pub fn show_page(name: &str) {
    let h = SETTINGS_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if let Some(i) = pages().iter().position(|p| p.name == name) {
        unsafe { PostMessageW(h, WM_SHOW_PAGE, i, 0) };
    }
}

/// Pure layout of the content column: y offset of each row (headers are
/// shorter, have extra space above, and the first one sits flush).
pub(crate) fn row_offsets(kinds: &[bool], card_h: i32, header_h: i32, gap: i32) -> (Vec<i32>, i32) {
    let mut y = 0;
    let mut out = Vec::with_capacity(kinds.len());
    for (i, &is_header) in kinds.iter().enumerate() {
        if is_header {
            if i > 0 {
                y += gap * 4;
            }
            out.push(y);
            y += header_h;
        } else {
            out.push(y);
            y += card_h + gap;
        }
    }
    (out, y)
}

/// Rows matching a search query: (page, row) pairs, headers excluded.
pub(crate) fn search_rows(pages: &[(&str, Vec<(&str, &str, bool)>)], q: &str) -> Vec<(usize, usize)> {
    let q = q.trim().to_lowercase();
    let mut out = vec![];
    if q.is_empty() {
        return out;
    }
    for (pi, (pname, rows)) in pages.iter().enumerate() {
        for (ri, (t, d, is_header)) in rows.iter().enumerate() {
            if *is_header {
                continue;
            }
            let hay = format!("{} {} {}", t, d, pname).to_lowercase();
            if q.split_whitespace().all(|w| hay.contains(w)) {
                out.push((pi, ri));
            }
        }
    }
    out
}

impl SettingsWnd {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn nav_w(&self) -> i32 {
        self.s(280)
    }
    /// Rows to show: the current page, or search results across pages.
    fn visible_rows(&self) -> Vec<(usize, usize)> {
        if !self.query.trim().is_empty() {
            let flat: Vec<(&str, Vec<(&str, &str, bool)>)> = self
                .pages
                .iter()
                .map(|p| (p.name, p.rows.iter().map(|r| (r.title, r.desc, matches!(r.ctl, Ctl::Header))).collect()))
                .collect();
            return search_rows(&flat, &self.query);
        }
        (0..self.pages[self.page].rows.len()).map(|r| (self.page, r)).collect()
    }
    fn content_rect(&self, hwnd: HWND) -> RECT {
        let r = client_rect(hwnd);
        gfx::rc(self.nav_w() + self.s(8), self.s(84), r.right - self.s(28), r.bottom)
    }
    fn layout_children(&self, hwnd: HWND) {
        let (x, y, w, h) = (self.s(20), self.s(64), self.nav_w() - self.s(36), self.s(22));
        let _ = hwnd;
        unsafe {
            SetWindowPos(self.edit, 0, x + self.s(12), y + self.s(7), w - self.s(44), h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    fn paint(&mut self, hwnd: HWND) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let wdc = BeginPaint(hwnd, &mut ps);
            let cr = client_rect(hwnd);
            let dc = self.bb.prepare(wdc, cr.right.max(1), cr.bottom.max(1));
            let t = gfx::theme();
            self.rects.clear();
            self.ctl_rects.clear();
            gfx::fill(dc, &cr, t.bg);
            // ---------------------------------------------------------- nav
            let nav = gfx::rc(0, 0, self.nav_w(), cr.bottom);
            gfx::fill(dc, &nav, t.bg);
            gfx::draw_logo(dc, &gfx::rcw(self.s(22), self.s(18), self.s(22), self.s(22)), t.accent, self.dpi);
            gfx::label(dc, "Settings", &gfx::rc(self.s(56), self.s(12), nav.right, self.s(48)), t.text, self.fonts.ui);
            // search box
            let sb = gfx::rc(self.s(20), self.s(64), self.nav_w() - self.s(16), self.s(100));
            gfx::round_fill(dc, &sb, self.s(6), t.input);
            gfx::round_frame(dc, &sb, self.s(6), t.border);
            gfx::glyph(dc, self.fonts.icon_sm, gfx::g::SEARCH, &gfx::rc(sb.right - self.s(32), sb.top, sb.right - self.s(4), sb.bottom), t.dim);
            let searching = !self.query.trim().is_empty();
            let mut y = self.s(116);
            for (i, p) in self.pages.iter().enumerate() {
                let r = gfx::rc(self.s(12), y, self.nav_w() - self.s(8), y + self.s(40));
                let sel = i == self.page && !searching;
                if sel {
                    gfx::round_fill(dc, &r, self.s(6), t.hover);
                    let bar = gfx::rc(r.left, r.top + self.s(11), r.left + self.s(3), r.bottom - self.s(11));
                    gfx::round_fill(dc, &bar, self.s(2), t.accent);
                } else if self.hot == Hit::Nav(i) {
                    gfx::round_fill(dc, &r, self.s(6), gfx::blend(t.bg, t.hover, 0.6));
                }
                gfx::glyph(dc, self.fonts.icon, p.glyph, &gfx::rc(r.left + self.s(12), r.top, r.left + self.s(40), r.bottom), t.text);
                gfx::label(dc, p.name, &gfx::rc(r.left + self.s(52), r.top, r.right, r.bottom), t.text, self.fonts.ui);
                self.rects.push((r, Hit::Nav(i)));
                y += self.s(44);
            }
            // ---------------------------------------------------------- content
            let content = self.content_rect(hwnd);
            let title = if searching { format!("Results for \u{201c}{}\u{201d}", self.query.trim()) } else { self.pages[self.page].name.to_string() };
            gfx::label(dc, &title, &gfx::rc(content.left + self.s(8), self.s(18), content.right, self.s(70)), t.text, self.fonts.big);
            let rows = self.visible_rows();
            let kinds: Vec<bool> = rows.iter().map(|&(p, r)| matches!(self.pages[p].rows[r].ctl, Ctl::Header)).collect();
            let (card_h, header_h, gap) = (self.s(70), self.s(36), self.s(4));
            let (offs, total) = row_offsets(&kinds, card_h, header_h, gap);
            let view_h = gfx::height(&content) - self.s(20);
            self.scroll.set(total, view_h);
            let clip_rgn = CreateRectRgn(content.left, content.top, content.right + self.s(28), content.bottom);
            SelectClipRgn(dc, clip_rgn);
            let cfg = crate::config::snapshot();
            if rows.is_empty() {
                let msg = if searching { "No settings match your search." } else { "" };
                gfx::label(dc, msg, &gfx::rc(content.left + self.s(8), content.top, content.right, content.top + self.s(40)), t.dim, self.fonts.ui);
            }
            let mut last_page = usize::MAX;
            for (k, &(pi, ri)) in rows.iter().enumerate() {
                let rw = self.pages[pi].rows[ri];
                let top = content.top + offs[k] - self.scroll.pos;
                if kinds[k] {
                    let r = gfx::rc(content.left + self.s(4), top, content.right, top + header_h);
                    gfx::label(dc, rw.title, &gfx::rc(r.left, r.top + self.s(8), r.right, r.bottom), t.text, self.fonts.bold);
                    continue;
                }
                let card = gfx::rc(content.left, top, content.right, top + card_h);
                if top > content.bottom || card.bottom < content.top {
                    continue;
                }
                let hot = self.hot == Hit::Row(pi, ri);
                gfx::round_fill(dc, &card, self.s(6), if hot { gfx::blend(t.surface, t.hover, 0.5) } else { t.surface });
                // search results show which page they belong to
                let mut text_left = card.left + self.s(20);
                if searching && last_page != pi {
                    last_page = pi;
                }
                if searching {
                    gfx::glyph(dc, self.fonts.icon, self.pages[pi].glyph, &gfx::rc(card.left + self.s(14), card.top, card.left + self.s(44), card.bottom), t.dim);
                    text_left = card.left + self.s(56);
                }
                let ctl_w = match rw.ctl {
                    Ctl::Choice(..) => self.s(220),
                    Ctl::Button(..) => self.s(120),
                    Ctl::Toggle(..) | Ctl::SysToggle(..) => self.s(110),
                    Ctl::Header | Ctl::Info => 0,
                };
                let ctl = gfx::rc(card.right - self.s(20) - ctl_w, card.top + (card_h - self.s(32)) / 2, card.right - self.s(20), card.top + (card_h + self.s(32)) / 2);
                let text_r = gfx::rc(text_left, card.top, ctl.left - self.s(16), card.bottom);
                if rw.desc.is_empty() {
                    gfx::label(dc, rw.title, &text_r, t.text, self.fonts.ui);
                } else {
                    let mid = (card.top + card.bottom) / 2;
                    gfx::label(dc, rw.title, &gfx::rc(text_r.left, mid - self.s(22), text_r.right, mid), t.text, self.fonts.ui);
                    gfx::label(dc, rw.desc, &gfx::rc(text_r.left, mid, text_r.right, mid + self.s(20)), t.dim, self.fonts.small);
                }
                match rw.ctl {
                    Ctl::Toggle(get, _) => self.draw_switch(dc, &ctl, get(&cfg), &t),
                    Ctl::SysToggle(get, _) => self.draw_switch(dc, &ctl, get(), &t),
                    Ctl::Choice(opts, get, _) => {
                        gfx::round_fill(dc, &ctl, self.s(5), t.input);
                        gfx::round_frame(dc, &ctl, self.s(5), t.border);
                        let cur = opts.get(get(&cfg)).copied().unwrap_or("");
                        gfx::label(dc, cur, &gfx::rc(ctl.left + self.s(12), ctl.top, ctl.right - self.s(32), ctl.bottom), t.text, self.fonts.ui);
                        gfx::glyph(dc, self.fonts.icon_sm, gfx::g::CHEVRON_DOWN, &gfx::rc(ctl.right - self.s(32), ctl.top, ctl.right - self.s(6), ctl.bottom), t.dim);
                    }
                    Ctl::Button(label, _) => {
                        gfx::round_fill(dc, &ctl, self.s(5), t.input);
                        gfx::round_frame(dc, &ctl, self.s(5), t.border);
                        gfx::text(dc, label, &ctl, t.text, self.fonts.ui, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                    }
                    Ctl::Header | Ctl::Info => {}
                }
                if !matches!(rw.ctl, Ctl::Header | Ctl::Info) {
                    self.rects.push((card, Hit::Row(pi, ri)));
                    self.ctl_rects.push((ctl, pi, ri));
                }
            }
            SelectClipRgn(dc, 0);
            DeleteObject(clip_rgn);
            let track = gfx::rc(cr.right - self.s(14), content.top, cr.right - self.s(2), content.bottom - self.s(8));
            self.scroll.draw(dc, &track, &t, self.dpi);
            self.bb.present(wdc, &ps.rcPaint);
            EndPaint(hwnd, &ps);
        }
    }

    fn draw_switch(&self, dc: HDC, ctl: &RECT, on: bool, t: &gfx::Theme) {
        let (w, h) = (self.s(40), self.s(20));
        let sw = gfx::rcw(ctl.right - w, (ctl.top + ctl.bottom - h) / 2, w, h);
        let k = self.s(12);
        if on {
            gfx::round_fill(dc, &sw, h, t.accent);
            let knob = gfx::rcw(sw.right - h / 2 - k / 2 - self.s(1), (sw.top + sw.bottom - k) / 2, k, k);
            gfx::round_fill(dc, &knob, k, t.accent_text);
        } else {
            gfx::round_frame(dc, &sw, h, t.dim);
            let kk = self.s(10);
            let knob = gfx::rcw(sw.left + h / 2 - kk / 2, (sw.top + sw.bottom - kk) / 2, kk, kk);
            gfx::round_fill(dc, &knob, kk, t.dim);
        }
        let lbl = gfx::rc(ctl.left, ctl.top, sw.left - self.s(12), ctl.bottom);
        gfx::text(dc, if on { "On" } else { "Off" }, &lbl, t.text, self.fonts.ui, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
    }

    fn hit(&self, x: i32, y: i32) -> Hit {
        self.rects.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| *h).unwrap_or(Hit::None)
    }

    /// Apply a click on row (pi, ri): switches flip, drop-downs open a menu.
    fn activate(&mut self, hwnd: HWND, pi: usize, ri: usize) {
        let rw = self.pages[pi].rows[ri];
        match rw.ctl {
            Ctl::Toggle(get, set) => {
                let v = !get(&crate::config::snapshot());
                apply_change(move |c| set(c, v));
            }
            Ctl::SysToggle(get, set) => set(!get()),
            Ctl::Choice(opts, get, set) => {
                let Some(&(ctl, ..)) = self.ctl_rects.iter().find(|(_, p, r)| *p == pi && *r == ri) else { return };
                let cur = get(&crate::config::snapshot());
                let m = Menu::new();
                for (i, o) in opts.iter().enumerate() {
                    m.check(i + 1, o, i == cur);
                }
                let mut pt = POINT { x: ctl.left, y: ctl.bottom };
                unsafe { ClientToScreen(hwnd, &mut pt) };
                let id = m.show(hwnd, pt.x, pt.y);
                if id > 0 && id - 1 != cur {
                    apply_change(move |c| set(c, id - 1));
                }
            }
            Ctl::Button(_, f) => f(hwnd),
            Ctl::Header | Ctl::Info => {}
        }
        invalidate(hwnd);
    }
}

/// Persist a change and apply it everywhere right away (the window stays open).
fn apply_change(f: impl FnOnce(&mut Config)) {
    let before = crate::config::get().theme;
    crate::config::update(f);
    if crate::config::get().theme != before {
        apply_theme();
    }
}

impl Wnd for SettingsWnd {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => unsafe {
                crate::app::register(hwnd);
                set_dark_titlebar(hwnd, gfx::is_dark());
                self.edit = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, ID_SEARCH as isize, hinst(), std::ptr::null_mut());
                SendMessageW(self.edit, EM_SETCUEBANNER, 1, wz("Find a setting").as_ptr() as isize);
                SendMessageW(self.edit, WM_SETFONT, self.fonts.ui as usize, 0);
                self.brush = CreateSolidBrush(gfx::theme().input);
                self.layout_children(hwnd);
                Some(0)
            },
            WM_SIZE => {
                self.layout_children(hwnd);
                invalidate(hwnd);
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                unsafe { SendMessageW(self.edit, WM_SETFONT, self.fonts.ui as usize, 0) };
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let mmi = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mmi.ptMinTrackSize = POINT { x: sc(640, self.dpi), y: sc(420, self.dpi) };
                Some(0)
            }
            WM_PAINT => {
                self.paint(hwnd);
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_CTLCOLOREDIT => {
                let t = gfx::theme();
                unsafe {
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                }
                Some(self.brush)
            }
            WM_COMMAND => {
                if loword(wp) as usize == ID_SEARCH && hiword(wp) == EN_CHANGE {
                    self.query = window_text(self.edit);
                    self.scroll.pos = 0;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let (x, y) = (x_of(lp), y_of(lp));
                if self.scroll.dragging() {
                    let cr = client_rect(hwnd);
                    let content = self.content_rect(hwnd);
                    let track = gfx::rc(cr.right - self.s(14), content.top, cr.right - self.s(2), content.bottom - self.s(8));
                    if self.scroll.drag_to(y, &track) {
                        invalidate(hwnd);
                    }
                    return Some(0);
                }
                let h = self.hit(x, y);
                if h != self.hot {
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if self.hot != Hit::None {
                    self.hot = Hit::None;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (x_of(lp), y_of(lp));
                let cr = client_rect(hwnd);
                let content = self.content_rect(hwnd);
                let track = gfx::rc(cr.right - self.s(14), content.top, cr.right - self.s(2), content.bottom - self.s(8));
                if self.scroll.press(x, y, &track) {
                    unsafe { SetCapture(hwnd) };
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if self.scroll.release() {
                    unsafe { ReleaseCapture() };
                    return Some(0);
                }
                match self.hit(x_of(lp), y_of(lp)) {
                    Hit::Nav(i) => {
                        self.page = i;
                        self.scroll.pos = 0;
                        if !self.query.is_empty() {
                            self.query.clear();
                            set_text(self.edit, "");
                        }
                        invalidate(hwnd);
                    }
                    Hit::Row(p, r) => self.activate(hwnd, p, r),
                    Hit::None => {}
                }
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                if self.scroll.by(-d * self.s(90) / 120) {
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_KEYDOWN if wp as u32 == VK_ESCAPE => {
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            m if m == crate::app::WM_APP_CONFIG => {
                // Changed elsewhere (taskbar menu, another process): show it.
                invalidate(hwnd);
                Some(0)
            }
            m if m == crate::app::WM_APP_THEME => {
                set_dark_titlebar(hwnd, gfx::is_dark());
                unsafe {
                    DeleteObject(self.brush);
                    self.brush = CreateSolidBrush(gfx::theme().input);
                    InvalidateRect(self.edit, std::ptr::null(), 1);
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_SHOW_PAGE => {
                if wp < self.pages.len() {
                    self.page = wp;
                    self.scroll.pos = 0;
                    if !self.query.is_empty() {
                        self.query.clear();
                        set_text(self.edit, "");
                    }
                    invalidate(hwnd);
                }
                Some(0)
            }
            m if m == WM_APP + 70 && std::env::var_os("BS_TEST_HOOKS").is_some() => {
                // test hook: wp = page, lp = row (activate it), wp = usize::MAX: only switch page
                let (p, r) = (wp, lp as usize);
                if p < self.pages.len() {
                    self.page = p;
                    invalidate(hwnd);
                    unsafe { UpdateWindow(hwnd) };
                    if r < self.pages[p].rows.len() && !matches!(self.pages[p].rows[r].ctl, Ctl::Choice(..)) {
                        self.activate(hwnd, p, r);
                    }
                }
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                unsafe { DeleteObject(self.brush) };
                SETTINGS_HWND.store(0, std::sync::atomic::Ordering::SeqCst);
                Some(0)
            }
            _ => None,
        }
    }
}
