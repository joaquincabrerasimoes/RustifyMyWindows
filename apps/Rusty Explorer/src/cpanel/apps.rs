//! The pages of our other apps in the Rustify My Windows section: their settings.ini, edited from here. Each
//! app has a registered message (`RustifyMyWindows.<App>`) that makes its open windows read it again.
use super::own::{header, row, Area, Ctl};
use crate::sys::*;
use crate::util::*;
use std::sync::Mutex;
use std::time::Instant;

pub struct App {
    pub name: &'static str,
    /// Its folder in %APPDATA%.
    dir: &'static str,
    /// The end of its message's name.
    message: &'static str,
}
static TASK_MANAGER: App = App { name: "Rusty Task Manager", dir: "RustyTaskManager", message: "TaskManager" };
static NOTEPAD: App = App { name: "Rusty Notepad", dir: "RustyNotepad", message: "Notepad" };
static PAINT: App = App { name: "Rusty Paint", dir: "RustyPaint", message: "Paint" };
static PHOTOS: App = App { name: "Rusty Photos", dir: "RustyPhotos", message: "Photos" };
static CAMERA: App = App { name: "Rusty Camera", dir: "RustyCamera", message: "Camera" };
static CALCULATOR: App = App { name: "Rusty Calculator", dir: "RustyCalculator", message: "Calculator" };
static APPS: [&App; 6] = [&TASK_MANAGER, &NOTEPAD, &PAINT, &PHOTOS, &CAMERA, &CALCULATOR];

pub fn all() -> impl Iterator<Item = &'static App> {
    APPS.iter().copied()
}
/// The app a page is of.
pub fn of(area: &str) -> Option<&'static App> {
    APPS.iter().copied().find(|a| a.name == area)
}
pub(super) fn guide_id(app: &App) -> Option<&'static str> {
    match app.name {
        "Rusty Task Manager" => Some("rusty-taskmanager"), "Rusty Notepad" => Some("rusty-notepad"),
        "Rusty Paint" => Some("rusty-paint"), "Rusty Photos" => Some("rusty-photos"),
        "Rusty Camera" => Some("rusty-camera"), "Rusty Calculator" => Some("rusty-calculator"), _ => None,
    }
}

/// Everything an app keeps for this user, besides what Rusty Explorer does for it: its folders.
pub(super) fn data_folders(id: &str) -> Vec<String> {
    let dir = match id {
        "rusty-shell" => "RustyShell",
        _ => match APPS.iter().find(|a| guide_id(a) == Some(id)) {
            Some(a) => a.dir,
            None => return vec![],
        },
    };
    // (a variable that isn't there stays as it is: then it isn't a folder)
    ["%APPDATA%", "%LOCALAPPDATA%"].iter().map(|v| expand_env(&format!(r"{v}\{dir}"))).filter(|d| !d.contains('%') && is_dir(d)).collect()
}

