//! Command Palette: one box to find and start apps, windows, settings, files and commands. Opened on the shell's thread.
use crate::gfx::{self, g, sc, Fonts};
use crate::icons;
use crate::shell::{self, Power};
use crate::startmenu::{self, App};
use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const CLASS: &str = "BS_Palette";
const ID_EDIT: usize = 10;
const KEY: u32 = WM_APP + 201;
const APPS: u32 = WM_APP + 202;
const FILES: u32 = WM_APP + 203;
const ICON: u32 = WM_APP + 204;
/// It comes back empty (wp = DPI).
const RESET: u32 = WM_APP + 206;
const ROW: i32 = 54;

thread_local! {
    static WINDOW: Cell<HWND> = const { Cell::new(0) };
}

#[derive(Clone, Copy)]
enum Command {
    Lock,
    SignOut,
    Sleep,
    Hibernate,
    Restart,
    Shutdown,
    EmptyBin,
    OpenBin,
    TaskManager,
    Settings,
    ControlPanel,
    Run,
    Terminal,
    Screenshot,
    ColorPicker,
    Desktop,
    Calendar,
    RestartExplorer,
}

const COMMANDS: [Command; 18] = [
    Command::Lock, Command::SignOut, Command::Sleep, Command::Hibernate,
    Command::Restart, Command::Shutdown, Command::EmptyBin, Command::OpenBin,
    Command::TaskManager, Command::Settings, Command::ControlPanel,
    Command::Run, Command::Terminal, Command::Screenshot,
    Command::ColorPicker, Command::Desktop, Command::Calendar,
    Command::RestartExplorer,
];

impl Command {
    fn name(self) -> &'static str {
        match self {
            Self::Lock => tr!("Lock"),
            Self::SignOut => tr!("Sign out"),
            Self::Sleep => tr!("Sleep"),
            Self::Hibernate => tr!("Hibernate"),
            Self::Restart => tr!("Restart"),
            Self::Shutdown => tr!("Shut down"),
            Self::EmptyBin => tr!("Empty Recycle Bin"),
            Self::OpenBin => tr!("Open Recycle Bin"),
            Self::TaskManager => tr!("Task Manager"),
            Self::Settings => tr!("Settings"),
            Self::ControlPanel => tr!("Control Panel"),
            Self::Run => tr!("Run"),
            Self::Terminal => tr!("Terminal"),
            Self::Screenshot => tr!("Screenshot"),
            Self::ColorPicker => tr!("Color Picker"),
            Self::Desktop => tr!("Show the desktop"),
            Self::Calendar => tr!("Calendar"),
            Self::RestartExplorer => tr!("Restart Rusty Explorer"),
        }
    }
    fn hint(self) -> &'static str {
        match self {
            Self::Terminal => tr!("Type > followed by a command."),
            Self::Run => tr!("Open the Run dialog."),
            Self::Screenshot => tr!("Capture part of the screen."),
            Self::ColorPicker => tr!("Pick a color from the screen."),
            Self::Calendar => tr!("Open the calendar."),
            _ => "",
        }
    }
    fn glyph(self) -> char {
        match self {
            Self::Lock => g::LOCK,
            Self::SignOut => g::SIGNOUT,
            Self::Sleep | Self::Hibernate => g::SLEEP,
            Self::Restart | Self::RestartExplorer => g::RESTART,
            Self::Shutdown => g::POWER,
            Self::EmptyBin | Self::OpenBin => g::RECYCLE,
            Self::TaskManager => g::TASKMGR,
            Self::Settings | Self::ControlPanel => g::SETTINGS,
            Self::Run => g::RUN,
            Self::Terminal => g::TERMINAL,
            Self::Screenshot => g::PICTURES,
            Self::ColorPicker => g::EDIT,
            Self::Desktop => g::DESKTOP,
            Self::Calendar => g::CALENDAR,
        }
    }
}

#[derive(Clone)]
enum Action {
    App(App),
    Window(HWND),
    Setting(String),
    /// A page of ours, by name.
    Own(&'static str),
    File(String, bool),
    Calculate(String),
    Command(Command),
    Run(String),
    Web(String),
    Address(String),
    Install(String),
}

#[derive(Clone)]
struct ResultRow {
    title: String,
    detail: String,
    icon: i32,
    window_icon: HICON,
    glyph: char,
    action: Action,
}

impl ResultRow {
    fn kind(&self) -> &'static str {
        match self.action {
            Action::App(_) => tr!("App"),
            Action::Window(_) => tr!("Window"),
            Action::Setting(_) | Action::Own(_) => tr!("Setting"),
            Action::File(_, true) => tr!("Folder"),
            Action::File(_, false) => tr!("File"),
            Action::Calculate(_) => tr!("Calculator"),
            Action::Command(_) => tr!("Command"),
            Action::Run(_) => tr!("Run"),
            Action::Web(_) | Action::Address(_) => tr!("Web"),
            Action::Install(_) => tr!("Install"),
        }
    }
}

