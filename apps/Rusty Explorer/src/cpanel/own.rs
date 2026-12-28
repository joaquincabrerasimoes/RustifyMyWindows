//! The Rustify My Windows section of the Control Panel: Updates and Changelog (updates.rs), Rusty Explorer's own
//! settings, a page per area with switches, choices and buttons, and a page for each other app (apps.rs). Every change is applied immediately (config::update persists it
//! and every window, also the ones of other Rusty Explorer processes, reads it again).
use super::catalog::Page;
use super::pages::{Ctl as Shape, Op};
use super::{apps, native, updates, Cp, Hot, Pen};
use crate::config::{Config, SectionKind, SidebarItem, SidebarSection, Threads};
use crate::settings::{change, install_shell, is_folder_handler, is_installed_shell, set_folder_handler};
use crate::sys::*;
use crate::util::*;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub(super) enum Ctl {
    /// Group heading inside a page.
    Header,
    Toggle(fn(&Config) -> bool, fn(&mut Config, bool)),
    Choice(&'static [&'static str], fn(&Config) -> usize, fn(&mut Config, usize)),
    /// A Windows integration switch that is not stored in config.ini.
    SysToggle(fn() -> bool, fn(bool)),
    Button(&'static str, fn(HWND)),
    /// A setting of another app: its key and default.
    AppToggle(&'static apps::App, &'static str, bool),
    /// Its key, the texts, their values, the default.
    AppChoice(&'static apps::App, &'static str, &'static [&'static str], &'static [&'static str], usize),
    /// Text only.
    Info,
}

#[derive(Clone, Copy)]
pub(super) struct Row {
    title: &'static str,
    desc: &'static str,
    ctl: Ctl,
}

pub struct Area {
    pub name: &'static str,
    pub desc: &'static str,
    pub glyph: char,
    pub(super) rows: Vec<Row>,
}

pub(super) const fn row(title: &'static str, desc: &'static str, ctl: Ctl) -> Row {
    Row { title, desc, ctl }
}
pub(super) const fn header(title: &'static str) -> Row {
    Row { title, desc: "", ctl: Ctl::Header }
}

/// The page with the plugins above its rows (plugins.rs).
pub const PLUGINS: &str = "Plugins";

/// Rusty Explorer's Folder Options.
pub const FOLDER_OPTIONS: &str = "Folder Options";

/// The sidebar has this place ("shell:network").
fn has_place(c: &Config, target: &str) -> bool {
    c.sections.iter().any(|s| s.visible && s.items.iter().any(|i| i.target.eq_ignore_ascii_case(target)))
}
fn set_place(c: &mut Config, label: &str, target: &str, on: bool) {
    for s in c.sections.iter_mut() {
        s.items.retain(|i| !i.target.eq_ignore_ascii_case(target));
    }
    if !on {
        return;
    }
    let item = SidebarItem { label: label.into(), target: target.into() };
    // next to the other places, else in a section of its own
    let of_places = |s: &SidebarSection| s.kind == SectionKind::Custom && s.visible && (s.title == "Places" || s.items.iter().any(|i| i.target.starts_with("shell:")));
    match c.sections.iter_mut().find(|s| of_places(s)) {
        Some(s) => s.items.insert(0, item),
        None => c.sections.push(SidebarSection { title: "Places".into(), kind: SectionKind::Custom, collapsed: false, visible: true, items: vec![item] }),
    }
}
/// The defaults of the Folder Options page.
fn restore(c: &mut Config) {
    let d = Config::default();
    c.open_to = d.open_to;
    c.own_window = d.own_window;
    c.single_click = d.single_click;
    c.underline_always = d.underline_always;
    c.recent_files = d.recent_files;
    c.frequent_folders = d.frequent_folders;
    c.thumb_type_icon = d.thumb_type_icon;
    c.item_tips = d.item_tips;
    c.tip_sizes = d.tip_sizes;
    c.title_full_path = d.title_full_path;
    c.show_system = d.show_system;
    c.hide_empty_drives = d.hide_empty_drives;
    c.hide_merge_conflicts = d.hide_merge_conflicts;
    c.restore_windows = d.restore_windows;
    c.drive_letters = d.drive_letters;
    c.color_ntfs = d.color_ntfs;
    c.preview_handlers = d.preview_handlers;
    c.status_bar = d.status_bar;
    c.type_to_search = d.type_to_search;
    c.nav_cloud_status = d.nav_cloud_status;
    c.nav_follow = d.nav_follow;
    c.nav_all_folders = d.nav_all_folders;
    c.nav_libraries = d.nav_libraries;
    c.search_system = d.search_system;
    c.search_archives = d.search_archives;
    c.search_contents = d.search_contents;
    c.view_mode = d.view_mode;
    c.view_thispc = d.view_thispc;
    c.view_network = d.view_network;
    c.sort_col = d.sort_col;
    c.sort_asc = d.sort_asc;
    c.col_widths = d.col_widths;
    c.show_thumbnails = d.show_thumbnails;
    c.compact_view = d.compact_view;
    c.show_hidden = d.show_hidden;
    c.show_ext = d.show_ext;
    c.item_checkboxes = d.item_checkboxes;
    c.nav_pane = d.nav_pane;
    for (label, target) in [("Network", "shell:network"), ("This PC", "shell:thispc")] {
        if !has_place(c, target) {
            set_place(c, label, target, true);
        }
    }
}