/// The file read last: a page asks for every row while it is drawn.
static READ: Mutex<Option<(&'static str, Instant, String)>> = Mutex::new(None);

impl App {
    pub fn exe(&self) -> Option<String> {
        crate::appicons::APPS.iter().position(|a| a.name == self.name).and_then(crate::appicons::exe_of)
    }
    fn file(&self) -> String {
        expand_env(&format!(r"%APPDATA%\{}\settings.ini", self.dir))
    }
    /// What it wrote when it crashed; if it never did, how far its last run got (Rusty Task Manager).
    pub fn crash_log(&self) -> Option<String> {
        ["crash.log", "last-run.log"].iter().map(|f| expand_env(&format!(r"%APPDATA%\{}\{f}", self.dir))).find(|f| path_exists(f))
    }
    /// A value, "" when it was never set.
    pub fn get(&self, key: &str) -> String {
        let mut r = READ.lock().unwrap_or_else(|e| e.into_inner());
        if !r.as_ref().is_some_and(|r| r.0 == self.dir && r.1.elapsed().as_millis() < 500) {
            *r = Some((self.dir, Instant::now(), std::fs::read_to_string(self.file()).unwrap_or_default()));
        }
        let text = r.as_ref().map_or("", |r| r.2.as_str());
        text.lines().filter_map(|l| l.split_once('=')).find(|l| l.0.trim() == key).map(|l| l.1.trim().to_string()).unwrap_or_default()
    }
    pub fn on(&self, key: &str, default: bool) -> bool {
        match self.get(key).as_str() {
            "" => default,
            v => v == "1" || v == "true",
        }
    }
    /// Write a value; the rest of the file stays.
    pub fn set(&self, key: &str, value: &str) {
        let path = self.file();
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let mut s: String = old.lines().filter(|l| l.split_once('=').is_none_or(|k| k.0.trim() != key)).map(|l| format!("{l}\n")).collect();
        s += &format!("{key}={value}\n");
        if let Some(d) = parent_path(&path) {
            let _ = std::fs::create_dir_all(d);
        }
        if let Err(e) = std::fs::write(&path, s) {
            crate::dialogs::error(unsafe { GetForegroundWindow() }, &tf!("The settings of {0} couldn't be saved.\n{1}", self.name, e));
        }
        *READ.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.changed();
    }
    /// Its open windows read their settings, and the language, again.
    pub fn changed(&self) {
        unsafe { PostMessageW(HWND_BROADCAST, RegisterWindowMessageW(wz(&format!("RustifyMyWindows.{}", self.message)).as_ptr()), 0, 0) };
    }
}

/// Which apps draw with the graphics card (`gpu` in the settings of each one, shared/gpu.rs). The installer and
/// Rusty Notepad aren't here: the text of a notepad is a control of Windows, which draws itself.
pub(super) fn graphics() -> Area {
    const DESC: &str = "Takes effect the next time you open it";
    Area {
        name: tr!("Graphics (experimental)"),
        desc: tr!("Which apps draw their windows with the graphics card"),
        glyph: '\u{E950}',
        rows: vec![
            row(tr!("Draw with the graphics card"), tr!("Windows are drawn by the GPU with Direct2D instead of the processor. It is new: if something looks wrong, turn that app off and restart it. An app that can't use the graphics card goes on without it"), Ctl::Info),
            header("Rusty Explorer"),
            row("Rusty Explorer", tr!("Taskbar, Start, desktop, file manager, panels and Control Panel. Takes effect when Rusty Explorer restarts; after a crash it starts without the graphics card"), Ctl::Toggle(|c| c.gpu, |c, v| c.gpu = v)),
            row(tr!("Restart Rusty Explorer"), tr!("The taskbar goes for a moment, and its windows close and open again"), Ctl::Button(tr!("Restart"), |_| crate::app::ask_main(crate::app::Ask::Restart))),
            header(tr!("Other apps")),
            row(TASK_MANAGER.name, DESC, Ctl::AppToggle(&TASK_MANAGER, "gpu", false)),
            row(PAINT.name, DESC, Ctl::AppToggle(&PAINT, "gpu", false)),
            row(PHOTOS.name, DESC, Ctl::AppToggle(&PHOTOS, "gpu", false)),
            row(CAMERA.name, DESC, Ctl::AppToggle(&CAMERA, "gpu", false)),
            row(CALCULATOR.name, DESC, Ctl::AppToggle(&CALCULATOR, "gpu", false)),
        ],
    }
}

pub(super) fn areas() -> Vec<Area> {
    vec![
        Area {
            name: TASK_MANAGER.name,
            desc: tr!("Look, update speed, start page"),
            glyph: '\u{E9D9}',
            rows: vec![
                header(tr!("Appearance")),
                row(tr!("Theme"), tr!("Colors of the whole window"), Ctl::AppChoice(&TASK_MANAGER, "theme", &["Follow Windows", "Dark", "Light", "Classic", "Midnight", "High contrast"], &["system", "dark", "light", "classic", "midnight", "contrast"], 0)),
                row(tr!("Navigation"), tr!("A sidebar as in Windows 11, or the classic tabs"), Ctl::AppChoice(&TASK_MANAGER, "nav", &["Sidebar", "Tabs"], &["sidebar", "tabs"], 0)),
                row(tr!("Title bar"), tr!("With the search box, or the standard one of Windows"), Ctl::AppChoice(&TASK_MANAGER, "title", &["Modern", "Standard"], &["modern", "standard"], 0)),
                row(tr!("Graphs"), tr!("Filled, the green grid of Windows 7, or plain lines"), Ctl::AppChoice(&TASK_MANAGER, "graph", &["Modern", "Classic", "Line"], &["modern", "classic", "line"], 0)),
                row(tr!("Row density"), tr!("Height of the rows of lists"), Ctl::AppChoice(&TASK_MANAGER, "density", &["Compact", "Normal", "Comfortable"], &["compact", "normal", "comfortable"], 1)),
                row(tr!("Heat map colors"), tr!("Shade the columns by how much is used"), Ctl::AppToggle(&TASK_MANAGER, "heatmap", true)),
                row(tr!("Smooth graphs"), tr!("Soft edges and round corners"), Ctl::AppToggle(&TASK_MANAGER, "smooth_graphs", true)),
                row(tr!("Menu bar"), tr!("File, Options, View and Help"), Ctl::AppToggle(&TASK_MANAGER, "menu_bar", false)),
                row(tr!("Status bar"), tr!("Processes, CPU and memory at the bottom"), Ctl::AppToggle(&TASK_MANAGER, "status_bar", false)),
                header(tr!("Behavior")),
                row(tr!("Start page"), "", Ctl::AppChoice(&TASK_MANAGER, "start_page", &["Processes", "Performance", "GPU", "Virtualization", "Startup apps", "Details", "Services", "Resource Monitor"], &["processes", "performance", "gpu", "virtualization", "startup", "details", "services", "resmon"], 0)),
                row(tr!("Update speed"), tr!("How often the numbers change"), Ctl::AppChoice(&TASK_MANAGER, "interval_ms", &["High", "Normal", "Low", "Paused"], &["500", "1000", "4000", "0"], 1)),
                row(tr!("Group processes"), tr!("By type as in Task Manager, by the program that started them, or not at all"), Ctl::AppChoice(&TASK_MANAGER, "grouping", &["By type", "Tree", "Flat list"], &["type", "tree", "flat"], 0)),
                row(tr!("Always on top"), "", Ctl::AppToggle(&TASK_MANAGER, "always_on_top", false)),
                row(tr!("Minimize on use"), tr!("After switching to an app or ending it"), Ctl::AppToggle(&TASK_MANAGER, "minimize_on_use", false)),
                row(tr!("A CPU graph for each logical processor"), "", Ctl::AppToggle(&TASK_MANAGER, "cpu_per_core", true)),
                row(tr!("Show kernel times"), tr!("A second, darker line in the CPU graphs"), Ctl::AppToggle(&TASK_MANAGER, "show_kernel", false)),
                header(tr!("What it measures")),
                row(tr!("Network and disk use of each process"), tr!("With a kernel trace, while it runs as administrator"), Ctl::AppToggle(&TASK_MANAGER, "etw", true)),
                row(tr!("GPU use"), tr!("Of each engine and each process"), Ctl::AppToggle(&TASK_MANAGER, "collect_gpu", true)),
            ],
        },
        Area {
            name: NOTEPAD.name,
            desc: tr!("Tabs, word wrap, status bar"),
            glyph: '\u{E70B}',
            rows: vec![
                row(tr!("Tabs"), tr!("Open several files in one window. Off, each file has a window of its own, as in the classic Notepad"), Ctl::AppToggle(&NOTEPAD, "tabs", false)),
                row(tr!("Word wrap"), tr!("Long lines continue below instead of past the edge"), Ctl::AppToggle(&NOTEPAD, "wrap", false)),
                row(tr!("Status bar"), tr!("Line and column, zoom, line endings and encoding"), Ctl::AppToggle(&NOTEPAD, "status", true)),
                header(tr!("Find")),
                row(tr!("Match case"), "", Ctl::AppToggle(&NOTEPAD, "match_case", false)),
                row(tr!("Wrap around"), tr!("Continue from the other end of the text"), Ctl::AppToggle(&NOTEPAD, "wrap_around", false)),
            ],
        },
        Area {
            name: PAINT.name,
            desc: tr!("Rulers, grid, layers"),
            glyph: '\u{E790}',
            rows: vec![
                row(tr!("Rulers"), "", Ctl::AppToggle(&PAINT, "rulers", false)),
                row(tr!("Gridlines"), tr!("Between the pixels, when zoomed in"), Ctl::AppToggle(&PAINT, "grid", false)),
                row(tr!("Layers panel"), "", Ctl::AppToggle(&PAINT, "layers", true)),
                row(tr!("Transparent selection"), tr!("What has the second color lets the picture below through"), Ctl::AppToggle(&PAINT, "transparent", false)),
            ],
        },
        Area {
            name: PHOTOS.name,
            desc: tr!("Order, size of the pictures, sound"),
            glyph: '\u{E91B}',
            rows: vec![
                header(tr!("Gallery")),
                row(tr!("Sort by"), "", Ctl::AppChoice(&PHOTOS, "sort", &["Newest first", "Oldest first", "Name"], &["newest", "oldest", "name"], 0)),
                row(tr!("Size of the pictures"), "", Ctl::AppChoice(&PHOTOS, "thumbnails", &["Small", "Medium", "Large"], &["0", "1", "2"], 1)),
                header(tr!("Viewer")),
                row(tr!("Show file information"), tr!("Size, date and camera, next to the picture"), Ctl::AppToggle(&PHOTOS, "info", false)),
                row(tr!("Mute videos"), "", Ctl::AppToggle(&PHOTOS, "muted", false)),
            ],
        },
        Area {
            name: CAMERA.name,
            desc: tr!("Mirror, grid, timer, microphone"),
            glyph: '\u{E722}',
            rows: vec![
                row(tr!("Open to"), "", Ctl::AppChoice(&CAMERA, "mode", &["Photo", "Video"], &["photo", "video"], 0)),
                row(tr!("Mirror the picture"), tr!("As in a mirror: writing is the wrong way round"), Ctl::AppToggle(&CAMERA, "mirror", true)),
                row(tr!("Framing grid"), "", Ctl::AppToggle(&CAMERA, "grid", false)),
                row(tr!("Photo timer"), "", Ctl::AppChoice(&CAMERA, "timer", &["Off", "2 seconds", "5 seconds", "10 seconds"], &["0", "2", "5", "10"], 0)),
                row(tr!("Record sound with videos"), tr!("From the microphone"), Ctl::AppToggle(&CAMERA, "microphone", true)),
            ],
        },
        Area {
            name: CALCULATOR.name,
            desc: tr!("Standard, scientific or programmer"),
            glyph: '\u{E8EF}',
            rows: vec![row(tr!("Mode"), tr!("The one it opens with. It is also changed by choosing another one in the calculator"), Ctl::AppChoice(&CALCULATOR, "mode", &["Standard", "Scientific", "Programmer"], &["standard", "scientific", "programmer"], 0))],
        },
    ]
}