struct FileBatch {
    generation: u64,
    rows: Vec<ResultRow>,
}

struct Palette {
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    edit: HWND,
    brush: HBRUSH,
    apps: Vec<App>,
    settings: Vec<(String, String)>,
    results: Vec<ResultRow>,
    query: String,
    selection: usize,
    scroll: usize,
    generation: u64,
    cancel: Arc<AtomicBool>,
    last_mouse: Option<POINT>,
}

fn score(query: &str, name: &str) -> Option<u32> {
    let q = query.to_lowercase();
    let n = name.to_lowercase();
    if n.starts_with(&q) {
        return Some(0);
    }
    if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
        return Some(10);
    }
    let initials: String = n.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect();
    if q.chars().count() >= 2 && initials.starts_with(&q) {
        return Some(20);
    }
    n.contains(&q).then_some(30)
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn calculation(q: &str, decimal: char) -> Option<String> {
    let s = q.trim();
    let explicit = s.starts_with('=');
    let s = if explicit { s[1..].trim() } else { s };
    let plain = s.contains(['+', '-', '*', '/', '%', '^', '(', ')'])
        && s.chars().any(|c| c.is_ascii_digit())
        || ["sqrt", "sin", "cos", "tan", "ln", "log", "abs"]
            .iter().any(|f| s.to_ascii_lowercase().starts_with(f));
    // (no more than this: every bracket is a call)
    if !explicit && !plain || s.len() > 200 {
        return None;
    }
    let mut parser = Calc { chars: s.chars().collect(), at: 0, decimal };
    let value = parser.expr()?;
    parser.space();
    if parser.at != parser.chars.len() || !value.is_finite() {
        return None;
    }
    // without the last digits, where 0.1 + 0.2 isn't 0.3
    let value: f64 = format!("{value:.13e}").parse().ok()?;
    Some(match value.abs() {
        0.0 => "0".into(),
        1e-6..1e16 => value.to_string(),
        _ => format!("{value:e}"),
    })
}

struct Calc {
    chars: Vec<char>,
    at: usize,
    decimal: char,
}
impl Calc {
    fn space(&mut self) {
        while self.chars.get(self.at).is_some_and(|c| c.is_whitespace()) {
            self.at += 1;
        }
    }
    fn eat(&mut self, c: char) -> bool {
        self.space();
        if self.chars.get(self.at) == Some(&c) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat('+') {
                v += self.term()?;
            } else if self.eat('-') {
                v -= self.term()?;
            } else {
                return Some(v);
            }
        }
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.eat('*') {
                v *= self.unary()?;
            } else if self.eat('/') {
                v /= self.unary()?;
            } else if self.eat('%') {
                v %= self.unary()?;
            } else {
                return Some(v);
            }
        }
    }
    fn unary(&mut self) -> Option<f64> {
        if self.eat('+') {
            self.unary()
        } else if self.eat('-') {
            Some(-self.unary()?)
        } else {
            self.power()
        }
    }
    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if self.eat('^') {
            Some(base.powf(self.unary()?))
        } else {
            Some(base)
        }
    }
    fn atom(&mut self) -> Option<f64> {
        self.space();
        if self.eat('(') {
            let v = self.expr()?;
            return self.eat(')').then_some(v);
        }
        let start = self.at;
        while self.chars.get(self.at).is_some_and(|c| c.is_ascii_alphabetic()) {
            self.at += 1;
        }
        if self.at > start {
            let word: String = self.chars[start..self.at].iter().collect::<String>().to_ascii_lowercase();
            return match word.as_str() {
                "pi" => Some(std::f64::consts::PI),
                "e" => Some(std::f64::consts::E),
                "sqrt" => Some(self.atom()?.sqrt()),
                "sin" => Some(self.atom()?.sin()),
                "cos" => Some(self.atom()?.cos()),
                "tan" => Some(self.atom()?.tan()),
                "ln" => Some(self.atom()?.ln()),
                "log" => Some(self.atom()?.log10()),
                "abs" => Some(self.atom()?.abs()),
                _ => None,
            };
        }
        let mut number = String::new();
        let mut point = false;
        while let Some(&c) = self.chars.get(self.at) {
            if c.is_ascii_digit() {
                number.push(c);
            } else if (c == '.' || c == self.decimal) && !point {
                point = true;
                number.push('.');
            } else {
                break;
            }
            self.at += 1;
        }
        number.parse().ok()
    }
}