/// The page with the icons to choose instead of rows (iconpage.rs).
const ICONS: &str = "App icons";

pub fn areas() -> &'static [Area] {
    static A: OnceLock<Vec<Area>> = OnceLock::new();
    A.get_or_init(|| {
        let mut v = vec![
            Area { name: updates::UPDATES, desc: "Every app and plugin, what is installed and what is new", glyph: '\u{E895}', rows: vec![] },
            Area { name: updates::CHANGELOG, desc: "What changed in each version", glyph: '\u{E81C}', rows: vec![] },
            Area { name: updates::REPORT, desc: "Something doesn't work: tell us on GitHub", glyph: '\u{EBE8}', rows: vec![] },
        ];
        v.extend(make());
        v.extend(apps::areas());
        v
    })
}
/// The groups of the pages: its title, and the first page after it.
pub fn groups() -> [(&'static str, usize); 3] {
    let n = areas().len();
    [("", 3), ("Rusty Explorer", n - apps::areas().len()), ("Other apps", n)]
}
/// The page with this name ("Taskbar"), or the list of them.
pub fn page(name: &str) -> Page {
    areas().iter().position(|a| a.name.eq_ignore_ascii_case(name)).map_or(Page::OwnHome, Page::Own)
}
/// What matches all the words: (text, name of its page, page).
pub fn matches(words: &[&str]) -> Vec<(&'static str, &'static str, usize)> {
    let mut out = vec![];
    for (i, a) in areas().iter().enumerate() {
        let hit = |t: &str| {
            let t = t.to_lowercase();
            words.iter().all(|w| t.contains(w))
        };
        if hit(&format!("{} rustify my windows rusty explorer settings", a.name)) {
            out.push((a.name, "", i));
        }
        for r in a.rows.iter().filter(|r| !matches!(r.ctl, Ctl::Header) && r.title != a.name) {
            if hit(&format!("{} {} {}", r.title, r.desc, a.name)) {
                out.push((r.title, a.name, i));
            }
        }
    }
    // the ones with the words in their name first
    out.sort_by_key(|m| !words.iter().all(|w| m.0.to_lowercase().contains(w)));
    out
}

/// Choices for the threads of a kind of work (0 = automatic).
const THREADS: [u32; 19] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 24, 32];
const THREAD_LABELS: &[&str] = &["Automatic", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "24", "32"];
fn thread_pos(n: u32) -> usize {
    THREADS.iter().rposition(|&x| x <= n).unwrap_or(0)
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

fn make() -> Vec<Area> {
    vec![
        Area {
            name: "Desktop and colors",
            desc: "Dark or light, desktop icons",
            glyph: '\u{E771}',
            rows: vec![
                row("App mode", "Choose the colors of Rusty Explorer", Ctl::Choice(&["Follow Windows", "Dark", "Light"], |c| c.theme as usize, |c, v| c.theme = v as u8)),
                row("Look of the Control Panel", "Forged is Rusty Explorer's own, Classic is like the Control Panel of Windows, Modern like its Settings app", Ctl::Choice(&["Forged", "Classic", "Modern"], |c| c.cp_look as usize, |c, v| c.cp_look = v.min(2) as u8)),
                row("Show desktop icons", "Icons from your Desktop folders, This PC and Recycle Bin", Ctl::Toggle(|c| c.desktop_icons, |c, v| c.desktop_icons = v)),
                row("Auto arrange desktop icons", "Keep icons in columns from the top left, sorted by name. Turn off to drag them anywhere", Ctl::Toggle(|c| c.desktop_auto_arrange, |c, v| c.desktop_auto_arrange = v)),
                row("Align desktop icons to grid", "Icons you drag snap to an even grid", Ctl::Toggle(|c| c.desktop_grid, |c, v| c.desktop_grid = v)),
            ],
        },
        Area { name: ICONS, desc: "Our icon or Windows' own for each app", glyph: '\u{E71D}', rows: vec![] },
        Area {
            name: "Taskbar",
            desc: "Position, size, buttons, clock, notification area",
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
                row("Watch above the calendar", "Click the clock to see it, with the seconds", Ctl::Choice(&crate::watch::NAMES, |c| c.clock_face as usize, |c, v| c.clock_face = v.min(2) as u8)),
                row("Date and time formats", "How Windows and the clock write the date and the time", Ctl::Button("Change", |_| {
                    super::open_uri("ms-settings:dateandtime");
                })),
                row("Show seconds in the clock", "Uses slightly more power", Ctl::Toggle(|c| c.clock_seconds, |c, v| c.clock_seconds = v)),
            ],
        },
        Area {
            name: "Notifications",
            desc: "Do not disturb",
            glyph: '\u{EA8F}',
            rows: vec![row("Do not disturb", "Notifications go straight to the notification center", Ctl::Toggle(|c| c.dnd, |c, v| c.dnd = v))],
        },
        Area {
            name: "File Explorer",
            desc: "Title bar, deleting, transfers",
            glyph: '\u{E8B7}',
            rows: vec![
                header("Appearance"),
                row("Modern title bar", "Tabs in the title bar with Windows 11 style caption buttons. Turn off for the standard Windows title bar", Ctl::Toggle(|c| c.modern_titlebar, |c, v| c.modern_titlebar = v)),
                row(FOLDER_OPTIONS, "Views, hidden files, clicks, the sidebar and search", Ctl::Button("Open", |_| super::open_own(FOLDER_OPTIONS))),
                header("Files"),
                row("Ask before permanently deleting files", "", Ctl::Toggle(|c| c.confirm_delete, |c, v| c.confirm_delete = v)),
                header("Transfers"),
                row("Show details of transfers", "The speed graph, the folders and the time left; the same as More details in the Transfers window", Ctl::Toggle(|c| c.transfer_details, |c, v| c.transfer_details = v)),
                header("Threads to start with"),
                row("Copying", "Between folders and drives of this PC and the network. Spinning disks start with one", Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Copy as usize]), |c, v| c.threads[Threads::Copy as usize] = THREADS[v.min(18)])),
                row("Moving", "To another drive. On the same drive it is instant", Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Move as usize]), |c, v| c.threads[Threads::Move as usize] = THREADS[v.min(18)])),
                row("Deleting", "For good, also when the Recycle Bin is emptied", Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Delete as usize]), |c, v| c.threads[Threads::Delete as usize] = THREADS[v.min(18)])),
                row("Moving to the Recycle Bin", "Matters with many items: a folder is a single step", Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Recycle as usize]), |c, v| c.threads[Threads::Recycle as usize] = THREADS[v.min(18)])),
                row("FTP servers", "Uploads and downloads. Many servers limit the connections of one user", Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Ftp as usize]), |c, v| c.threads[Threads::Ftp as usize] = THREADS[v.min(18)])),
                row("Searching", "For looking inside files", Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Search as usize]), |c, v| c.threads[Threads::Search as usize] = THREADS[v.min(18)])),
                row("Thumbnails", "After the next start of Rusty Explorer", Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Thumbnails as usize]), |c, v| c.threads[Threads::Thumbnails as usize] = THREADS[v.min(18)])),
                row("While it runs", "The Transfers window has - and + buttons to change the threads of one job", Ctl::Info),
            ],
        },
        Area {
            name: FOLDER_OPTIONS,
            desc: "Opening, showing and searching files and folders",
            glyph: '\u{E838}',
            rows: vec![
                header("General"),
                row("Open Rusty Explorer to", "What a new window or tab shows", Ctl::Choice(&["This PC", "Your folder", "Desktop", "Documents", "Downloads", "Recent"], |c| c.open_to as usize, |c, v| c.open_to = v.min(5) as u8)),
                row("Browse folders", "Where a folder opens", Ctl::Choice(&["In the same window", "In its own window"], |c| c.own_window as usize, |c, v| c.own_window = v == 1)),
                row("Click items as follows", "With a single click, pointing at an item selects it", Ctl::Choice(&["Double-click to open", "Single-click to open"], |c| c.single_click as usize, |c, v| c.single_click = v == 1)),
                row("Underline names", "When a single click opens an item", Ctl::Choice(&["Only when I point at them", "Always"], |c| c.underline_always as usize, |c, v| c.underline_always = v == 1)),
                header("Privacy"),
                row("Show recently used files", "Rusty Explorer remembers the files you open, only on this PC and only while this is on", Ctl::Toggle(|c| c.recent_files, |c, v| c.recent_files = v)),
                row("Show frequently used folders", "Rusty Explorer remembers the folders you open, only on this PC and only while this is on", Ctl::Toggle(|c| c.frequent_folders, |c, v| c.frequent_folders = v)),
                row("Clear File Explorer history", "Forgets the recent files and frequent folders", Ctl::Button("Clear", |h| {
                    if crate::dialogs::confirm(h, "Clear File Explorer history", "Forget the recent files and frequent folders? The files and folders themselves stay.") {
                        crate::recent::clear();
                    }
                })),
                header("Folder views"),
                row("View of folders", "Every folder is shown this way", Ctl::Choice(VIEW_LABELS, |c| view_pos(c.view_mode), |c, v| c.view_mode = VIEW_ORDER[v.min(7)])),
                row("View of This PC", "How drives and network locations are shown", Ctl::Choice(VIEW_LABELS, |c| view_pos(c.view_thispc), |c, v| c.view_thispc = VIEW_ORDER[v.min(7)])),
                row("Reset folders", "The views, sorting and column widths Rusty Explorer comes with", Ctl::Button("Reset", |_| {
                    change(|c| {
                        let d = Config::default();
                        (c.view_mode, c.view_thispc, c.view_network) = (d.view_mode, d.view_thispc, d.view_network);
                        (c.sort_col, c.sort_asc, c.col_widths) = (d.sort_col, d.sort_asc, d.col_widths);
                    })
                })),
                header("Files and folders"),
                row("Show thumbnails", "Previews of pictures, videos and documents instead of icons", Ctl::Toggle(|c| c.show_thumbnails, |c, v| c.show_thumbnails = v)),
                row("Display file icon on thumbnails", "The icon of the file's type in a corner", Ctl::Toggle(|c| c.thumb_type_icon, |c, v| c.thumb_type_icon = v)),
                row("Decrease space between items", "Compact view", Ctl::Toggle(|c| c.compact_view, |c, v| c.compact_view = v)),
                row("Show pop-up description for folder and desktop items", "When you point at one", Ctl::Toggle(|c| c.item_tips, |c, v| c.item_tips = v)),
                row("Display file size information in folder tips", "The size and contents of the folder you point at", Ctl::Toggle(|c| c.tip_sizes, |c, v| c.tip_sizes = v)),
                row("Display the full path in the title bar", "", Ctl::Toggle(|c| c.title_full_path, |c, v| c.title_full_path = v)),
                row("Show hidden files and folders", "", Ctl::Toggle(|c| c.show_hidden, |c, v| c.show_hidden = v)),
                row("Show protected operating system files", "Together with the hidden files. Windows needs these files to start and run", Ctl::SysToggle(|| crate::config::get().show_system, |v| {
                    let text = "These files are needed to start and run Windows. Deleting or changing them can make this PC inoperable.\n\nShow them?";
                    if !v || crate::dialogs::confirm(unsafe { GetForegroundWindow() }, "Protected operating system files", text) {
                        change(|c| c.show_system = v);
                    }
                })),
                row("Show file name extensions", "", Ctl::Toggle(|c| c.show_ext, |c, v| c.show_ext = v)),
                row("Hide empty drives", "Card readers and disc drives with nothing in them", Ctl::Toggle(|c| c.hide_empty_drives, |c, v| c.hide_empty_drives = v)),
                row("Show drive letters", "", Ctl::Toggle(|c| c.drive_letters, |c, v| c.drive_letters = v)),
                row("Hide folder merge conflicts", "Turn off to be asked before a folder is merged with one of the same name", Ctl::Toggle(|c| c.hide_merge_conflicts, |c, v| c.hide_merge_conflicts = v)),
                row("Show encrypted or compressed NTFS files in color", "Compressed in blue, encrypted in green", Ctl::Toggle(|c| c.color_ntfs, |c, v| c.color_ntfs = v)),
                row("Restore previous folder windows at logon", "The folder windows open when you sign out come back", Ctl::Toggle(|c| c.restore_windows, |c, v| c.restore_windows = v)),
                row("Show preview handlers in preview pane", "Previews made by the programs installed on this PC", Ctl::Toggle(|c| c.preview_handlers, |c, v| c.preview_handlers = v)),
                row("Show status bar", "", Ctl::Toggle(|c| c.status_bar, |c, v| c.status_bar = v)),
                row("Use check boxes to select items", "", Ctl::Toggle(|c| c.item_checkboxes, |c, v| c.item_checkboxes = v)),
                row("When typing into list view", "", Ctl::Choice(&["Select the typed item in the view", "Type into the search box"], |c| c.type_to_search as usize, |c, v| c.type_to_search = v == 1)),
                header("Navigation pane"),
                row("Show navigation pane", "The sidebar", Ctl::Toggle(|c| c.nav_pane, |c, v| c.nav_pane = v)),
                row("Always show availability status", "Whether cloud folders are on this PC or online only", Ctl::Toggle(|c| c.nav_cloud_status, |c, v| c.nav_cloud_status = v)),
                row("Expand to open folder", "", Ctl::Toggle(|c| c.nav_follow, |c, v| c.nav_follow = v)),
                row("Show all folders", "A tree with every drive and folder of this PC", Ctl::Toggle(|c| c.nav_all_folders, |c, v| c.nav_all_folders = v)),
                row("Show libraries", "", Ctl::Toggle(|c| c.nav_libraries, |c, v| c.nav_libraries = v)),
                row("Show Network", "", Ctl::Toggle(|c| has_place(c, "shell:network"), |c, v| set_place(c, "Network", "shell:network", v))),
                row("Show This PC", "", Ctl::Toggle(|c| has_place(c, "shell:thispc"), |c, v| set_place(c, "This PC", "shell:thispc", v))),
                header("Search"),
                row("Include system directories", "", Ctl::Toggle(|c| c.search_system, |c, v| c.search_system = v)),
                row("Include compressed files (ZIP, CAB...)", "Finds files inside of them", Ctl::Toggle(|c| c.search_archives, |c, v| c.search_archives = v)),
                row("Always search file names and contents", "This might take several minutes. Files that are only online are searched by name", Ctl::Toggle(|c| c.search_contents, |c, v| c.search_contents = v)),
                header("Defaults"),
                row("Restore defaults", "Every option of this page. Your history and the folders in the sidebar stay", Ctl::Button("Restore", |h| {
                    if crate::dialogs::confirm(h, "Folder Options", "Set every option of this page back to its default?") {
                        change(restore);
                    }
                })),
            ],
        },
        Area {
            name: "Screen capture",
            desc: "Recording sound and quality",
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
        Area {
            name: "Multitasking",
            desc: "Snapping windows",
            glyph: '\u{E8A9}',
            rows: vec![
                row("Snap windows", "Drag windows to the edges, corners or the layouts bar at the top of the screen", Ctl::Toggle(|c| c.snap_enabled, |c, v| c.snap_enabled = v)),
                row("Snap assist", "After snapping, suggest other windows to fill the rest of the screen", Ctl::Toggle(|c| c.snap_assist, |c, v| c.snap_assist = v)),
            ],
        },
        Area {
            name: "Audio",
            desc: "Voicemeeter",
            glyph: '\u{E767}',
            rows: vec![
                header("Voicemeeter"),
                row("Control Voicemeeter", "While Voicemeeter runs, the volume icon and the sound mixer drive its buses and strips", Ctl::Toggle(|c| c.vm_enabled, |c, v| c.vm_enabled = v)),
                row("Volume slider controls", "The Voicemeeter bus the volume icon and the volume keys change", Ctl::Choice(VM_BUSES, |c| VM_BUSES.iter().position(|b| b.eq_ignore_ascii_case(&c.vm_master)).unwrap_or(0), |c, v| c.vm_master = VM_BUSES[v.min(VM_BUSES.len() - 1)].to_string())),
                row("Maximum volume", "Bus gain at the top of the volume slider", Ctl::Choice(&["0 dB", "+6 dB", "+12 dB"], |c| (c.vm_max_gain.clamp(0, 12) / 6) as usize, |c, v| c.vm_max_gain = v.min(2) as i32 * 6)),
            ],
        },
        Area {
            name: PLUGINS,
            desc: "Cloud drives, calendars and other additions",
            glyph: '\u{EA86}',
            rows: vec![
                header("More"),
                row("Safe mode", "On after repeated crashes: plugins that run inside Rusty Explorer (DLLs) stay off", Ctl::Toggle(|c| c.plugins_safe_mode, |c, v| c.plugins_safe_mode = v)),
                row("Plugin developers", "How to write a plugin, in any language", Ctl::Button("Read", |h| {
                    shell_exec(h, "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/plugins.md", "", None, None);
                })),
            ],
        },
        Area {
            name: "General",
            desc: "Default file manager, dialogs and shell, right-click menu, log files",
            glyph: '\u{E713}',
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
                row("Open Rusty Calculator for Windows' Calculator", "Its entry in Start, its pins and \"calc\" open ours, and so does the keyboard's calculator key", Ctl::Toggle(|c| c.our_calc, |c, v| c.our_calc = v)),
                row("Open Rusty Notepad for Windows' Notepad", "Its entry in Start, its pins and \"notepad\" open ours", Ctl::Toggle(|c| c.our_notepad, |c, v| c.our_notepad = v)),
                row("Open Rusty Snipping Tool for Windows' Snipping Tool", "Its entry in Start, its pins and \"snippingtool\" open ours", Ctl::Toggle(|c| c.our_snip, |c, v| c.our_snip = v)),
                header("Shell"),
                row("Context menu", "Choose the commands in the right-click menu of files, folders and the desktop", Ctl::Button("Customize", |h| crate::ctxedit::open_editor(h))),
                header("Maintenance"),
                row("Settings folder", "config.ini and the Rusty Explorer data", Ctl::Button("Open", |_| {
                    crate::fm::open_window(crate::vfs::Loc::Local(crate::config::config_dir()), None);
                })),
                header("Diagnostics"),
                row("Log detail", "How much Rusty Explorer writes to its log files. Detailed is best for reporting problems", Ctl::Choice(&crate::logging::LEVEL_NAMES, |c| c.log_level.min(4) as usize, |c, v| c.log_level = v.min(4) as u8)),
                row("Log files", "One file per process, with crash and hang reports. Send these when reporting a problem", Ctl::Button("Open", |_| {
                    let d = crate::logging::dir();
                    let _ = std::fs::create_dir_all(&d);
                    crate::fm::open_window(crate::vfs::Loc::Local(d), None);
                })),
                row("Restart Rusty Explorer", "Reloads the taskbar, desktop and tray", Ctl::Button("Restart", |_| {
                    crate::app::ask_main(crate::app::Ask::Restart)
                })),
            ],
        },
        Area {
            name: "About",
            desc: "Version",
            glyph: '\u{E946}',
            rows: vec![row("Rusty Explorer", concat!("Version ", env!("CARGO_PKG_VERSION"), ". A replacement for explorer.exe written in Rust, with no external crates"), Ctl::Info)],
        },
    ]
}

