//! The Rustify My Windows section of the Control Panel: Updates and Changelog (updates.rs), Rusty Explorer's own
//! settings, a page per area with switches, choices and buttons, and a page for each other app (apps.rs). Every change is applied immediately (config::update persists it
//! and every window, also the ones of other Rusty Explorer processes, reads it again).
use super::catalog::Page;
use super::pages::{Ctl as Shape, Op};
use super::store::STORE;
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
    DictateLanguage,
    /// A Windows integration switch that is not stored in config.ini.
    SysToggle(fn() -> bool, fn(bool)),
    Button(&'static str, fn(HWND)),
    /// A setting of another app: its key and default.
    AppToggle(&'static apps::App, &'static str, bool),
    /// Its key, the texts, their values, the default.
    AppChoice(&'static apps::App, &'static str, &'static [&'static str], &'static [&'static str], usize),
    /// The language of all our apps, kept in the registry (shared/i18n.rs).
    Language,
    /// A shortcut (hotkeys.rs): a click asks for another one.
    Keys(fn(&Config) -> &String, fn(&mut Config, String)),
    /// What a shortcut of the Office key opens (officekeys.rs).
    Office(usize),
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
    c.date_folders_first = d.date_folders_first;
    c.col_widths = d.col_widths;
    c.show_thumbnails = d.show_thumbnails;
    c.compact_view = d.compact_view;
    c.show_hidden = d.show_hidden;
    c.show_ext = d.show_ext;
    c.item_checkboxes = d.item_checkboxes;
    c.nav_pane = d.nav_pane;
    for (label, target) in [(tr!("Network"), "shell:network"), (tr!("This PC"), "shell:thispc")] {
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
            Area { name: updates::UPDATES, desc: tr!("Every app and plugin, what is installed and what is new"), glyph: '\u{E895}', rows: vec![] },
            Area { name: updates::CHANGELOG, desc: tr!("What changed in each version"), glyph: '\u{E81C}', rows: vec![] },
            Area { name: updates::REPORT, desc: tr!("Something doesn't work: tell us on GitHub"), glyph: '\u{EBE8}', rows: vec![] },
            apps::graphics(),
            Area {
                name: "Language",
                desc: tr!("Of Rusty Explorer, the other apps and the plugins"),
                glyph: '\u{F2B7}',
                rows: vec![
                    row(tr!("Language of the apps"), tr!("For every app of Rustify My Windows. Dates and numbers follow the region of Windows"), Ctl::Language),
                    row(tr!("Translations"), tr!("Your own files here come before ours: correct a text, or add a language. How to is in docs/translating.md on GitHub"), Ctl::Button(tr!("Open"), |_| {
                        let d = expand_env("%APPDATA%\\RustifyMyWindows\\lang");
                        let _ = std::fs::create_dir_all(&d);
                        crate::fm::open_window(crate::vfs::Loc::Local(d), None);
                    })),
                ],
            },
        ];
        v.extend(make());
        v.extend(apps::areas());
        v
    })
}
/// The groups of the pages: its title, and the first page after it.
pub fn groups() -> [(&'static str, usize); 3] {
    let n = areas().len();
    [("", 5), ("Rusty Explorer", n - apps::areas().len()), (tr!("Other apps"), n)]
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
        if hit(&format!("{} {} rustify my windows rusty explorer settings", a.name, crate::i18n::tr(a.name))) {
            out.push((crate::i18n::tr(a.name), "", i));
        }
        for r in a.rows.iter().filter(|r| !matches!(r.ctl, Ctl::Header) && r.title != a.name) {
            if hit(&format!("{} {} {}", r.title, r.desc, a.name)) {
                out.push((r.title, crate::i18n::tr(a.name), i));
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

/// The language of every app of ours: "" is the one of Windows. The other apps change at once (what is written in an
/// open window, when it is opened again); Rusty Explorer has texts all over, so it starts again.
fn set_language(code: &str) {
    use crate::i18n::{KEY, VALUE};
    let ok = if code.is_empty() { reg_delete_value(HKEY_CURRENT_USER, KEY, VALUE) } else { reg_set_string(HKEY_CURRENT_USER, KEY, VALUE, code) };
    if !ok {
        return crate::dialogs::error(unsafe { GetForegroundWindow() }, tr!("The language couldn't be saved."));
    }
    for a in apps::all() {
        a.changed();
    }
    // (asked in the new language)
    crate::i18n::reload();
    if crate::dialogs::confirm(unsafe { GetForegroundWindow() }, tr!("Language"), tr!("Restart Rusty Explorer now to change its language? The taskbar goes for a moment, and its windows close and open again.")) {
        crate::app::ask_main(crate::app::Ask::Restart);
    }
}

/// Another shortcut, typed as text until it is one.
fn ask_keys(hwnd: HWND, title: &str, now: &str) -> Option<String> {
    use crate::dialogs::Field;
    let mut value = now.to_string();
    loop {
        let fields = vec![Field::text(tr!("Shortcut"), &value), Field::Note(tr!("Win and a key, with Ctrl, Alt or Shift between them if you like. For example Win+Shift+C, Win+Alt+Space or Win+Ctrl+F5.").into())];
        value = crate::dialogs::form(hwnd, title, "", fields, tr!("Save"))?[0].text();
        match crate::hotkeys::parse(&value) {
            Some(k) => return Some(crate::hotkeys::text(k)),
            None => crate::dialogs::error(hwnd, tr!("That isn't a shortcut that can be used. It needs Win and one more key.")),
        }
    }
}
/// The formats the window of the Color Picker lists.
fn ask_formats(hwnd: HWND) {
    use crate::dialogs::Field;
    let on = crate::config::snapshot().pick_formats;
    let fields = crate::colorpick::IDS.iter().zip(crate::colorpick::NAMES).map(|(id, name)| Field::check(name, on.iter().any(|x| x == id))).collect();
    let Some(v) = crate::dialogs::form(hwnd, tr!("Color formats"), "", fields, tr!("Save")) else { return };
    let list: Vec<String> = crate::colorpick::IDS.iter().zip(&v).filter(|(_, v)| matches!(v, crate::dialogs::Value::Bool(true))).map(|x| x.0.to_string()).collect();
    change(move |c| c.pick_formats = list);
}
fn ask_excluded(hwnd: HWND) {
    use crate::dialogs::Field;
    let now = crate::config::snapshot().top_excluded.join(", ");
    let fields = vec![Field::text(tr!("Programs"), &now), Field::Note(tr!("The names of their files, with commas between them. For example outlook.exe, notepad.exe").into())];
    let Some(v) = crate::dialogs::form(hwnd, tr!("Excluded apps"), "", fields, tr!("Save")) else { return };
    let list: Vec<String> = v[0].text().split([',', ';']).map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect();
    change(move |c| c.top_excluded = list);
}
const TOP_COLORS: [&str; 6] = ["", "e74856", "ff8c00", "10893e", "0078d7", "8764b8"];
const TOP_OPACITY: [u32; 5] = [100, 80, 60, 40, 20];
const TOP_WIDTHS: [u32; 6] = [2, 4, 6, 8, 12, 16];

fn live_on(c: &Config, who: &str) -> bool {
    !c.live_off.iter().any(|s| s == who)
}
fn set_live(c: &mut Config, who: &str, on: bool) {
    c.live_off.retain(|s| s != who);
    if !on {
        c.live_off.push(who.into());
    }
}

fn make() -> Vec<Area> {
    vec![
        Area {
            name: "Desktop and colors",
            desc: tr!("Dark or light, desktop icons"),
            glyph: '\u{E771}',
            rows: vec![
                row(tr!("App mode"), tr!("Choose the colors of Rusty Explorer"), Ctl::Choice(&["Follow Windows", "Dark", "Light"], |c| c.theme as usize, |c, v| c.theme = v as u8)),
                row(tr!("Look of the Control Panel"), tr!("Forged is Rusty Explorer's own, Classic is like the Control Panel of Windows, Modern like its Settings app"), Ctl::Choice(&["Forged", "Classic", "Modern"], |c| c.cp_look as usize, |c, v| c.cp_look = v.min(2) as u8)),
                row(tr!("Animations"), tr!("Choose animation effects or reduce motion throughout Rusty Explorer"), Ctl::Choice(&["Use Windows setting", "Always", "Never"], |c| c.animations as usize, |c, v| c.animations = v.min(2) as u8)),
                row(tr!("Show desktop icons"), tr!("Icons from your Desktop folders, This PC and Recycle Bin"), Ctl::Toggle(|c| c.desktop_icons, |c, v| c.desktop_icons = v)),
                row(tr!("Auto arrange desktop icons"), tr!("Keep icons in columns from the top left, sorted by name. Turn off to drag them anywhere"), Ctl::Toggle(|c| c.desktop_auto_arrange, |c, v| c.desktop_auto_arrange = v)),
                row(tr!("Align desktop icons to grid"), tr!("Icons you drag snap to an even grid"), Ctl::Toggle(|c| c.desktop_grid, |c, v| c.desktop_grid = v)),
            ],
        },
        Area { name: ICONS, desc: tr!("Our icon or Windows' own for each app"), glyph: '\u{E71D}', rows: vec![] },
        Area {
            name: "Taskbar",
            desc: tr!("Position, size, buttons, clock, notification area"),
            glyph: '\u{E7F4}',
            rows: vec![
                header(tr!("Taskbar behaviors")),
                row(tr!("Taskbar position"), tr!("The screen edge the taskbar is attached to"), Ctl::Choice(&["Bottom", "Top", "Left", "Right"], |c| c.tb_edge as usize, |c, v| c.tb_edge = v.min(3) as u8)),
                row(tr!("Taskbar alignment"), tr!("Where the Start button and apps sit"), Ctl::Choice(&["Left / top", "Center"], |c| c.tb_align as usize, |c, v| c.tb_align = v.min(1) as u8)),
                row(tr!("Taskbar size"), tr!("Height (or width, on the side) of the taskbar"), Ctl::Choice(&["Small", "Medium", "Large"], |c| TB_HEIGHTS.iter().position(|&h| h >= c.tb_height).unwrap_or(1), |c, v| c.tb_height = TB_HEIGHTS[v.min(2)])),
                row(tr!("Automatically hide the taskbar"), tr!("Slides in when the pointer touches the screen edge"), Ctl::Toggle(|c| c.tb_autohide, |c, v| c.tb_autohide = v)),
                row(tr!("Show my taskbar on all displays"), tr!("One taskbar per monitor"), Ctl::Toggle(|c| c.tb_all_monitors, |c, v| c.tb_all_monitors = v)),
                row(tr!("Show my taskbar apps on"), tr!("With a taskbar on every display, where open windows get a button"), Ctl::Choice(&["All taskbars", "Main taskbar and taskbar where window is open", "Taskbar where window is open"], |c| c.tb_apps_on as usize, |c, v| c.tb_apps_on = v.min(2) as u8)),
                row(tr!("On-screen display"), tr!("Show volume and brightness when their keys are pressed"), Ctl::Toggle(|c| c.osd, |c, v| c.osd = v)),
                row(tr!("Taskbar menu"), tr!("Choose the commands in the right-click menu of the taskbar"), Ctl::Button(tr!("Customize"), |h| crate::ctxedit::open_taskbar_editor(h))),
                header(tr!("Taskbar buttons")),
                row(tr!("Show window titles"), tr!("Label the buttons instead of showing icons only"), Ctl::Toggle(|c| c.tb_labels, |c, v| c.tb_labels = v)),
                row(tr!("Show window previews"), tr!("Live thumbnails when hovering a running app"), Ctl::Toggle(|c| c.tb_previews, |c, v| c.tb_previews = v)),
                row(tr!("Import the pinned apps from Windows"), tr!("The apps pinned to the Windows taskbar, in their order"), Ctl::Button(tr!("Import"), |h| crate::winimport::import_pins(h))),
                header(tr!("Notification area")),
                row(tr!("Safely Remove Hardware"), tr!("Show its icon while an external drive is connected"), Ctl::Toggle(|c| c.tb_eject, |c, v| c.tb_eject = v)),
                row(tr!("Hide new icons"), tr!("Icons of newly installed apps go to the hidden icons. Drag icons between the taskbar and the hidden icons (^) to arrange them"), Ctl::Toggle(|c| c.tray_new_hidden, |c, v| c.tray_new_hidden = v)),
                row(tr!("Import the icons from Windows"), tr!("Which ones were on the Windows taskbar, which in its hidden icons menu, and their order"), Ctl::Button(tr!("Import"), |h| crate::winimport::import_tray(h))),
                header(tr!("Clock")),
                row(tr!("Watch above the calendar"), tr!("Click the clock to see it, with the seconds"), Ctl::Choice(&crate::watch::NAMES, |c| c.clock_face as usize, |c, v| c.clock_face = v.min(2) as u8)),
                row(tr!("Date and time formats"), tr!("How Windows and the clock write the date and the time"), Ctl::Button(tr!("Change"), |_| {
                    super::open_uri("ms-settings:dateandtime");
                })),
                row(tr!("Show seconds in the clock"), tr!("Uses slightly more power"), Ctl::Toggle(|c| c.clock_seconds, |c, v| c.clock_seconds = v)),
            ],
        },
        Area {
            name: "Notifications",
            desc: tr!("Do not disturb, live notifications"),
            glyph: '\u{EA8F}',
            rows: vec![
                row(tr!("Do not disturb"), tr!("Notifications go straight to the notification center"), Ctl::Toggle(|c| c.dnd, |c, v| c.dnd = v)),
                header(tr!("Live notifications")),
                row(tr!("Show live notifications"), tr!("Cards that stay on the screen while something is going on: a transfer, a timer, a recording. Drag one to put it anywhere; hold Ctrl to keep it from sticking to the edges"), Ctl::Toggle(|c| c.live, |c, v| c.live = v)),
                row(tr!("Where they appear"), tr!("On the main display"), Ctl::Choice(&crate::live::PLACES, |c| c.live_at as usize, |c, v| c.live_at = v.min(7) as u8)),
                row(tr!("Put them back"), tr!("The ones you dragged somewhere else appear with the others again"), Ctl::Button(tr!("Put back"), |_| change(|c| c.live_places.clear()))),
                row(tr!("File transfers"), tr!("While the Transfers window is closed or minimized"), Ctl::Toggle(|c| live_on(c, crate::live::TRANSFERS), |c, v| set_live(c, crate::live::TRANSFERS, v))),
                row(tr!("Focus sessions"), tr!("The time left"), Ctl::Toggle(|c| live_on(c, crate::live::FOCUS), |c, v| set_live(c, crate::live::FOCUS, v))),
                row(tr!("Other apps"), tr!("Right-click a card to turn off the ones of its app or plugin. This turns them all on again"), Ctl::Button(tr!("Turn on"), |_| change(|c| c.live_off.retain(|s| s.starts_with("own:"))))),
            ],
        },
        Area {
            name: "File Explorer",
            desc: tr!("Title bar, deleting, transfers"),
            glyph: '\u{E8B7}',
            rows: vec![
                header(tr!("Appearance")),
                row(tr!("Modern title bar"), tr!("Tabs in the title bar with Windows 11 style caption buttons. Turn off for the standard Windows title bar"), Ctl::Toggle(|c| c.modern_titlebar, |c, v| c.modern_titlebar = v)),
                row(FOLDER_OPTIONS, tr!("Views, hidden files, clicks, the sidebar and search"), Ctl::Button(tr!("Open"), |_| super::open_own(FOLDER_OPTIONS))),
                header(tr!("Files")),
                row(tr!("Ask before permanently deleting files"), "", Ctl::Toggle(|c| c.confirm_delete, |c, v| c.confirm_delete = v)),
                header(tr!("Transfers")),
                row(tr!("Show details of transfers"), tr!("The speed graph, the folders and the time left; the same as More details in the Transfers window"), Ctl::Toggle(|c| c.transfer_details, |c, v| c.transfer_details = v)),
                header(tr!("Threads to start with")),
                row(tr!("Copying"), tr!("Between folders and drives of this PC and the network. Spinning disks start with one"), Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Copy as usize]), |c, v| c.threads[Threads::Copy as usize] = THREADS[v.min(18)])),
                row(tr!("Moving"), tr!("To another drive. On the same drive it is instant"), Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Move as usize]), |c, v| c.threads[Threads::Move as usize] = THREADS[v.min(18)])),
                row(tr!("Deleting"), tr!("For good, also when the Recycle Bin is emptied"), Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Delete as usize]), |c, v| c.threads[Threads::Delete as usize] = THREADS[v.min(18)])),
                row(tr!("Moving to the Recycle Bin"), tr!("Matters with many items: a folder is a single step"), Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Recycle as usize]), |c, v| c.threads[Threads::Recycle as usize] = THREADS[v.min(18)])),
                row(tr!("FTP servers"), tr!("Uploads and downloads. Many servers limit the connections of one user"), Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Ftp as usize]), |c, v| c.threads[Threads::Ftp as usize] = THREADS[v.min(18)])),
                row(tr!("Searching"), tr!("For looking inside files"), Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Search as usize]), |c, v| c.threads[Threads::Search as usize] = THREADS[v.min(18)])),
                row(tr!("Thumbnails"), tr!("After the next start of Rusty Explorer"), Ctl::Choice(THREAD_LABELS, |c| thread_pos(c.threads[Threads::Thumbnails as usize]), |c, v| c.threads[Threads::Thumbnails as usize] = THREADS[v.min(18)])),
                row(tr!("While it runs"), tr!("The Transfers window has - and + buttons to change the threads of one job"), Ctl::Info),
            ],
        },
        Area {
            name: FOLDER_OPTIONS,
            desc: tr!("Opening, showing and searching files and folders"),
            glyph: '\u{E838}',
            rows: vec![
                header(tr!("General")),
                row(tr!("Open Rusty Explorer to"), tr!("What a new window or tab shows"), Ctl::Choice(&["This PC", "Your folder", "Desktop", "Documents", "Downloads", "Recent"], |c| c.open_to as usize, |c, v| c.open_to = v.min(5) as u8)),
                row(tr!("Browse folders"), tr!("Where a folder opens"), Ctl::Choice(&["In the same window", "In its own window"], |c| c.own_window as usize, |c, v| c.own_window = v == 1)),
                row(tr!("Click items as follows"), tr!("With a single click, pointing at an item selects it"), Ctl::Choice(&["Double-click to open", "Single-click to open"], |c| c.single_click as usize, |c, v| c.single_click = v == 1)),
                row(tr!("Underline names"), tr!("When a single click opens an item"), Ctl::Choice(&["Only when I point at them", "Always"], |c| c.underline_always as usize, |c, v| c.underline_always = v == 1)),
                header(tr!("Privacy")),
                row(tr!("Show recently used files"), tr!("Rusty Explorer remembers the files you open, only on this PC and only while this is on"), Ctl::Toggle(|c| c.recent_files, |c, v| c.recent_files = v)),
                row(tr!("Show frequently used folders"), tr!("Rusty Explorer remembers the folders you open, only on this PC and only while this is on"), Ctl::Toggle(|c| c.frequent_folders, |c, v| c.frequent_folders = v)),
                row(tr!("Clear File Explorer history"), tr!("Forgets the recent files, the frequent folders and what was typed in Run"), Ctl::Button(tr!("Clear"), |h| {
                    if crate::dialogs::confirm(h, tr!("Clear File Explorer history"), tr!("Forget the recent files, the frequent folders and what was typed in Run? The files and folders themselves stay.")) {
                        crate::recent::clear();
                        crate::config::update(|c| c.run_history.clear());
                    }
                })),
                header(tr!("Folder views")),
                row(tr!("View of folders"), tr!("Every folder is shown this way"), Ctl::Choice(VIEW_LABELS, |c| view_pos(c.view_mode), |c, v| c.view_mode = VIEW_ORDER[v.min(7)])),
                row(tr!("View of This PC"), tr!("How drives and network locations are shown"), Ctl::Choice(VIEW_LABELS, |c| view_pos(c.view_thispc), |c, v| c.view_thispc = VIEW_ORDER[v.min(7)])),
                row(tr!("Folders first when sorting by date"), tr!("Turn off to mix folders and files, so the newest or oldest item comes first whatever it is"), Ctl::Toggle(|c| c.date_folders_first, |c, v| c.date_folders_first = v)),
                row(tr!("Reset folders"), tr!("The views, sorting and column widths Rusty Explorer comes with"), Ctl::Button(tr!("Reset"), |_| {
                    change(|c| {
                        let d = Config::default();
                        (c.view_mode, c.view_thispc, c.view_network) = (d.view_mode, d.view_thispc, d.view_network);
                        (c.sort_col, c.sort_asc, c.col_widths) = (d.sort_col, d.sort_asc, d.col_widths);
                        c.date_folders_first = d.date_folders_first;
                    })
                })),
                header(tr!("Files and folders")),
                row(tr!("Show thumbnails"), tr!("Previews of pictures, videos and documents instead of icons"), Ctl::Toggle(|c| c.show_thumbnails, |c, v| c.show_thumbnails = v)),
                row(tr!("Display file icon on thumbnails"), tr!("The icon of the file's type in a corner"), Ctl::Toggle(|c| c.thumb_type_icon, |c, v| c.thumb_type_icon = v)),
                row(tr!("Decrease space between items"), tr!("Compact view"), Ctl::Toggle(|c| c.compact_view, |c, v| c.compact_view = v)),
                row(tr!("Show pop-up description for folder and desktop items"), tr!("When you point at one"), Ctl::Toggle(|c| c.item_tips, |c, v| c.item_tips = v)),
                row(tr!("Display file size information in folder tips"), tr!("The size and contents of the folder you point at"), Ctl::Toggle(|c| c.tip_sizes, |c, v| c.tip_sizes = v)),
                row(tr!("Display the full path in the title bar"), "", Ctl::Toggle(|c| c.title_full_path, |c, v| c.title_full_path = v)),
                row(tr!("Show hidden files and folders"), "", Ctl::Toggle(|c| c.show_hidden, |c, v| c.show_hidden = v)),
                row(tr!("Show protected operating system files"), tr!("Together with the hidden files. Windows needs these files to start and run"), Ctl::SysToggle(|| crate::config::get().show_system, |v| {
                    let text = tr!("These files are needed to start and run Windows. Deleting or changing them can make this PC inoperable.\n\nShow them?");
                    if !v || crate::dialogs::confirm(unsafe { GetForegroundWindow() }, tr!("Protected operating system files"), text) {
                        change(|c| c.show_system = v);
                    }
                })),
                row(tr!("Show file name extensions"), "", Ctl::Toggle(|c| c.show_ext, |c, v| c.show_ext = v)),
                row(tr!("Hide empty drives"), tr!("Card readers and disc drives with nothing in them"), Ctl::Toggle(|c| c.hide_empty_drives, |c, v| c.hide_empty_drives = v)),
                row(tr!("Show drive letters"), "", Ctl::Toggle(|c| c.drive_letters, |c, v| c.drive_letters = v)),
                row(tr!("Hide folder merge conflicts"), tr!("Turn off to be asked before a folder is merged with one of the same name"), Ctl::Toggle(|c| c.hide_merge_conflicts, |c, v| c.hide_merge_conflicts = v)),
                row(tr!("Show encrypted or compressed NTFS files in color"), tr!("Compressed in blue, encrypted in green"), Ctl::Toggle(|c| c.color_ntfs, |c, v| c.color_ntfs = v)),
                row(tr!("Restore previous folder windows at logon"), tr!("The folder windows open when you sign out come back"), Ctl::Toggle(|c| c.restore_windows, |c, v| c.restore_windows = v)),
                row(tr!("Show preview handlers in preview pane"), tr!("Previews made by the programs installed on this PC"), Ctl::Toggle(|c| c.preview_handlers, |c, v| c.preview_handlers = v)),
                row(tr!("Show status bar"), "", Ctl::Toggle(|c| c.status_bar, |c, v| c.status_bar = v)),
                row(tr!("Use check boxes to select items"), "", Ctl::Toggle(|c| c.item_checkboxes, |c, v| c.item_checkboxes = v)),
                row(tr!("When typing into list view"), "", Ctl::Choice(&["Select the typed item in the view", "Type into the search box"], |c| c.type_to_search as usize, |c, v| c.type_to_search = v == 1)),
                header(tr!("Navigation pane")),
                row(tr!("Show navigation pane"), tr!("The sidebar"), Ctl::Toggle(|c| c.nav_pane, |c, v| c.nav_pane = v)),
                row(tr!("Always show availability status"), tr!("Whether cloud folders are on this PC or online only"), Ctl::Toggle(|c| c.nav_cloud_status, |c, v| c.nav_cloud_status = v)),
                row(tr!("Expand to open folder"), "", Ctl::Toggle(|c| c.nav_follow, |c, v| c.nav_follow = v)),
                row(tr!("Show all folders"), tr!("A tree with every drive and folder of this PC"), Ctl::Toggle(|c| c.nav_all_folders, |c, v| c.nav_all_folders = v)),
                row(tr!("Show libraries"), "", Ctl::Toggle(|c| c.nav_libraries, |c, v| c.nav_libraries = v)),
                row(tr!("Show Network"), "", Ctl::Toggle(|c| has_place(c, "shell:network"), |c, v| set_place(c, tr!("Network"), "shell:network", v))),
                row(tr!("Show This PC"), "", Ctl::Toggle(|c| has_place(c, "shell:thispc"), |c, v| set_place(c, tr!("This PC"), "shell:thispc", v))),
                header(tr!("Search")),
                row(tr!("Include system directories"), "", Ctl::Toggle(|c| c.search_system, |c, v| c.search_system = v)),
                row(tr!("Include compressed files (ZIP, CAB...)"), tr!("Finds files inside of them"), Ctl::Toggle(|c| c.search_archives, |c, v| c.search_archives = v)),
                row(tr!("Always search file names and contents"), tr!("This might take several minutes. Files that are only online are searched by name"), Ctl::Toggle(|c| c.search_contents, |c, v| c.search_contents = v)),
                header(tr!("Defaults")),
                row(tr!("Restore defaults"), tr!("Every option of this page. Your history and the folders in the sidebar stay"), Ctl::Button(tr!("Restore"), |h| {
                    if crate::dialogs::confirm(h, tr!("Folder Options"), tr!("Set every option of this page back to its default?")) {
                        change(restore);
                    }
                })),
            ],
        },
        Area {
            name: "Screen capture",
            desc: tr!("Snipping tool, recording sound and quality"),
            glyph: '\u{E722}',
            rows: vec![
                header("Rusty Snipping Tool"),
                row(tr!("Start new snips as"), tr!("Picture and Video are where every snip starts, whatever you took last. You can still switch in the capture toolbar"), Ctl::Choice(&["What I used last", "Picture", "Video"], |c| c.snip_start as usize, |c, v| c.snip_start = v.min(2) as u8)),
                row(tr!("Open every screenshot in it"), tr!("Right after you take it, to draw on it. Otherwise its notification opens it"), Ctl::Toggle(|c| c.snip_open, |c, v| c.snip_open = v)),
                row(tr!("Where screenshots open"), tr!("The window that is open asks first when its picture has changes that aren't saved"), Ctl::Choice(&["In a new window", "In the window that is open"], |c| c.snip_reuse as usize, |c, v| c.snip_reuse = v == 1)),
                header(tr!("Screen recording")),
                row(tr!("Record desktop audio by default"), tr!("Sound playing on this PC. You can still switch it in the capture toolbar"), Ctl::Toggle(|c| c.rec_sys_audio, |c, v| c.rec_sys_audio = v)),
                row(tr!("Record microphone by default"), tr!("Your voice. You can still switch it in the capture toolbar"), Ctl::Toggle(|c| c.rec_mic, |c, v| c.rec_mic = v)),
                row(tr!("Video bitrate"), tr!("Higher looks sharper and makes bigger files. Automatic picks by the recorded size"), Ctl::Choice(BITRATE_LABELS, |c| BITRATES.iter().position(|&b| b == c.rec_bitrate_mbps).unwrap_or(0), |c, v| c.rec_bitrate_mbps = BITRATES[v.min(BITRATES.len() - 1)])),
                header(tr!("Shortcuts")),
                row("Win + Shift + S", tr!("Opens the capture toolbar: screenshot or video, area / window / full screen / free form. Click the notification to draw on the result"), Ctl::Info),
            ],
        },
        Area {
            name: "Multitasking",
            desc: tr!("Snapping windows"),
            glyph: '\u{E8A9}',
            rows: vec![
                row(tr!("Snap windows"), tr!("Drag windows to the edges, corners or the layouts bar at the top of the screen"), Ctl::Toggle(|c| c.snap_enabled, |c, v| c.snap_enabled = v)),
                row(tr!("Snap assist"), tr!("After snapping, suggest other windows to fill the rest of the screen"), Ctl::Toggle(|c| c.snap_assist, |c, v| c.snap_assist = v)),
                row(tr!("Use Rusty Explorer for Alt+Tab"), tr!("Show live window previews when switching apps"), Ctl::Toggle(|c| c.alt_tab, |c, v| c.alt_tab = v)),
            ],
        },
        Area {
            name: "Tools",
            desc: tr!("Command Palette, Color Picker, Always on top and their shortcuts"),
            glyph: '\u{E90F}',
            rows: vec![
                header(tr!("Command Palette")),
                row(tr!("Use the Command Palette"), tr!("Type to open apps, windows, files and settings, to calculate or to run a command"), Ctl::Toggle(|c| c.pal_on, |c, v| c.pal_on = v)),
                row(tr!("Shortcut of the Command Palette"), "", Ctl::Keys(|c| &c.pal_key, |c, v| c.pal_key = v)),
                header(tr!("Color Picker")),
                row(tr!("Use the Color Picker"), tr!("Click anywhere on the screen to copy the color that is there"), Ctl::Toggle(|c| c.pick_on, |c, v| c.pick_on = v)),
                row(tr!("Shortcut of the Color Picker"), "", Ctl::Keys(|c| &c.pick_key, |c, v| c.pick_key = v)),
                row(tr!("Format to copy"), tr!("What goes to the clipboard when you pick a color"), Ctl::Choice(&crate::colorpick::NAMES, |c| crate::colorpick::IDS.iter().position(|x| *x == c.pick_format).unwrap_or(0), |c, v| c.pick_format = crate::colorpick::IDS[v.min(15)].into())),
                row(tr!("Color formats"), tr!("The ones the window of a picked color shows"), Ctl::Button(tr!("Choose"), ask_formats)),
                row(tr!("Show the name of the color"), tr!("Beside the mouse, while you pick"), Ctl::Toggle(|c| c.pick_name, |c, v| c.pick_name = v)),
                header(tr!("Voice typing")),
                row(tr!("Speech language for voice typing"), tr!("Use the keyboard language or choose an installed speech language"), Ctl::DictateLanguage),
                header(tr!("Always on top")),
                row(tr!("Use Always on top"), tr!("Keeps the window you are using over the others until you press the shortcut again"), Ctl::Toggle(|c| c.top_on, |c, v| c.top_on = v)),
                row(tr!("Shortcut of Always on top"), "", Ctl::Keys(|c| &c.top_key, |c, v| c.top_key = v)),
                header(tr!("Clipboard history")),
                row(tr!("Use our window for the clipboard history"), tr!("Win+V shows what was copied, with a search, pictures and paste as plain text. Rusty Shell has its own."), Ctl::Toggle(|c| c.clip_history, |c, v| c.clip_history = v)),
                row(tr!("Also in games"), tr!("The shortcut works while a game or another program fills the screen"), Ctl::Toggle(|c| c.top_games, |c, v| c.top_games = v)),
                row(tr!("Border around the window"), "", Ctl::Toggle(|c| c.top_border, |c, v| c.top_border = v)),
                row(tr!("Color of the border"), "", Ctl::Choice(&["Accent color", "Red", "Orange", "Green", "Blue", "Purple"], |c| TOP_COLORS.iter().position(|x| *x == c.top_color).unwrap_or(0), |c, v| c.top_color = TOP_COLORS[v.min(5)].into())),
                row(tr!("Opacity of the border"), "", Ctl::Choice(&["100%", "80%", "60%", "40%", "20%"], |c| TOP_OPACITY.iter().position(|x| *x <= c.top_opacity).unwrap_or(4), |c, v| c.top_opacity = TOP_OPACITY[v.min(4)])),
                row(tr!("Thickness of the border"), "", Ctl::Choice(&["2 px", "4 px", "6 px", "8 px", "12 px", "16 px"], |c| TOP_WIDTHS.iter().rposition(|x| *x <= c.top_width).unwrap_or(0), |c, v| c.top_width = TOP_WIDTHS[v.min(5)])),
                row(tr!("Round corners"), "", Ctl::Toggle(|c| c.top_round, |c, v| c.top_round = v)),
                row(tr!("Play a sound"), tr!("When a window is pinned or let go"), Ctl::Toggle(|c| c.top_sound, |c, v| c.top_sound = v)),
                row(tr!("Excluded apps"), tr!("Their windows are never pinned"), Ctl::Button(tr!("Choose"), ask_excluded)),
                header(tr!("Calendar")),
                row(tr!("Shortcut of the calendar"), tr!("Shows it, as a click on the clock does"), Ctl::Keys(|c| &c.cal_key, |c, v| c.cal_key = v)),
            ],
        },
        Area {
            name: "Office shortcuts",
            desc: tr!("What the Office key opens, alone and with a letter"),
            glyph: '\u{E765}',
            rows: vec![
                row(tr!("Use the Office shortcuts"), tr!("Ctrl, Alt, Shift and Win together are the Office key of some keyboards. Turn it off to leave them to other programs"), Ctl::Toggle(|c| c.office_keys, |c, v| c.office_keys = v)),
                header(tr!("What they open")),
                row(tr!("Automatic"), tr!("Microsoft's app if it is installed, otherwise one that does the same, as LibreOffice, and otherwise its page in the browser"), Ctl::Info),
                row(crate::officekeys::ALL[0].name, "", Ctl::Office(0)),
                row(crate::officekeys::ALL[1].name, "", Ctl::Office(1)),
                row(crate::officekeys::ALL[2].name, "", Ctl::Office(2)),
                row(crate::officekeys::ALL[3].name, "", Ctl::Office(3)),
                row(crate::officekeys::ALL[4].name, "", Ctl::Office(4)),
                row(crate::officekeys::ALL[5].name, "", Ctl::Office(5)),
                row(crate::officekeys::ALL[6].name, "", Ctl::Office(6)),
                row(crate::officekeys::ALL[7].name, "", Ctl::Office(7)),
                row(crate::officekeys::ALL[8].name, "", Ctl::Office(8)),
                row(crate::officekeys::ALL[9].name, "", Ctl::Office(9)),
            ],
        },
        Area {
            name: PLUGINS,
            desc: tr!("Cloud drives, calendars and other additions"),
            glyph: '\u{EA86}',
            rows: vec![
                header(tr!("More")),
                row(tr!("Safe mode"), tr!("On after repeated crashes: plugins that run inside Rusty Explorer (DLLs) stay off"), Ctl::Toggle(|c| c.plugins_safe_mode, |c, v| c.plugins_safe_mode = v)),
                row(tr!("Plugin developers"), tr!("How to write a plugin, in any language"), Ctl::Button(tr!("Read"), |h| {
                    shell_exec(h, "https://github.com/joaquincabrerasimoes/RustifyMyWindows/blob/main/docs/plugins.md", "", None, None);
                })),
            ],
        },
        Area { name: STORE, desc: tr!("Our apps and plugins, and the plugins of the GitHub repositories you add"), glyph: '\u{E719}', rows: vec![] },
        Area {
            name: "General",
            desc: tr!("Default file manager, dialogs and shell, right-click menu, log files"),
            glyph: '\u{E713}',
            rows: vec![
                header(tr!("Windows integration")),
                row(tr!("Open folders with Rusty Explorer"), tr!("Make Rusty Explorer the default file manager for folders and drives"), Ctl::SysToggle(is_folder_handler, |v| {
                    set_folder_handler(v);
                })),
                row(tr!("Show in folder with Rusty Explorer"), tr!("When Rusty Explorer is the shell, select files in its folder windows when other apps choose Show in folder."), Ctl::Toggle(|c| c.show_folder, |c, v| c.show_folder = v)),
                row(tr!("Open and Save As dialogs"), tr!("Apps show Rusty Explorer when you open or save a file (apps running as administrator keep the Windows dialog)"), Ctl::SysToggle(crate::filedialog::is_enabled, |v| {
                    crate::filedialog::set_enabled(v);
                })),
                row(tr!("Use Rusty Explorer as my shell"), tr!("Start Rusty Explorer instead of explorer.exe when you sign in"), Ctl::SysToggle(is_installed_shell, |v| {
                    install_shell(v);
                })),
                row(
                    tr!("Use Rusty Shell (experimental)"),
                    if crate::apphost::installed().is_some() {
                        tr!("Windows' own apps, Alt+Tab, Win+Tab, desktops and Win+V through our own program instead of Microsoft's. A change waits until you sign in again")
                    } else {
                        tr!("It isn't installed: it is an optional part, in the installer of Rustify My Windows")
                    },
                    Ctl::SysToggle(|| crate::apphost::installed().is_some() && crate::config::get().own_shell, |v| crate::config::update(|c| c.own_shell = v)),
                ),
                header(tr!("Default apps")),
                row(tr!("Ask when there is a new app for a file"), tr!("When you open a file that has a default app, and another app for its type was installed since. Files without a default app always ask"), Ctl::Toggle(|c| c.openwith_new, |c, v| c.openwith_new = v)),
                row(tr!("Open Rusty Calculator for Windows' Calculator"), tr!("Its entry in Start, its pins and \"calc\" open ours, and so does the keyboard's calculator key"), Ctl::Toggle(|c| c.our_calc, |c, v| c.our_calc = v)),
                row(tr!("Open Rusty Notepad for Windows' Notepad"), tr!("Its entry in Start, its pins and \"notepad\" open ours"), Ctl::Toggle(|c| c.our_notepad, |c, v| c.our_notepad = v)),
                row(tr!("Open Rusty Snipping Tool for Windows' Snipping Tool"), tr!("Its entry in Start, its pins and \"snippingtool\" open ours"), Ctl::Toggle(|c| c.our_snip, |c, v| c.our_snip = v)),
                header(tr!("Shell")),
                row(tr!("Context menu"), tr!("Choose the commands in the right-click menu of files, folders and the desktop"), Ctl::Button(tr!("Customize"), |h| crate::ctxedit::open_editor(h))),
                header(tr!("Maintenance")),
                row(tr!("Settings folder"), "config.ini and the Rusty Explorer data", Ctl::Button(tr!("Open"), |_| {
                    crate::fm::open_window(crate::vfs::Loc::Local(crate::config::config_dir()), None);
                })),
                header(tr!("Diagnostics")),
                row(tr!("Log detail"), tr!("How much Rusty Explorer writes to its log files. Detailed is best for reporting problems"), Ctl::Choice(&crate::logging::LEVEL_NAMES, |c| c.log_level.min(4) as usize, |c, v| c.log_level = v.min(4) as u8)),
                row(tr!("Log files"), tr!("One file per process, with crash and hang reports. Send these when reporting a problem"), Ctl::Button(tr!("Open"), |_| {
                    let d = crate::logging::dir();
                    let _ = std::fs::create_dir_all(&d);
                    crate::fm::open_window(crate::vfs::Loc::Local(d), None);
                })),
                row(tr!("Restart Rusty Explorer"), tr!("Reloads the taskbar, desktop and tray"), Ctl::Button(tr!("Restart"), |_| {
                    crate::app::ask_main(crate::app::Ask::Restart)
                })),
            ],
        },
        Area {
            name: "About",
            desc: tr!("Version"),
            glyph: '\u{E946}',
            rows: vec![row("Rusty Explorer", concat!("Version ", env!("CARGO_PKG_VERSION"), ". A replacement for explorer.exe written in Rust, with no external crates"), Ctl::Info)],
        },
    ]
}