fn locale_decimal() -> char {
    let mut buf = [0u16; 8];
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), 0xE /* LOCALE_SDECIMAL */, buf.as_mut_ptr(), buf.len() as i32) };
    if n > 1 { from_wz(&buf).chars().next().unwrap_or('.') } else { '.' }
}

unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, parent: usize) -> LRESULT {
    if msg == WM_KEYDOWN {
        let key = wp as u32;
        let ctrl = key_down(VK_CONTROL);
        if matches!(key, VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_RETURN | VK_ESCAPE | VK_TAB)
            || ctrl && matches!(key, 0x4E | 0x50)
        {
            let flags = (ctrl as isize) | ((key_down(VK_SHIFT) as isize) << 1);
            PostMessageW(parent as HWND, KEY, wp, flags);
            return 0;
        }
    }
    if msg == WM_CHAR && matches!(wp, 9 | 13 | 27) {
        return 0;
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// Show it on this display, or hide it. On the shell's thread.
pub fn toggle(monitor: HMONITOR) {
    let mut h = WINDOW.with(|w| w.get());
    if h != 0 && unsafe { IsWindowVisible(h) } != 0 {
        unsafe { SendMessageW(h, WM_CLOSE, 0, 0) };
        return;
    }
    if h == 0 {
        register_class::<Palette>(CLASS, CS_DBLCLKS | CS_DROPSHADOW, IDC_ARROW);
        let dpi = taskbar::monitor_dpi(monitor);
        h = create_window(
            Palette {
                dpi, fonts: Fonts::new(dpi), bb: Default::default(), edit: 0, brush: 0,
                apps: Vec::new(), settings: Vec::new(), results: Vec::new(),
                query: String::new(), selection: 0, scroll: 0, generation: 0,
                cancel: Arc::new(AtomicBool::new(false)), last_mouse: None,
            },
            CLASS, tr!("Command Palette"), WS_POPUP | WS_CLIPCHILDREN,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST, 0, 0, 10, 10, 0,
        );
        if h == 0 {
            return;
        }
        WINDOW.with(|w| w.set(h));
    }
    let dpi = taskbar::monitor_dpi(monitor);
    let wa = taskbar::usable_area(monitor);
    let gap = sc(12, dpi);
    let w = sc(720, dpi).min((wa.right - wa.left - 2 * gap).max(sc(320, dpi)));
    let height = sc(480, dpi).min((wa.bottom - wa.top - 2 * gap).max(sc(240, dpi)));
    let x = wa.left + (wa.right - wa.left - w) / 2;
    let y = wa.top + sc(58, dpi).min((wa.bottom - wa.top - height).max(0));
    unsafe {
        SendMessageW(h, RESET, dpi as usize, 0);
        SetWindowPos(h, HWND_TOPMOST, x, y, w, height, SWP_SHOWWINDOW);
        SetWindowRgn(h, CreateRoundRectRgn(0, 0, w + 1, height + 1, sc(16, dpi), sc(16, dpi)), 1);
        force_foreground(h);
        SetFocus(h);
    }
}

impl Palette {
    fn reset(&mut self, hwnd: HWND, dpi: u32) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation = self.generation.wrapping_add(1);
        if self.dpi != dpi {
            self.dpi = dpi;
            self.fonts = Fonts::new(dpi);
        }
        unsafe {
            SendMessageW(self.edit, WM_SETFONT, self.fonts.title as usize, 0);
            if self.brush != 0 {
                DeleteObject(self.brush);
            }
            self.brush = CreateSolidBrush(gfx::theme().input);
        }
        self.last_mouse = None;
        set_text(self.edit, "");
        self.query.clear();
        (self.selection, self.scroll) = (0, 0);
        self.rebuild(hwnd);
        // what was installed meanwhile
        let first = self.settings.is_empty();
        std::thread::spawn(move || {
            post_box(hwnd, APPS, 0, (startmenu::installed(), if first { crate::cpanel::setting_pages() } else { vec![] }));
        });
    }
    fn hide(&mut self, hwnd: HWND) {
        self.cancel.store(true, Ordering::Relaxed);
        icons::cancel(hwnd);
        unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
    fn visible_rows(&self, hwnd: HWND) -> usize {
        let h = client_rect(hwnd).bottom;
        ((h - sc(116, self.dpi)) / sc(ROW, self.dpi)).max(1) as usize
    }
    fn ensure_selection(&mut self, hwnd: HWND) {
        let visible = self.visible_rows(hwnd);
        if self.selection < self.scroll {
            self.scroll = self.selection;
        } else if self.selection >= self.scroll + visible {
            self.scroll = self.selection + 1 - visible;
        }
        invalidate(hwnd);
    }
    fn changed(&mut self, hwnd: HWND) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.generation = self.generation.wrapping_add(1);
        self.query = get_text(self.edit).trim().to_string();
        self.selection = 0;
        self.scroll = 0;
        icons::cancel(hwnd);
        self.rebuild(hwnd);
        let q = self.query.clone();
        if q.is_empty() || q.starts_with(['=', '>', '?']) || q.to_ascii_lowercase().starts_with("winget ") {
            return;
        }
        let cancel = self.cancel.clone();
        let generation = self.generation;
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let Some(home) = known_folder(&folders::PROFILE) else { return };
            let mut count = 0usize;
            let mut sink = |items: Vec<crate::vfs::Item>| {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let mut rows = Vec::new();
                for item in items {
                    if count >= 30 {
                        cancel.store(true, Ordering::Relaxed);
                        break;
                    }
                    let name = item.name_str();
                    let Some(crate::vfs::Loc::Local(path)) = item.extra.as_ref().and_then(|e| e.target.as_ref()) else { continue };
                    let dir = item.kind == crate::vfs::Kind::Dir;
                    rows.push(ResultRow {
                        title: name, detail: item.info().to_string(), icon: -1,
                        window_icon: 0, glyph: if dir { g::FOLDER } else { g::DOCUMENT },
                        action: Action::File(path.clone(), dir),
                    });
                    count += 1;
                }
                if !rows.is_empty() {
                    post_box(hwnd, FILES, 0, FileBatch { generation, rows });
                }
            };
            crate::search::names(&home, &q, &cancel, &mut sink);
        });
    }
    fn rebuild(&mut self, hwnd: HWND) {
        let q = self.query.trim();
        let mut ranked: Vec<(u32, ResultRow)> = Vec::new();
        if q.is_empty() {
            let active = taskbar::with(|s| s.active).unwrap_or(0);
            let windows = taskbar::with(|s| s.tasks.iter().map(|t| (t.hwnd, t.title.clone(), t.exe.clone(), t.icon)).collect::<Vec<_>>()).unwrap_or_default();
            for (i, (h, title, exe, icon)) in windows.into_iter().enumerate() {
                if title.is_empty() {
                    continue;
                }
                // the one in use last: nobody goes there
                ranked.push((if h == active { 99 } else { i.min(98) as u32 }, ResultRow {
                    title, detail: exe, icon: -1, window_icon: icon,
                    glyph: g::APPS, action: Action::Window(h),
                }));
            }
            for (i, command) in COMMANDS.iter().copied().enumerate() {
                ranked.push((100 + i as u32, ResultRow {
                    title: command.name().into(), detail: command.hint().into(),
                    icon: -1, window_icon: 0, glyph: command.glyph(),
                    action: Action::Command(command),
                }));
            }
        } else if let Some(command) = q.strip_prefix('>').map(str::trim).filter(|s| !s.is_empty()) {
            ranked.push((0, ResultRow {
                title: tf!("Run \"{0}\"", command), detail: tr!("Run a command.").into(),
                icon: -1, window_icon: 0, glyph: g::RUN, action: Action::Run(command.into()),
            }));
        } else if let Some(web) = q.strip_prefix('?').map(str::trim).filter(|s| !s.is_empty()) {
            ranked.push((0, ResultRow {
                title: tf!("Search the web for \"{0}\"", web), detail: tr!("Open in your default browser.").into(),
                icon: -1, window_icon: 0, glyph: g::GLOBE, action: Action::Web(web.into()),
            }));
        } else if q.starts_with("https://") || q.starts_with("http://") || q.starts_with("www.") {
            ranked.push((0, ResultRow {
                title: tf!("Open {0}", q), detail: tr!("Open in your default browser.").into(),
                icon: -1, window_icon: 0, glyph: g::GLOBE,
                action: Action::Address(if q.starts_with("www.") { format!("https://{q}") } else { q.into() }),
            }));
        } else if let Some(package) = q.to_ascii_lowercase().strip_prefix("winget ").map(str::trim).filter(|s| !s.is_empty()) {
            if package.chars().all(|c| c.is_ascii_alphanumeric() || ".-_+ ".contains(c)) {
                ranked.push((0, ResultRow {
                    title: tf!("Install with winget: {0}", package), detail: tr!("Open a terminal to install this package.").into(),
                    icon: -1, window_icon: 0, glyph: g::DOWNLOAD, action: Action::Install(package.into()),
                }));
            }
        } else {
            let decimal = locale_decimal();
            if let Some(value) = calculation(q, decimal) {
                let value = value.replace('.', &decimal.to_string());
                ranked.push((0, ResultRow {
                    title: format!("= {value}"), detail: tr!("Copy the result to the clipboard.").into(),
                    icon: -1, window_icon: 0, glyph: g::COPY, action: Action::Calculate(value),
                }));
            }
            for app in &self.apps {
                if let Some(s) = score(q, &app.name) {
                    ranked.push((s, ResultRow {
                        title: app.name.clone(), detail: tr!("Start menu app").into(),
                        icon: app.icon, window_icon: 0, glyph: g::APPS, action: Action::App(app.clone()),
                    }));
                }
            }
            let windows = taskbar::with(|s| s.tasks.iter().map(|t| (t.hwnd, t.title.clone(), t.exe.clone(), t.icon)).collect::<Vec<_>>()).unwrap_or_default();
            for (h, title, exe, icon) in windows {
                if let Some(s) = score(q, &title) {
                    ranked.push((s + 3, ResultRow {
                        title, detail: exe, icon: -1, window_icon: icon,
                        glyph: g::APPS, action: Action::Window(h),
                    }));
                }
            }
            for (name, key) in &self.settings {
                if let Some(s) = score(q, name) {
                    ranked.push((s + 5, ResultRow {
                        title: name.clone(), detail: tr!("Control Panel page").into(),
                        icon: -1, window_icon: 0, glyph: g::SETTINGS,
                        action: Action::Setting(key.clone()),
                    }));
                }
            }
            for (text, page) in crate::cpanel::own_settings(q) {
                ranked.push((18, ResultRow {
                    title: crate::i18n::tr(text).into(),
                    detail: crate::i18n::tr(page).into(), icon: -1, window_icon: 0,
                    glyph: g::SETTINGS, action: Action::Own(page),
                }));
            }
            for command in COMMANDS {
                if let Some(s) = score(q, command.name()) {
                    ranked.push((s + 12, ResultRow {
                        title: command.name().into(), detail: command.hint().into(),
                        icon: -1, window_icon: 0, glyph: command.glyph(),
                        action: Action::Command(command),
                    }));
                }
            }
            if ranked.is_empty() && q.chars().all(|c| c.is_alphanumeric() || c.is_whitespace()) {
                for app in &self.apps {
                    if let Some(distance) = crate::typo::distance(q, &app.name) {
                        ranked.push((50 + distance as u32, ResultRow {
                            title: app.name.clone(), detail: tr!("Start menu app").into(),
                            icon: app.icon, window_icon: 0, glyph: g::APPS,
                            action: Action::App(app.clone()),
                        }));
                    }
                }
            }
            if ranked.is_empty() {
                if let Some(path) = startmenu::find_on_path(q) {
                    ranked.push((60, ResultRow {
                        title: q.into(), detail: path.clone(), icon: -1, window_icon: 0,
                        glyph: g::APPS, action: Action::File(path, false),
                    }));
                }
            }
            ranked.push((90, ResultRow {
                title: tf!("Search the web for \"{0}\"", q),
                detail: tr!("Open in your default browser.").into(), icon: -1,
                window_icon: 0, glyph: g::GLOBE, action: Action::Web(q.into()),
            }));
        }
        if !q.is_empty() {
            ranked.sort_by_key(|(s, r)| (*s, r.title.chars().count()));
        } else {
            ranked.sort_by_key(|(s, _)| *s);
        }
        self.results = ranked.into_iter().take(30).map(|(_, r)| r).collect();
        self.selection = self.selection.min(self.results.len().saturating_sub(1));
        self.scroll = self.scroll.min(self.selection);
        invalidate(hwnd);
    }
    fn append_files(&mut self, hwnd: HWND, batch: FileBatch) {
        if batch.generation != self.generation || self.query.is_empty() {
            return;
        }
        for row in batch.rows {
            if self.results.len() >= 30 {
                break;
            }
            let path = match &row.action {
                Action::File(path, _) => path,
                _ => continue,
            };
            icons::request(icons::IconJob { hwnd, msg: ICON, tag: self.generation as usize, path: path.clone() });
            self.results.push(row);
        }
        invalidate(hwnd);
    }
    fn activate(&mut self, hwnd: HWND, action: Action, ctrl: bool, shift: bool) {
        self.hide(hwnd);
        match action {
            Action::App(app) => {
                if ctrl && !shift {
                    if let Some(path) = startmenu::app_path(&app.parsing) {
                        if let Some(parent) = parent_path(&path) {
                            crate::fm::open_window(crate::vfs::Loc::Local(parent), Some(file_name(&path).into()));
                        }
                    }
                } else {
                    let target = startmenu::launch_target(&app.parsing);
                    if ctrl && shift {
                        if let Some((_, exe, args)) = crate::standin::command(&target) {
                            shell_exec(0, &exe, &args, Some("runas"), None);
                        } else {
                            let real = startmenu::app_path(&app.parsing).unwrap_or(target);
                            shell_exec(0, &real, "", Some("runas"), None);
                        }
                    } else {
                        taskbar::launch(&target);
                    }
                }
            }
            Action::Window(h) => taskbar::activate_window(h),
            Action::Setting(key) => { crate::cpanel::open_setting_page(&key); }
            Action::Own(name) => crate::cpanel::open_own(name),
            Action::File(path, dir) => {
                if ctrl && !dir {
                    if let Some(parent) = parent_path(&path) {
                        crate::fm::open_window(crate::vfs::Loc::Local(parent), Some(file_name(&path).into()));
                    }
                } else if dir {
                    crate::fm::open_window(crate::vfs::Loc::Local(path), None);
                } else {
                    crate::fileops::open_file(0, &path);
                }
            }
            Action::Calculate(value) => crate::fileops::set_clipboard_text(0, &value),
            Action::Command(command) => match command {
                Command::Lock => shell::power(Power::Lock),
                Command::SignOut => shell::power(Power::SignOut),
                Command::Sleep | Command::Hibernate | Command::Restart | Command::Shutdown => {
                    let question = match command {
                        Command::Sleep => tr!("Put this PC to sleep?"),
                        Command::Hibernate => tr!("Hibernate this PC?"),
                        Command::Restart => tr!("Restart this PC?"),
                        _ => tr!("Shut down this PC?"),
                    };
                    if crate::dialogs::confirm(0, command.name(), question) {
                        shell::power(match command {
                            Command::Sleep => Power::Sleep,
                            Command::Hibernate => Power::Hibernate,
                            Command::Restart => Power::Restart,
                            _ => Power::Shutdown,
                        });
                    }
                }
                Command::EmptyBin => crate::recycle::empty(),
                Command::OpenBin => crate::fm::open_window(crate::vfs::Loc::Recycle, None),
                Command::TaskManager => taskbar::launch("taskmgr.exe"),
                Command::Settings => taskbar::launch("ms-settings:"),
                Command::ControlPanel => crate::cpanel::open(None),
                Command::Run => startmenu::run_dialog(),
                Command::Terminal => shell::open_terminal(false),
                Command::Screenshot => crate::capture::start(),
                Command::ColorPicker => crate::colorpick::start(),
                Command::Desktop => taskbar::toggle_show_desktop(),
                Command::Calendar => crate::calwin::open(),
                Command::RestartExplorer => shell::restart(),
            },
            Action::Run(command) => {
                crate::config::update(|c| {
                    c.run_history.retain(|x| !x.eq_ignore_ascii_case(&command));
                    c.run_history.insert(0, command.clone());
                    c.run_history.truncate(26);
                });
                let expanded = expand_env(&command);
                if taskbar::opens_control_panel(&expanded) {
                    crate::cpanel::open_command(&expanded);
                } else if crate::standin::of(&expanded).is_some() {
                    taskbar::launch(&expanded);
                } else if is_dir(&expanded) {
                    crate::fm::open_window(crate::vfs::Loc::Local(expanded), None);
                } else if !run_command(0, &expanded) {
                    crate::dialogs::error(0, &tf!("Windows cannot find '{0}'.", command));
                }
            }
            Action::Web(query) => {
                let url = format!("https://www.bing.com/search?q={}", percent_encode(&query));
                shell_exec(0, &url, "", None, None);
            }
            Action::Address(url) => { shell_exec(0, &url, "", None, None); }
            Action::Install(package) => {
                let wt = expand_env("%LOCALAPPDATA%\\Microsoft\\WindowsApps\\wt.exe");
                if path_exists(&wt) {
                    shell_exec(0, &wt, &format!("winget install \"{package}\""), None, None);
                } else {
                    shell_exec(0, "powershell.exe", &format!("-NoExit -Command \"winget install '{package}'\""), None, None);
                }
            }
        }
    }
    fn draw(&self, dc: HDC, r: RECT) {
        let t = gfx::theme();
        let s = |v| sc(v, self.dpi);
        gfx::fill(dc, &r, t.flyout);
        gfx::round_frame(dc, &r, s(16), t.border);
        let search = gfx::rc(s(16), s(16), r.right - s(16), s(72));
        gfx::round_fill(dc, &search, s(12), t.input);
        gfx::round_frame(dc, &search, s(12), t.border);
        gfx::glyph(dc, self.fonts.icon_lg, g::SEARCH, &gfx::rcw(s(20), s(20), s(40), s(48)), t.accent);
        let list_top = s(82);
        let bottom = r.bottom - s(34);
        let row_h = s(ROW);
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, s(8), list_top, r.right - s(8), bottom);
            for (index, row) in self.results.iter().enumerate().skip(self.scroll) {
                let y = list_top + (index - self.scroll) as i32 * row_h;
                if y >= bottom {
                    break;
                }
                let area = gfx::rc(s(12), y, r.right - s(12), y + row_h - s(3));
                if index == self.selection {
                    gfx::round_fill(dc, &area, s(8), t.sel);
                }
                let icon_area = gfx::rcw(area.left + s(10), area.top + s(7), s(36), s(36));
                if row.window_icon != 0 {
                    crate::thumbs::draw_hicon(dc, row.window_icon, icon_area.left + s(6), icon_area.top + s(6), s(24));
                } else if row.icon >= 0 {
                    icons::draw_centered(dc, row.icon, &icon_area, icons::Size::Small);
                } else {
                    gfx::glyph(dc, self.fonts.icon, row.glyph, &icon_area, t.accent);
                }
                let right = area.right - s(104);
                let end = if row.detail.is_empty() { area.bottom - s(5) } else { area.top + s(27) };
                gfx::label(dc, &row.title, &gfx::rc(icon_area.right + s(10), area.top + s(5), right, end), t.text, self.fonts.ui);
                gfx::label(dc, &row.detail, &gfx::rc(icon_area.right + s(10), area.top + s(27), right, area.bottom - s(3)), t.dim, self.fonts.small);
                gfx::label(dc, row.kind(), &gfx::rc(right + s(6), area.top, area.right - s(8), area.bottom), t.dim, self.fonts.small);
            }
            RestoreDC(dc, saved);
        }
        gfx::hline(dc, s(16), r.right - s(16), bottom, t.border);
        let footer = if let Some(row) = self.results.get(self.selection) {
            match row.action {
                Action::Calculate(_) => tr!("Press Enter to copy the result."),
                Action::Window(_) => tr!("Press Enter to switch to this window."),
                Action::App(_) => tr!("Press Enter to open; Ctrl+Shift+Enter to run as administrator."),
                _ => tr!("Press Enter to open."),
            }
        } else {
            tr!("Type to search apps, windows, settings, files and commands.")
        };
        gfx::label(dc, footer, &gfx::rc(s(20), bottom + s(2), r.right - s(20), r.bottom - s(3)), t.dim, self.fonts.small);
    }
}

