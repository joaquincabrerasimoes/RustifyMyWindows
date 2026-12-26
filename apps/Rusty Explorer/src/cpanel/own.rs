//! Rusty Explorer's own settings, as a section of the Control Panel: a page per area with
//! switches, choices and buttons. Every change is applied immediately (config::update persists it
//! and every window, also the ones of other Rusty Explorer processes, reads it again).
use super::catalog::Page;
use super::pages::{Ctl as Shape, Op};
use super::{native, Cp, Hot, Pen};
use crate::config::Config;
use crate::gfx;
use crate::settings::{change, install_shell, is_folder_handler, is_installed_shell, set_folder_handler};
use crate::sys::*;
use crate::util::*;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
enum Ctl {
    /// Group heading inside a page.
    Header,
    Toggle(fn(&Config) -> bool, fn(&mut Config, bool)),
    Choice(&'static [&'static str], fn(&Config) -> usize, fn(&mut Config, usize)),
    /// A Windows integration switch that is not stored in config.ini.
    SysToggle(fn() -> bool, fn(bool)),
    Button(&'static str, fn(HWND)),
    /// Text only.
    Info,
}

#[derive(Clone, Copy)]
struct Row {
    title: &'static str,
    desc: &'static str,
    ctl: Ctl,
}

pub struct Area {
    pub name: &'static str,
    pub desc: &'static str,
    pub glyph: char,
    rows: Vec<Row>,
}

const fn row(title: &'static str, desc: &'static str, ctl: Ctl) -> Row {
    Row { title, desc, ctl }
}
const fn header(title: &'static str) -> Row {
    Row { title, desc: "", ctl: Ctl::Header }
}

pub fn areas() -> &'static [Area] {
    static A: OnceLock<Vec<Area>> = OnceLock::new();
    A.get_or_init(make)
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
        if hit(&format!("{} rusty explorer settings", a.name)) {
            out.push((a.name, "", i));
        }
        for r in a.rows.iter().filter(|r| !matches!(r.ctl, Ctl::Header) && r.title != a.name) {
            if hit(&format!("{} {} {}", r.title, r.desc, a.name)) {
                out.push((r.title, a.name, i));
            }
        }
    }
    out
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
                row("Show desktop icons", "Icons from your Desktop folders, This PC and Recycle Bin", Ctl::Toggle(|c| c.desktop_icons, |c, v| c.desktop_icons = v)),
                row("Auto arrange desktop icons", "Keep icons in columns from the top left, sorted by name. Turn off to drag them anywhere", Ctl::Toggle(|c| c.desktop_auto_arrange, |c, v| c.desktop_auto_arrange = v)),
                row("Align desktop icons to grid", "Icons you drag snap to an even grid", Ctl::Toggle(|c| c.desktop_grid, |c, v| c.desktop_grid = v)),
            ],
        },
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
            desc: "Views, hidden files, thumbnails, transfers",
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
                row("Show details of transfers", "The speed graph, the folders and the time left; the same as More details in the Transfers window", Ctl::Toggle(|c| c.transfer_details, |c, v| c.transfer_details = v)),
                row("Parallel transfer threads", "More threads copy many small files faster; spinning disks always use one", Ctl::Choice(&["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16"], |c| (c.transfer_threads.clamp(1, 16) - 1) as usize, |c, v| c.transfer_threads = v as u32 + 1)),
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
            name: "Plugins",
            desc: "Cloud drives, calendars and other additions",
            glyph: '\u{EA86}',
            rows: vec![
                header("Plugins"),
                row("Manage plugins", "Turn plugins on or off, set them up, and get new ones (cloud drives, calendars...)", Ctl::Button("Open", |_| crate::app::ask_main(crate::app::Ask::Plugins))),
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
                row("Rusty Calculator is my calculator", "Comes first in Start, and opens with \"calc\" and the keyboard's calculator key", Ctl::Toggle(|c| c.default_calc, |c, v| c.default_calc = v)),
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
        p.title("Rusty Explorer");
        for (i, a) in areas().iter().enumerate() {
            p.page_card(a.glyph, a.name, a.desc, Hot::Nav(Page::Own(i)));
        }
    }

    pub(super) fn draw_own(&self, p: &mut Pen, area: usize) {
        let Some(a) = areas().get(area) else { return };
        p.title(a.name);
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
                Ctl::Info => Shape::None,
            };
            p.set_row(r.title, r.desc, 0, shape, true, &|_: Op| Hot::Own(area, i), None);
        }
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
                let at = self.hots.iter().find(|(_, h)| *h == Hot::Own(area, i)).map(|x| x.0).unwrap_or_default();
                let mut pt = POINT { x: at.left, y: at.bottom };
                unsafe { ClientToScreen(self.hwnd, &mut pt) };
                let cur = get(&crate::config::snapshot());
                let list: Vec<String> = opts.iter().map(|o| o.to_string()).collect();
                if let Some(v) = native::choose(self.hwnd, pt.x, pt.y, &list, Some(cur)).filter(|v| *v != cur) {
                    change(move |c| set(c, v));
                }
            }
            Ctl::Button(_, f) => f(self.hwnd),
            Ctl::Header | Ctl::Info => {}
        }
        invalidate(self.hwnd);
    }
}

impl Pen<'_> {
    /// A card that opens a page: its glyph, name and what is there.
    pub(super) fn page_card(&mut self, glyph: char, title: &str, desc: &str, hot: Hot) {
        let h = self.s(if desc.is_empty() { 50 } else { 62 });
        let r = gfx::rcw(self.x, self.y, self.w, h);
        self.card(&r, self.hover.as_ref() == Some(&hot));
        gfx::glyph(self.dc, self.f.icon, glyph, &gfx::rcw(r.left + self.s(8), r.top, self.s(40), h), self.t.text);
        let (x, right) = (r.left + self.s(56), r.right - self.s(44));
        if desc.is_empty() {
            gfx::label(self.dc, title, &gfx::rc(x, r.top, right, r.bottom), self.t.text, self.f.ui);
        } else {
            gfx::label(self.dc, title, &gfx::rc(x, r.top + self.s(10), right, r.top + self.s(32)), self.t.text, self.f.ui);
            gfx::label(self.dc, desc, &gfx::rc(x, r.top + self.s(32), right, r.bottom - self.s(8)), self.t.dim, self.f.small);
        }
        gfx::glyph(self.dc, self.f.icon_sm, gfx::g::CHEVRON_RIGHT, &gfx::rcw(r.right - self.s(40), r.top, self.s(32), h), self.t.dim);
        self.hots.push((r, hot));
        self.y += h + self.s(4);
    }
}