impl Cp {
    /// The list of pages.
    pub(super) fn draw_own_home(&self, p: &mut Pen) {
        p.title(tr!("Rustify My Windows"));
        let mut from = 0;
        for (title, to) in groups() {
            if !title.is_empty() {
                p.section(title);
            }
            p.page_grid(areas().iter().enumerate().take(to).skip(from).map(|(i, a)| (a.glyph, crate::i18n::tr(a.name).to_string(), a.desc.to_string(), Hot::Nav(Page::Own(i)))).collect());
            from = to;
        }
        p.section(tr!("Look of this window"));
        p.page_grid(super::LOOKS.iter().enumerate().map(|(i, l)| (if p.look == i as u8 { '\u{E73E}' } else { '\u{E790}' }, l.0.to_string(), l.1.to_string(), Hot::Look(i as u8))).collect());
    }

    pub(super) fn draw_own(&self, p: &mut Pen, area: usize) {
        let Some(a) = areas().get(area) else { return };
        p.title(a.name);
        if let Some(id) = apps::of(a.name).and_then(apps::guide_id) {
            if let Some(url) = super::guide::official(id) {
                let r = crate::gfx::rcw(p.x, p.y, p.w, p.s(204));
                p.y = r.bottom + p.s(8);
                if r.bottom >= p.clip.top && r.top <= p.clip.bottom {
                    p.card(&r, false);
                    let image = crate::gfx::rcw(r.left + p.s(12), r.top + p.s(12), p.s(320), p.s(180));
                    if !super::guide::draw_thumb(p.dc, id, image) { p.plate(a.glyph, &image); }
                    crate::gfx::text(p.dc, a.desc, &crate::gfx::rc(r.left + p.s(344), image.top, r.right - p.s(12), image.bottom), p.t.dim, p.f.ui, DT_WORDBREAK | DT_EDITCONTROL);
                    let learn = crate::gfx::rcw(r.left + p.s(344), r.bottom - p.s(44), p.s(240), p.s(30));
                    p.button(&learn, &tf!("Learn more about {0}", a.name), &Hot::Plug(super::plugins::Plug::Learn(url.clone())), p.f.ui);
                    p.hots.push((image, Hot::Plug(super::plugins::Plug::Learn(url))));
                }
            }
        }
        if a.name == PLUGINS {
            self.draw_plugins(p);
        }
        match a.name {
            ICONS => self.draw_app_icons(p),
            STORE => self.draw_store(p),
            updates::UPDATES => self.draw_updates(p),
            updates::CHANGELOG => self.draw_changelog(p),
            updates::REPORT => self.draw_report(p),
            _ => {}
        }
        let app = apps::of(a.name);
        let there = app.is_none_or(|a| a.exe().is_some());
        if let Some(x) = app {
            if there {
                p.links_flow(&[(tf!("Open {0}", x.name), Hot::OpenApp(x.name)), (tr!("Report a bug").to_string(), Hot::Upd(updates::Upd::Report(x.name.into())))], p.f.ui);
            } else {
                p.para(&tf!("{0} isn't installed.", x.name), p.t.dim);
                p.links_flow(&[(tr!("Install it from Updates").to_string(), Hot::Nav(page(updates::UPDATES)))], p.f.ui);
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
                Ctl::Choice(opts, get, _) => Shape::Combo(crate::i18n::tr(opts.get(get(&cfg)).copied().unwrap_or("")).into()),
                Ctl::DictateLanguage => Shape::Combo(crate::dictate::language_label(&cfg.dictate_lang)),
                Ctl::Button(label, _) => Shape::Button(label.into()),
                Ctl::AppToggle(x, key, default) => Shape::Switch(x.on(key, default)),
                // (a value that isn't in the list, as a converter of the calculator, is shown as it is)
                Ctl::AppChoice(x, key, texts, values, default) => match x.get(key) {
                    v if v.is_empty() => Shape::Combo(crate::i18n::tr(texts[default]).into()),
                    v => Shape::Combo(values.iter().position(|x| *x == v).map_or(v, |i| crate::i18n::tr(texts[i]).into())),
                },
                Ctl::Language => {
                    let now = crate::i18n::chosen();
                    Shape::Combo(crate::i18n::LANGUAGES.iter().find(|l| l.0 == now).map_or_else(|| if now.is_empty() { tr!("The language of Windows").into() } else { now.clone() }, |l| l.1.into()))
                }
                Ctl::Keys(get, _) => Shape::Button(get(&cfg).replace('+', " + ")),
                Ctl::Office(n) => Shape::Combo(crate::officekeys::label(&cfg, n)),
                Ctl::Info => Shape::None,
            };
            let keys = if let Ctl::Office(n) = r.ctl { crate::officekeys::keys(n) } else { String::new() };
            p.set_row(r.title, if keys.is_empty() { r.desc } else { &keys }, 0, shape, there, &|_: Op| Hot::Own(area, i), None);
        }
    }