impl Wnd for Palette {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                unsafe {
                    self.edit = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(),
                        WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 0, 0, 10, 10,
                        hwnd, ID_EDIT as isize, hinst(), std::ptr::null_mut());
                    SetWindowSubclass(self.edit, edit_proc, ID_EDIT, hwnd as usize);
                    crate::coloremoji::edit(self.edit);
                    SendMessageW(self.edit, EM_SETCUEBANNER, 1, wz(tr!("Search or type a command")).as_ptr() as isize);
                    self.brush = CreateSolidBrush(gfx::theme().input);
                    SendMessageW(self.edit, WM_SETFONT, self.fonts.title as usize, 0);
                }
                self.rebuild(hwnd);
                Some(0)
            }
            WM_SIZE => {
                let r = client_rect(hwnd);
                unsafe { MoveWindow(self.edit, sc(64, self.dpi), sc(33, self.dpi),
                    (r.right - sc(88, self.dpi)).max(1), sc(22, self.dpi), 1) };
                Some(0)
            }
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    self.draw(dc, r);
                    self.bb.present(wdc, &ps.rcPaint);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            RESET => {
                self.reset(hwnd, wp as u32);
                Some(0)
            }
            WM_SETFOCUS => {
                unsafe { SetFocus(self.edit) };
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
                if loword(wp) as usize == ID_EDIT && hiword(wp) == EN_CHANGE {
                    self.changed(hwnd);
                }
                Some(0)
            }
            KEY => {
                let ctrl = lp & 1 != 0;
                let shift = lp & 2 != 0;
                match wp as u32 {
                    VK_ESCAPE => {
                        if self.query.is_empty() {
                            self.hide(hwnd);
                        } else {
                            set_text(self.edit, "");
                        }
                    }
                    VK_TAB if shift => self.selection = self.selection.saturating_sub(1),
                    VK_DOWN | VK_TAB | 0x4E if !self.results.is_empty() => {
                        self.selection = (self.selection + 1).min(self.results.len() - 1);
                    }
                    VK_UP | 0x50 => self.selection = self.selection.saturating_sub(1),
                    VK_NEXT if !self.results.is_empty() => {
                        self.selection = (self.selection + self.visible_rows(hwnd)).min(self.results.len() - 1);
                    }
                    VK_PRIOR => self.selection = self.selection.saturating_sub(self.visible_rows(hwnd)),
                    VK_RETURN => {
                        if let Some(row) = self.results.get(self.selection).cloned() {
                            self.activate(hwnd, row.action, ctrl, shift);
                        }
                    }
                    _ => {}
                }
                self.ensure_selection(hwnd);
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let delta = hiword(wp) as i16;
                if delta > 0 {
                    self.scroll = self.scroll.saturating_sub(3);
                } else if delta < 0 {
                    self.scroll = (self.scroll + 3).min(self.results.len().saturating_sub(self.visible_rows(hwnd)));
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_MOUSEMOVE => {
                let point = POINT { x: x_of(lp), y: y_of(lp) };
                if self.last_mouse != Some(point) {
                    self.last_mouse = Some(point);
                    let top = sc(82, self.dpi);
                    if point.y >= top && point.y < client_rect(hwnd).bottom - sc(34, self.dpi) {
                        let index = self.scroll + ((point.y - top) / sc(ROW, self.dpi)) as usize;
                        if index < self.results.len() && index != self.selection {
                            self.selection = index;
                            invalidate(hwnd);
                        }
                    }
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                let top = sc(82, self.dpi);
                let y = y_of(lp);
                if y >= top && y < client_rect(hwnd).bottom - sc(34, self.dpi) {
                    let index = self.scroll + ((y - top) / sc(ROW, self.dpi)) as usize;
                    if let Some(row) = self.results.get(index).cloned() {
                        self.activate(hwnd, row.action, false, false);
                    }
                }
                Some(0)
            }
            APPS => {
                let (apps, settings) = *unsafe { take_box::<(Vec<App>, Vec<(String, String)>)>(lp) };
                self.apps = apps;
                if !settings.is_empty() {
                    self.settings = settings;
                }
                self.rebuild(hwnd);
                Some(0)
            }
            FILES => {
                let batch = *unsafe { take_box::<FileBatch>(lp) };
                self.append_files(hwnd, batch);
                Some(0)
            }
            ICON => {
                let done = *unsafe { take_box::<icons::IconDone>(lp) };
                if wp == self.generation as usize {
                    for row in &mut self.results {
                        if let Action::File(path, _) = &row.action {
                            if path == &done.path {
                                row.icon = done.icon;
                            }
                        }
                    }
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_ACTIVATE => {
                if loword(wp) == WA_INACTIVE && unsafe { IsWindowVisible(hwnd) } != 0 && !crate::app::test_mode() {
                    unsafe { PostMessageW(hwnd, WM_APP + 205, 0, 0) };
                }
                None
            }
            m if m == WM_APP + 205 => {
                let front = unsafe { GetForegroundWindow() };
                if front != hwnd && front != self.edit {
                    self.hide(hwnd);
                }
                Some(0)
            }
            WM_CLOSE => {
                self.hide(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                self.cancel.store(true, Ordering::Relaxed);
                icons::cancel(hwnd);
                if self.brush != 0 {
                    unsafe { DeleteObject(self.brush) };
                    self.brush = 0;
                }
                WINDOW.with(|w| w.set(0));
                Some(0)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{calculation, percent_encode};

    #[test]
    fn calculator_precedence_and_functions() {
        assert_eq!(calculation("=2+3*4", '.'), Some("14".into()));
        assert_eq!(calculation("=(2+3)^2", '.'), Some("25".into()));
        assert_eq!(calculation("=-2^2", '.'), Some("-4".into()));
        assert_eq!(calculation("=sqrt(9)+abs(-2)", '.'), Some("5".into()));
        assert_eq!(calculation("=1,5+2", ','), Some("3.5".into()));
        assert_eq!(calculation("=2/0", '.'), None);
        assert_eq!(calculation("=sqrt(-1)", '.'), None);
        assert_eq!(calculation("=2+", '.'), None);
    }

    #[test]
    fn web_query_encodes_utf8_and_reserved_bytes() {
        assert_eq!(percent_encode("a b&c"), "a%20b%26c");
        assert_eq!(percent_encode("café/中"), "caf%C3%A9%2F%E4%B8%AD");
        assert_eq!(percent_encode("a-._~z"), "a-._~z");
    }
}