impl Cp {
    /// The list of pages.
    pub(super) fn draw_own_home(&self, p: &mut Pen) {
        p.title("Rustify My Windows");
        let mut from = 0;
        for (title, to) in groups() {
            if !title.is_empty() {
                p.section(title);
            }
            p.page_grid(areas().iter().enumerate().take(to).skip(from).map(|(i, a)| (a.glyph, a.name.to_string(), a.desc.to_string(), Hot::Nav(Page::Own(i)))).collect());
            from = to;
        }
        p.section("Look of this window");
        p.page_grid(super::LOOKS.iter().enumerate().map(|(i, l)| (if p.look == i as u8 { '\u{E73E}' } else { '\u{E790}' }, l.0.to_string(), l.1.to_string(), Hot::Look(i as u8))).collect());
    }

    pub(super) fn draw_own(&self, p: &mut Pen, area: usize) {
        let Some(a) = areas().get(area) else { return };
        p.title(a.name);
        if a.name == PLUGINS {
            self.draw_plugins(p);
        }
        match a.name {
            ICONS => self.draw_app_icons(p),
            updates::UPDATES => self.draw_updates(p),
            updates::CHANGELOG => self.draw_changelog(p),
            updates::REPORT => self.draw_report(p),
            _ => {}
        }
        let app = apps::of(a.name);
        let there = app.is_none_or(|a| a.exe().is_some());
        if let Some(x) = app {
            if there {
                p.links_flow(&[(format!("Open {}", x.name), Hot::OpenApp(x.name)), ("Report a bug".to_string(), Hot::Upd(updates::Upd::Report(x.name.into())))], p.f.ui);
            } else {
                p.para(&format!("{} isn't installed.", x.name), p.t.dim);
                p.links_flow(&[("Install it from Updates".to_string(), Hot::Nav(page(updates::UPDATES)))], p.f.ui);
            }
        }
        let cfg = crate::config::snapshot();
        for (i, r) in a.rows.iter().enumerate() {
            let shape = match r.ctl {
                Ctl::Header => {
                    p.section(r.title);
                    continue;
                }
                Ctl::Toggle(get, _) => Shape::Switch(get(&cfg)),
                Ctl::SysToggle(get, _) => Shape::Switch(get()),
                Ctl::Choice(opts, get, _) => Shape::Combo(opts.get(get(&cfg)).copied().unwrap_or("").into()),
                Ctl::Button(label, _) => Shape::Button(label.into()),
                Ctl::AppToggle(x, key, default) => Shape::Switch(x.on(key, default)),
                // (a value that isn't in the list, as a converter of the calculator, is shown as it is)
                Ctl::AppChoice(x, key, texts, values, default) => match x.get(key) {
                    v if v.is_empty() => Shape::Combo(texts[default].into()),
                    v => Shape::Combo(values.iter().position(|x| *x == v).map_or(v, |i| texts[i].into())),
                },
                Ctl::Info => Shape::None,
            };
            p.set_row(r.title, r.desc, 0, shape, there, &|_: Op| Hot::Own(area, i), None);
        }
    }