    /// The menu of a choice, under its control. None when it stays as it was.
    fn choose_at(&self, hot: &Hot, texts: &[&'static str], cur: Option<usize>) -> Option<usize> {
        let at = self.hots.iter().find(|(_, h)| h == hot).map(|x| x.0).unwrap_or_default();
        let mut pt = POINT { x: at.left, y: at.bottom };
        unsafe { ClientToScreen(self.hwnd, &mut pt) };
        let list: Vec<String> = texts.iter().map(|o| crate::i18n::tr(o).to_string()).collect();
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
            Ctl::DictateLanguage => {
                let at = self.hots.iter().find(|(_, h)| *h == Hot::Own(area, i)).map(|x| x.0).unwrap_or_default();
                let mut pt = POINT { x: at.left, y: at.bottom };
                unsafe { ClientToScreen(self.hwnd, &mut pt) };
                let hwnd = self.hwnd;
                std::thread::spawn(move || { post_box(hwnd, super::WM_DICTATE_LANG, 0, (pt, crate::dictate::language_options())); });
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
            Ctl::Language => {
                let now = crate::i18n::chosen();
                let texts: Vec<&'static str> = std::iter::once("The language of Windows").chain(crate::i18n::LANGUAGES.iter().map(|l| l.1)).collect();
                let cur = if now.is_empty() { Some(0) } else { crate::i18n::LANGUAGES.iter().position(|l| l.0 == now).map(|i| i + 1) };
                if let Some(i) = self.choose_at(&Hot::Own(area, i), &texts, cur) {
                    set_language(i.checked_sub(1).map_or("", |i| crate::i18n::LANGUAGES[i].0));
                }
            }
            Ctl::Keys(get, set) => {
                if let Some(keys) = ask_keys(self.hwnd, r.title, get(&crate::config::snapshot())) {
                    change(move |c| set(c, keys));
                }
            }
            Ctl::Office(n) => {
                let at = self.hots.iter().find(|(_, h)| *h == Hot::Own(area, i)).map(|x| x.0).unwrap_or_default();
                let mut pt = POINT { x: at.left, y: at.bottom };
                unsafe { ClientToScreen(self.hwnd, &mut pt) };
                let hwnd = self.hwnd;
                // (only the shell has the list of apps at hand)
                std::thread::spawn(move || {
                    com_init();
                    post_box(hwnd, super::WM_OFFICE_APPS, 0, (pt, n, crate::startmenu::installed()));
                });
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

impl Cp {
    /// The menu of a shortcut of the Office key.
    pub(super) fn office_choices(&self, pt: POINT, n: usize, mut apps: Vec<crate::startmenu::App>) {
        use crate::dialogs::Field;
        let cfg = crate::config::snapshot();
        let now = crate::officekeys::chosen(&cfg, n).map(|x| (x.0.to_string(), x.1.to_string()));
        // what it can be at once, then the ones that ask
        let mut what: Vec<Option<(String, String)>> = vec![None];
        what.extend(crate::officekeys::others(n, &apps).iter().map(|a| Some((a.name.clone(), a.parsing.clone()))));
        if let Some(x) = now.clone().filter(|x| x.1 != crate::officekeys::NOTHING && !what.contains(&Some(x.clone()))) {
            what.push(Some(x));
        }
        what.push(Some((String::new(), crate::officekeys::NOTHING.into())));
        let mut labels: Vec<String> = what.iter().map(|w| match w {
            None => tr!("Automatic").to_string(),
            Some((_, t)) if t == crate::officekeys::NOTHING => tr!("Nothing").to_string(),
            Some((name, _)) => name.clone(),
        }).collect();
        let cur = what.iter().position(|w| w.as_ref().map(|x| &x.1) == now.as_ref().map(|x| &x.1));
        labels.extend([tr!("Choose an installed app...").to_string(), tr!("Choose a program file...").to_string(), tr!("Type a web address...").to_string()]);
        let Some(v) = native::choose(self.hwnd, pt.x, pt.y, &labels, cur) else { return };
        let title = crate::officekeys::ALL[n].name;
        let new = match v.checked_sub(what.len()) {
            None => what.swap_remove(v),
            Some(0) => {
                apps.sort_by_key(|a| a.name.to_lowercase());
                let at = now.and_then(|x| apps.iter().position(|a| a.parsing == x.1)).unwrap_or(0);
                let fields = vec![Field::choice(tr!("App"), apps.iter().map(|a| a.name.clone()).collect(), at)];
                let Some(v) = crate::dialogs::form(self.hwnd, title, "", fields, tr!("Save")) else { return };
                let Some(a) = apps.get(v[0].index()) else { return };
                Some((a.name.clone(), a.parsing.clone()))
            }
            Some(1) => {
                let Some(f) = native::personalization::pick_files(self.hwnd, title, Some((tr!("Programs"), "*.exe;*.lnk")), false).pop() else { return };
                Some((split_ext(file_name(&f)).0.to_string(), f))
            }
            Some(_) => {
                let before = now.map(|x| x.1).filter(|t| t.starts_with("http")).unwrap_or_default();
                let Some(v) = crate::dialogs::form(self.hwnd, title, "", vec![Field::text(tr!("Address"), &before)], tr!("Save")) else { return };
                let t = v[0].text().trim().to_string();
                if t.is_empty() {
                    return;
                }
                let url = if t.contains("://") { t } else { format!("https://{t}") };
                if !url.starts_with("https://") && !url.starts_with("http://") {
                    return crate::dialogs::error(self.hwnd, tr!("That isn't a web address."));
                }
                Some((url.split("://").nth(1).unwrap_or(&url).trim_end_matches('/').to_string(), url))
            }
        };
        crate::officekeys::choose(n, new);
        invalidate(self.hwnd);
    }
    pub(super) fn dictate_choices(&self, pt: POINT, options: Vec<(String, String)>) {
        let selected = crate::config::snapshot().dictate_lang;
        let cur = options.iter().position(|(tag, _)| tag.eq_ignore_ascii_case(&selected));
        let labels: Vec<String> = options.iter().map(|(_, name)| name.clone()).collect();
        if let Some(v) = native::choose(self.hwnd, pt.x, pt.y, &labels, cur) {
            let value = options[v].0.clone();
            change(move |c| c.dictate_lang = value);
            invalidate(self.hwnd);
        }
    }
}