    /// The menu of a choice, under its control. None when it stays as it was.
    fn choose_at(&self, hot: &Hot, texts: &[&str], cur: Option<usize>) -> Option<usize> {
        let at = self.hots.iter().find(|(_, h)| h == hot).map(|x| x.0).unwrap_or_default();
        let mut pt = POINT { x: at.left, y: at.bottom };
        unsafe { ClientToScreen(self.hwnd, &mut pt) };
        let list: Vec<String> = texts.iter().map(|o| o.to_string()).collect();
        native::choose(self.hwnd, pt.x, pt.y, &list, cur).filter(|v| Some(*v) != cur)
    }

    /// A click on the control of a row: switches flip, choices open a menu.
    pub(super) fn own_act(&mut self, area: usize, i: usize) {
        let Some(r) = areas().get(area).and_then(|a| a.rows.get(i)) else { return };
        match r.ctl {
            Ctl::Toggle(get, set) => {
                let v = !get(&crate::config::snapshot());
                change(move |c| set(c, v));
            }
            Ctl::SysToggle(get, set) => set(!get()),
            Ctl::Choice(opts, get, set) => {
                let cur = get(&crate::config::snapshot());
                if let Some(v) = self.choose_at(&Hot::Own(area, i), opts, Some(cur)) {
                    change(move |c| set(c, v));
                }
            }
            Ctl::Button(_, f) => f(self.hwnd),
            Ctl::AppToggle(x, key, default) => x.set(key, if x.on(key, default) { "0" } else { "1" }),
            Ctl::AppChoice(x, key, texts, values, default) => {
                let v = x.get(key);
                let cur = if v.is_empty() { Some(default) } else { values.iter().position(|x| *x == v) };
                if let Some(i) = self.choose_at(&Hot::Own(area, i), texts, cur) {
                    x.set(key, values[i]);
                }
            }
            Ctl::Header | Ctl::Info => {}
        }
        if self.on_plugins() {
            // safe mode stops and starts them
            crate::plugins::sync();
        }
        invalidate(self.hwnd);
    }
}
