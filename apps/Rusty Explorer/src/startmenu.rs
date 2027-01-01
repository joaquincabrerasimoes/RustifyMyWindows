//! Start menu: every installed app (desktop and packaged, read from
//! shell:AppsFolder), user pins, instant search with Run / file / web fallbacks,
//! user and power buttons. Plus the Run dialog.
use crate::config;
use crate::dialogs::{self, Field};
use crate::gfx::{self, g, sc, Fonts};
use crate::icons;
use crate::popmenu::{self, Icon, PItem};
use crate::shell::{self, Power};
use crate::sys::*;
use crate::taskbar;
use crate::slide;
use crate::util::*;
use core::ffi::c_void;
use std::cell::Cell;
use std::sync::Mutex;

#[derive(Clone)]
pub struct App {
    pub name: String,
    pub parsing: String,
    pub icon: i32,
}

static APPS: Mutex<Option<Vec<App>>> = Mutex::new(None);
const WM_KEYCMD: u32 = WM_APP + 1;
const WM_APPS_READY: u32 = WM_APP + 2;
/// Is the search box what is chosen?
const WM_IN_SEARCH: u32 = WM_APP + 6;
/// The user's name and picture were read (lParam: a boxed `Card`).
const WM_USER_CARD: u32 = WM_APP + 7;
type Card = (String, Option<crate::thumbs::Thumb>);
const VK_F10: u32 = 0x79;
const ID_SEARCH: usize = 10;

/// The Start window (created on the shell thread; the app loader notifies it).
static START_HWND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

thread_local! {
    /// How many times Start was shown: a "you lost the focus" of an earlier time doesn't count.
    static SHOWN: Cell<usize> = const { Cell::new(0) };
    static HIDDEN_AT: Cell<Option<std::time::Instant>> = const { Cell::new(None) };
}

// ------------------------------------------------------------------ app enumeration

unsafe fn display_name(sf: &Com, child: *const c_void, flags: u32) -> String {
    type GetName = unsafe extern "system" fn(*mut c_void, *const c_void, u32, *mut STRRET) -> HRESULT;
    let mut sr: STRRET = zeroed();
    if sf.f::<GetName>(11)(sf.0, child, flags, &mut sr) != 0 {
        return String::new();
    }
    let mut out: *mut u16 = std::ptr::null_mut();
    if StrRetToStrW(&mut sr, child, &mut out) != 0 {
        return String::new();
    }
    take_cotask_str(out)
}

/// Apps with their absolute pidls (for the icon pass; free with ILFree).
fn enumerate_apps() -> Vec<(App, *mut c_void)> {
    let mut v: Vec<(App, *mut c_void)> = Vec::new();
    unsafe {
        let mut pidl: *mut c_void = std::ptr::null_mut();
        if SHGetKnownFolderIDList(&folders::APPS_FOLDER, 0, 0, &mut pidl) != 0 || pidl.is_null() {
            return v;
        }
        let mut psf: *mut c_void = std::ptr::null_mut();
        if SHBindToObject(std::ptr::null_mut(), pidl, std::ptr::null_mut(), &crate::fileops::IID_ISHELLFOLDER, &mut psf) != 0 || psf.is_null() {
            ILFree(pidl);
            return v;
        }
        let sf = Com(psf);
        type EnumObjects = unsafe extern "system" fn(*mut c_void, HWND, u32, *mut *mut c_void) -> HRESULT;
        let mut pe: *mut c_void = std::ptr::null_mut();
        if sf.f::<EnumObjects>(4)(sf.0, 0, 0x20 | 0x40, &mut pe) == 0 && !pe.is_null() {
            let en = Com(pe);
            type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
            loop {
                let mut child: *mut c_void = std::ptr::null_mut();
                let mut got = 0u32;
                if en.f::<Next>(3)(en.0, 1, &mut child, &mut got) != 0 || got == 0 || child.is_null() {
                    break;
                }
                let name = display_name(&sf, child, 0);
                let parsing = display_name(&sf, child, 0x8000);
                let abs = ILCombine(pidl, child);
                CoTaskMemFree(child);
                if name.is_empty() || parsing.is_empty() {
                    continue;
                }
                // "Control" (control.exe, under Windows Tools) duplicates "Control Panel": both open
                // Rusty Explorer's Control Panel, so only the latter is listed
                let duplicate = file_name(&parsing).eq_ignore_ascii_case("control.exe");
                if duplicate || not_an_app(&name) {
                    if !abs.is_null() {
                        ILFree(abs);
                    }
                    continue;
                }
                v.push((App { name, parsing, icon: -1 }, abs));
            }
        }
        ILFree(pidl);
    }
    v.sort_by(|a, b| a.0.name.to_lowercase().cmp(&b.0.name.to_lowercase()));
    v
}

/// Desktop programs with a Start menu shortcut that the apps folder doesn't list (yet): it can lag
/// behind an installer.
fn add_shortcuts(found: &mut Vec<(App, *mut c_void)>) {
    fn walk(dir: &str, depth: u32, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path().display().to_string();
            match e.file_type() {
                Ok(t) if t.is_dir() && depth < 6 => walk(&p, depth + 1, out),
                Ok(t) if t.is_file() && p.to_ascii_lowercase().ends_with(".lnk") => out.push(p),
                _ => {}
            }
        }
    }
    let windows = expand_env("%WINDIR%\\").to_ascii_lowercase();
    let mut names: std::collections::HashSet<String> = found.iter().map(|(a, _)| a.name.to_lowercase()).collect();
    let mut links = vec![];
    for d in START_FOLDERS {
        walk(&expand_env(d), 0, &mut links);
    }
    for l in links {
        let name = split_ext(file_name(&l)).0.to_string();
        if names.contains(&name.to_lowercase()) || not_an_app(&name) {
            continue;
        }
        // programs only; those of Windows are listed, perhaps under a translated name
        let Some(t) = crate::fileops::resolve_lnk(&l) else { continue };
        let t = expand_env(&t).to_ascii_lowercase();
        if !(t.ends_with(".exe") || t.ends_with(".bat") || t.ends_with(".cmd")) || t.starts_with(&windows) {
            continue;
        }
        if found.iter().any(|(a, _)| app_path(&a.parsing).is_some_and(|p| p.eq_ignore_ascii_case(&t))) {
            continue;
        }
        names.insert(name.to_lowercase());
        found.push((App { name, parsing: l, icon: -1 }, std::ptr::null_mut()));
    }
    found.sort_by_key(|a| a.0.name.to_lowercase());
}
const START_FOLDERS: [&str; 2] = [r"%ProgramData%\Microsoft\Windows\Start Menu\Programs", r"%APPDATA%\Microsoft\Windows\Start Menu\Programs"];

fn not_an_app(name: &str) -> bool {
    let low = name.to_ascii_lowercase();
    low.starts_with("uninstall") || low.ends_with(" uninstall") || low.contains("readme") || low.ends_with(" help")
}

/// Signals the thread of `keep_apps` to look again.
static RESCAN: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

/// The icons of our own programs changed: read them again.
static OTHER_ICONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn icons_changed() {
    OTHER_ICONS.store(true, std::sync::atomic::Ordering::SeqCst);
    let ev = RESCAN.load(std::sync::atomic::Ordering::SeqCst);
    if ev != 0 {
        unsafe { SetEvent(ev) };
    }
}

/// Load the app list and keep it current: when a shortcut appears in the Start menu folders, and
/// each time Start opens (packaged apps leave no shortcut). Runs for the life of the shell.
pub fn keep_apps() {
    com_init();
    preload();
    unsafe {
        let ev = CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null());
        RESCAN.store(ev, std::sync::atomic::Ordering::SeqCst);
        let mut hs = vec![ev];
        for d in START_FOLDERS {
            let h = FindFirstChangeNotificationW(wz(&expand_env(d)).as_ptr(), 1, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE);
            if h != INVALID_HANDLE_VALUE {
                hs.push(h);
            }
        }
        loop {
            let i = WaitForMultipleObjects(hs.len() as u32, hs.as_ptr(), 0, u32::MAX) as usize;
            if i >= hs.len() {
                return;
            }
            if i > 0 {
                // an installer makes several: wait for it to finish
                std::thread::sleep(std::time::Duration::from_millis(1500));
                for &h in &hs[1..] {
                    if WaitForSingleObject(h, 0) == 0 || h == hs[i] {
                        FindNextChangeNotification(h);
                    }
                }
            }
            preload();
        }
    }
}

fn preload() {
    let t0 = std::time::Instant::now();
    let mut found = enumerate_apps();
    add_shortcuts(&mut found);
    debug!("start: {} apps listed in {:?}", found.len(), t0.elapsed());
    found.dedup_by(|a, b| {
        let same = a.0.name == b.0.name && a.0.parsing == b.0.parsing;
        if same && !a.1.is_null() {
            unsafe { ILFree(a.1) };
        }
        same
    });
    // Nothing new: the usual case when Start opens.
    let old = apps();
    let other_icons = OTHER_ICONS.swap(false, std::sync::atomic::Ordering::SeqCst);
    if !other_icons && old.len() == found.len() && old.iter().zip(&found).all(|(o, (a, _))| o.name == a.name && o.parsing == a.parsing) {
        for (_, abs) in found {
            if !abs.is_null() {
                unsafe { ILFree(abs) };
            }
        }
        return;
    }
    // the icons known already, so an open Start menu doesn't lose them meanwhile
    for (a, _) in found.iter_mut() {
        if let Some(o) = old.iter().find(|o| o.parsing == a.parsing) {
            a.icon = o.icon;
        }
    }
    // Phase 1: names are searchable immediately.
    *APPS.lock().unwrap() = Some(found.iter().map(|(a, _)| a.clone()).collect());
    notify_ready();
    // Phase 2: icons.
    let mut apps: Vec<App> = Vec::with_capacity(found.len());
    for (mut a, abs) in found {
        if !abs.is_null() {
            a.icon = crate::appicons::index(&a.name, &a.parsing).or_else(|| crate::appicons::packaged(&a.parsing)).unwrap_or_else(|| icons::pidl_icon(abs));
            unsafe { ILFree(abs) };
        } else {
            a.icon = crate::appicons::index(&a.name, &a.parsing).or_else(|| crate::appicons::packaged(&a.parsing)).unwrap_or_else(|| icons::path_icon_sync(&a.parsing));
        }
        apps.push(a);
    }
    debug!("start: app icons ready after {:?}", t0.elapsed());
    *APPS.lock().unwrap() = Some(apps);
    // Pins may need the names/icons now available.
    unsafe { PostMessageW(taskbar::primary(), taskbar::WM_SHELL_CMD, 99, 0) };
    notify_ready();
}
/// Resolve a bare program name ("notepad", "cmd") the way the Run box does.
pub(crate) fn find_on_path(q: &str) -> Option<String> {
    if q.is_empty() || q.len() > 64 || !q.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c)) {
        return None;
    }
    let mut buf = [0u16; 520];
    let n = unsafe { SearchPathW(std::ptr::null(), wz(q).as_ptr(), wz(".exe").as_ptr(), buf.len() as u32, buf.as_mut_ptr(), std::ptr::null_mut()) };
    if n == 0 || n as usize >= buf.len() {
        return None;
    }
    let p = String::from_utf16_lossy(&buf[..n as usize]);
    p.to_ascii_lowercase().ends_with(".exe").then_some(p)
}

fn notify_ready() {
    let h = START_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h, WM_APPS_READY, 0, 0) };
    }
}
/// Every app, for other windows. The shell keeps the list; another process reads it now, which takes a while.
pub fn installed() -> Vec<App> {
    if !crate::app::is_shell() || apps().is_empty() {
        preload();
    }
    apps()
}
/// The apps read so far, without waiting for them.
pub fn known() -> Vec<App> {
    apps()
}
fn apps() -> Vec<App> {
    APPS.lock().unwrap().clone().unwrap_or_default()
}
pub fn app_name(parsing: &str) -> Option<String> {
    APPS.lock().unwrap().as_ref()?.iter().find(|a| a.parsing.eq_ignore_ascii_case(parsing)).map(|a| a.name.clone())
}
pub fn app_icon(parsing: &str) -> Option<HICON> {
    let idx = APPS.lock().unwrap().as_ref()?.iter().find(|a| a.parsing.eq_ignore_ascii_case(parsing)).map(|a| a.icon)?;
    if idx < 0 {
        return None;
    }
    let h = icons::icon_handle(idx, icons::Size::Large);
    if h == 0 {
        None
    } else {
        Some(h)
    }
}

fn parse_guid(s: &str) -> Option<GUID> {
    let s = s.trim_matches(|c| c == '{' || c == '}');
    let p: Vec<&str> = s.split('-').collect();
    if p.len() != 5 || p[3].len() != 4 || p[4].len() != 12 {
        return None;
    }
    let d1 = u32::from_str_radix(p[0], 16).ok()?;
    let d2 = u16::from_str_radix(p[1], 16).ok()?;
    let d3 = u16::from_str_radix(p[2], 16).ok()?;
    let mut d4 = [0u8; 8];
    let tail = format!("{}{}", p[3], p[4]);
    for (i, b) in d4.iter_mut().enumerate() {
        *b = u8::from_str_radix(&tail[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(guid(d1, d2, d3, d4))
}
pub fn known_folder_from_str(id: &str) -> Option<String> {
    known_folder(&parse_guid(id)?)
}

pub(crate) fn launch_target(parsing: &str) -> String {
    if parsing.contains(":\\") || parsing.starts_with("\\\\") || parsing.starts_with("shell:") || parsing.contains("://") {
        parsing.to_string()
    } else {
        format!("shell:AppsFolder\\{parsing}")
    }
}
/// The file system path behind an app entry, if any.
pub(crate) fn app_path(parsing: &str) -> Option<String> {
    if parsing.len() > 2 && parsing.as_bytes()[1] == b':' {
        return Some(parsing.to_string());
    }
    if parsing.starts_with('{') {
        let end = parsing.find('}')?;
        let base = known_folder_from_str(&parsing[1..end])?;
        return Some(join_path(&base, parsing[end + 1..].trim_start_matches('\\')));
    }
    None
}

// ------------------------------------------------------------------ run dialog

/// How many commands of Run are kept: as many as Windows keeps.
const RUN_KEPT: usize = 26;

/// What was run before, the last one first. The first time, what Windows' own Run had.
fn run_history() -> Vec<String> {
    let (list, imported) = {
        let c = crate::config::get();
        (c.run_history.clone(), c.run_imported)
    };
    if imported {
        return list;
    }
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\RunMRU";
    // a value for each letter, and the order of the letters; each one ends in "\1"
    let order = reg_get_string(HKEY_CURRENT_USER, KEY, "MRUList").unwrap_or_default();
    let mut all = list;
    for s in order.chars().filter_map(|l| reg_get_string(HKEY_CURRENT_USER, KEY, &l.to_string())) {
        let s = s.strip_suffix("\\1").unwrap_or(&s).trim();
        if !s.is_empty() && !all.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            all.push(s.to_string());
        }
    }
    all.truncate(RUN_KEPT);
    crate::config::update(|c| {
        c.run_history = all.clone();
        c.run_imported = true;
    });
    all
}

pub fn run_dialog() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, Ordering::SeqCst) {
        // there is one already: bring it to the front
        unsafe {
            let h = FindWindowW(wz("BS_Form").as_ptr(), wz(tr!("Run")).as_ptr());
            if h != 0 {
                SetForegroundWindow(h);
            }
        }
        return;
    }
    let fields = vec![Field::History { label: tr!("Open").into(), before: run_history() }];
    let answer = dialogs::form_in_corner(tr!("Run"), tr!("Type the name of a program, folder, document or Internet resource, and Rusty Explorer will open it for you."), fields, "OK");
    OPEN.store(false, Ordering::SeqCst);
    let Some(v) = answer else { return };
    let cmd = v[0].text().trim().to_string();
    if cmd.is_empty() {
        return;
    }
    crate::config::update(|c| {
        c.run_history.retain(|x| !x.eq_ignore_ascii_case(&cmd));
        c.run_history.insert(0, cmd.clone());
        c.run_history.truncate(RUN_KEPT);
    });
    let expanded = expand_env(&cmd);
    if taskbar::opens_control_panel(&expanded) {
        crate::cpanel::open_command(&expanded);
        return;
    }
    if crate::standin::of(&expanded).is_some() {
        taskbar::launch(&expanded);
        return;
    }
    if is_dir(&expanded) || expanded.starts_with("\\\\") && !expanded.contains('.') {
        if let Some(l) = crate::vfs::Loc::parse(&expanded) {
            crate::fm::open_window(l, None);
            return;
        }
    }
    if !run_command(0, &expanded) {
        dialogs::error(0, &tf!("Windows cannot find '{0}'. Make sure you typed the name correctly, and then try again.", cmd));
    }
}

// ------------------------------------------------------------------ start window

#[derive(Clone)]
enum Entry {
    App(App),
    Pin { path: String, name: String, icon: i32 },
    RunCmd(String),
    SearchFiles(String),
    SearchWeb(String),
    /// A plugin: opens the Plugins page of the Control Panel, where it is set up.
    Plugin { name: String, glyph: char },
}

impl Entry {
    fn name(&self) -> String {
        match self {
            Entry::App(a) => a.name.clone(),
            Entry::Pin { name, .. } => name.clone(),
            Entry::RunCmd(c) => tf!("Run \"{0}\"", c),
            Entry::SearchFiles(q) => tf!("Search files for \"{0}\"", q),
            Entry::SearchWeb(q) => tf!("Search the web for \"{0}\"", q),
            Entry::Plugin { name, .. } => tf!("{0} (Rusty Explorer plugin)", name),
        }
    }
    fn target(&self) -> Option<String> {
        match self {
            Entry::App(a) => Some(launch_target(&a.parsing)),
            Entry::Pin { path, .. } => Some(path.clone()),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hot {
    None,
    Search,
    List(usize),
    Pin(usize),
    Result(usize),
    User,
    Settings,
    Files,
    Power,
}

/// Settings that can be found by name.
const SETTINGS_PAGES: [(&str, &str); 8] = [("Display settings", "ms-settings:display"), ("Sound settings", "ms-settings:sound"), ("Wi-Fi settings", "ms-settings:network-wifi"), ("Bluetooth settings", "ms-settings:bluetooth"), ("Apps & features", "ms-settings:appsfeatures"), ("Windows Update", "ms-settings:windowsupdate"), ("Personalization", "ms-settings:personalization"), ("Default apps", "ms-settings:defaultapps")];

struct Start {
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    edit: HWND,
    brush: HBRUSH,
    apps: Vec<App>,
    pins: Vec<Entry>,
    results: Vec<Entry>,
    /// Nothing is called what was typed: the results are what is nearly called that.
    guessed: bool,
    sel: usize,
    hot: Hot,
    /// `hot` was chosen with the keys: it has a frame, and Enter opens it.
    keyboard: bool,
    /// Where the mouse was: a window that opens under it gets a move that isn't one.
    mouse_at: Option<POINT>,
    /// The first result that is shown, and how many fit.
    result_rows: usize,
    result_scroll: usize,
    rects: Vec<(RECT, Hot)>,
    list_scroll: gfx::VScroll,
    list_rect: RECT,
    query: String,
    /// The user's full name and picture, once they are read.
    user: Card,
}

pub fn is_open() -> bool {
    let h = START_HWND.load(std::sync::atomic::Ordering::SeqCst);
    h != 0 && unsafe { IsWindowVisible(h) } != 0
}

pub fn hide() {
    let h = START_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if h != 0 && unsafe { IsWindowVisible(h) } != 0 {
        slide::close(h);
        unsafe { ShowWindow(h, SW_HIDE) };
        taskbar::repaint_all();
    }
}

unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, parent: usize) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            let k = wp as u32;
            // the caret moves in what is typed, while the search box is what is chosen
            let caret = matches!(k, VK_LEFT | VK_RIGHT | VK_HOME | VK_END) && GetWindowTextLengthW(h) > 0;
            if caret && SendMessageW(parent as HWND, WM_IN_SEARCH, 0, 0) != 0 {
                return DefSubclassProc(h, msg, wp, lp);
            }
            if matches!(k, VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_RETURN | VK_ESCAPE | VK_PRIOR | VK_NEXT | VK_HOME | VK_END | VK_APPS) {
                PostMessageW(parent as HWND, WM_KEYCMD, wp, 0);
                return 0;
            }
        }
        WM_SYSKEYDOWN if wp as u32 == VK_F10 && key_down(VK_SHIFT) => {
            PostMessageW(parent as HWND, WM_KEYCMD, VK_APPS as usize, 0);
            return 0;
        }
        // (or the menu of the box opens too)
        WM_KEYUP if wp as u32 == VK_APPS => return 0,
        WM_CHAR if matches!(wp as u32, VK_TAB | VK_RETURN | VK_ESCAPE) => return 0,
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

/// With the keys: each press counts, however fast they come.
pub fn toggle_by_key(monitor: HMONITOR, search: bool) {
    HIDDEN_AT.with(|c| c.set(None));
    toggle(monitor, search);
}

pub fn toggle(monitor: HMONITOR, search: bool) {
    if is_open() {
        debug!("start: toggle -> hide");
        hide();
        return;
    }
    // A click on the Start button right after the menu auto-hid because that
    // same click deactivated it. Explicit hides (Win key, Esc) don't set this.
    if HIDDEN_AT.with(|c| c.take().is_some_and(|t| t.elapsed().as_millis() < 200)) {
        debug!("start: toggle ignored (just auto-hid)");
        return;
    }
    debug!("start: toggle -> show");
    SHOWN.with(|c| c.set(c.get().wrapping_add(1)));
    let ev = RESCAN.load(std::sync::atomic::Ordering::SeqCst);
    if ev != 0 {
        unsafe { SetEvent(ev) };
    }
    let mut h = START_HWND.load(std::sync::atomic::Ordering::SeqCst);
    if h == 0 {
        register_class::<Start>("BS_Start", CS_DBLCLKS, IDC_ARROW);
        let dpi = taskbar::monitor_dpi(monitor);
        let st = Start {
            dpi,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            edit: 0,
            brush: 0,
            apps: vec![],
            pins: vec![],
            results: vec![],
            guessed: false,
            sel: 0,
            hot: Hot::Search,
            keyboard: true,
            mouse_at: None,
            result_rows: 1,
            result_scroll: 0,
            rects: vec![],
            list_scroll: Default::default(),
            list_rect: RECT::default(),
            query: String::new(),
            user: (user_name(), None),
        };
        h = create_window(st, "BS_Start", tr!("Start"), WS_POPUP | WS_CLIPCHILDREN, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, 0, 0, 10, 10, 0);
        START_HWND.store(h, std::sync::atomic::Ordering::SeqCst);
    }
    if h == 0 {
        return;
    }
    let dpi = taskbar::monitor_dpi(monitor);
    let (w, hh) = (sc(760, dpi), sc(660, dpi));
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(monitor, &mut mi) };
    let wa = taskbar::usable_area(monitor);
    let _ = mi;
    let gap = sc(10, dpi);
    let (w, hh) = (w.min(wa.right - wa.left - 2 * gap), hh.min(wa.bottom - wa.top - 2 * gap));
    let (x, y) = taskbar::popup_origin(&taskbar::start_menu_anchor(monitor), w, hh, gap);
    unsafe {
        SendMessageW(h, WM_APP + 3, dpi as usize, 0);
        SetWindowPos(h, HWND_TOPMOST, x, y, w, hh, 0);
        let rgn = CreateRoundRectRgn(0, 0, w + 1, hh + 1, sc(16, dpi), sc(16, dpi));
        SetWindowRgn(h, rgn, 1);
        slide::open(h);
        ShowWindow(h, SW_SHOW);
        force_foreground(h);
        SendMessageW(h, WM_APP + 4, search as usize, 0);
    }
    taskbar::repaint_all();
}

impl Start {
    fn reload(&mut self) {
        self.apps = apps();
        let cfg = config::snapshot();
        self.pins = cfg
            .start_pins
            .iter()
            .map(|p| {
                let lower = p.to_ascii_lowercase();
                if let Some(parsing) = lower.strip_prefix("shell:appsfolder\\").map(|_| &p[17..]) {
                    if let Some(a) = self.apps.iter().find(|a| a.parsing.eq_ignore_ascii_case(parsing)) {
                        return Entry::Pin { path: p.clone(), name: a.name.clone(), icon: a.icon };
                    }
                }
                let name = if let Some(l) = crate::vfs::Loc::parse(p).filter(|_| is_dir(p)) { l.title() } else { split_ext(file_name(p)).0.to_string() };
                Entry::Pin { path: p.clone(), name, icon: icons::path_icon_sync(p) }
            })
            .collect();
        if self.pins.is_empty() && !self.apps.is_empty() {
            // First run: a few useful defaults.
            for want in ["File Explorer", "Settings", "Terminal", "Microsoft Edge", "Notepad", "Calculator", "Task Manager", "Snipping Tool", "Paint", "Photos"] {
                use crate::standin::{entry, App as Ours};
                // some by their id, as their names are translated
                let ours = match want {
                    "Notepad" => Some(Ours::Notepad),
                    "Calculator" => Some(Ours::Calculator),
                    "Snipping Tool" => Some(Ours::Snipping),
                    _ => None,
                };
                let called = |n: &str| self.apps.iter().find(|a| a.name.eq_ignore_ascii_case(n));
                let found = self
                    .apps
                    .iter()
                    .find(|a| want == "Settings" && taskbar::opens_settings(&a.parsing) || ours.is_some() && entry(&a.parsing) == ours)
                    .or_else(|| called(want))
                    // this Windows doesn't have it
                    .or_else(|| ours.and_then(|o| called(o.name())));
                if let Some(a) = found {
                    self.pins.push(Entry::Pin { path: launch_target(&a.parsing), name: a.name.clone(), icon: a.icon });
                }
            }
        }
    }
    fn search(&mut self) {
        let q = get_text(self.edit).trim().to_string();
        self.query = q.clone();
        self.results.clear();
        self.sel = 0;
        self.result_scroll = 0;
        self.hot = Hot::Search;
        self.keyboard = true;
        if q.is_empty() {
            return;
        }
        let ql = q.to_lowercase();
        let mut scored: Vec<(u32, &App)> = self
            .apps
            .iter()
            .filter_map(|a| {
                let n = a.name.to_lowercase();
                if n.starts_with(&ql) {
                    Some((0, a))
                } else if n.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&ql)) {
                    Some((1, a))
                } else if n.contains(&ql) {
                    Some((2, a))
                } else {
                    // acronym match ("vsc" -> Visual Studio Code)
                    let acro: String = n.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect();
                    if ql.len() >= 2 && acro.starts_with(&ql) {
                        Some((3, a))
                    } else {
                        None
                    }
                }
            })
            .collect();
        scored.sort_by_key(|(s, a)| (*s, a.name.len()));
        self.results = scored.into_iter().take(12).map(|(_, a)| Entry::App(a.clone())).collect();
        // Programs on the search path that the app list doesn't show (for example
        // when a package has no Start entry): "notepad" -> notepad.exe.
        if let Some(exe) = find_on_path(&q).filter(|_| crate::standin::of(&q).is_none()) {
            let stem = exe.rsplit('\\').next().unwrap_or(&exe).trim_end_matches(".exe").trim_end_matches(".EXE").to_string();
            let listed = self.results.iter().any(|e| match e {
                Entry::App(a) => a.name.eq_ignore_ascii_case(&stem) || app_path(&a.parsing).is_some_and(|p| p.eq_ignore_ascii_case(&exe)),
                _ => false,
            });
            if !listed {
                let mut name: String = stem.chars().take(1).flat_map(|c| c.to_uppercase()).collect();
                name.push_str(&stem[stem.chars().next().map_or(0, |c| c.len_utf8())..]);
                let icon = icons::path_icon_sync(&exe);
                let at = self.results.len().min(1);
                self.results.insert(at, Entry::Pin { path: exe, name, icon });
            }
        }
        // plugins have no program to find: their name leads to their settings
        for p in crate::plugins::plugins() {
            if p.m.name.to_lowercase().contains(&ql) || p.m.id.replace('-', "").contains(&ql.replace(' ', "")) {
                self.results.push(Entry::Plugin { name: p.m.name.clone(), glyph: p.m.glyph });
            }
        }
        // settings pages
        for (label, uri) in SETTINGS_PAGES {
            if label.to_lowercase().contains(&ql) {
                self.results.push(Entry::Pin { path: uri.into(), name: label.into(), icon: -1 });
            }
        }
        self.guessed = self.results.is_empty();
        if self.guessed {
            self.results = self.guesses(&q);
            self.guessed = !self.results.is_empty();
        }
        self.results.push(Entry::RunCmd(q.clone()));
        self.results.push(Entry::SearchFiles(q.clone()));
        self.results.push(Entry::SearchWeb(q));
    }
    /// What was meant, when nothing is called what was typed.
    fn guesses(&self, q: &str) -> Vec<Entry> {
        // paths, addresses and commands are what they are
        if !q.chars().all(|c| c.is_alphanumeric() || " -'&".contains(c)) {
            return vec![];
        }
        let apps = self.apps.iter().map(|a| (a.name.clone(), Entry::App(a.clone())));
        let pages = SETTINGS_PAGES.iter().map(|&(label, uri)| (label.to_string(), Entry::Pin { path: uri.into(), name: label.into(), icon: -1 }));
        let plugins = crate::plugins::plugins();
        let plugins = plugins.iter().map(|p| (p.m.name.clone(), Entry::Plugin { name: p.m.name.clone(), glyph: p.m.glyph }));
        let mut v: Vec<(usize, usize, Entry)> = apps.chain(pages).chain(plugins).filter_map(|(name, e)| Some((crate::typo::distance(q, &name)?, name.len(), e))).collect();
        v.sort_by_key(|x| (x.0, x.1));
        v.into_iter().take(5).map(|x| x.2).collect()
    }
    fn activate(&mut self, hwnd: HWND, e: &Entry, admin: bool) {
        slide::close(hwnd);
        unsafe { ShowWindow(hwnd, SW_HIDE) };
        taskbar::repaint_all();
        match e {
            Entry::App(_) | Entry::Pin { .. } => {
                let t = e.target().unwrap_or_default();
                if let Some((_, exe, args)) = crate::standin::command(&t).filter(|_| admin) {
                    taskbar::launch_admin(&exe, &args, None);
                } else if admin {
                    let real = match e {
                        Entry::App(a) => app_path(&a.parsing).unwrap_or(t.clone()),
                        _ => t.clone(),
                    };
                    taskbar::launch_admin(&real, "", None);
                } else if is_dir(&t) || t.starts_with("shell:") && !t.to_ascii_lowercase().starts_with("shell:appsfolder") {
                    match crate::vfs::Loc::parse(&t) {
                        Some(l) => crate::fm::open_window(l, None),
                        None => taskbar::launch(&t),
                    }
                } else {
                    taskbar::launch(&t);
                }
            }
            Entry::Plugin { .. } => crate::cpanel::open_own("Plugins"),
            Entry::RunCmd(c) if taskbar::opens_control_panel(c) => crate::cpanel::open_command(c),
            Entry::RunCmd(c) if crate::standin::of(c).is_some() => taskbar::launch(c),
            Entry::RunCmd(c) => {
                if !run_command(0, &expand_env(c)) {
                    dialogs::error(0, &tf!("Windows cannot find '{0}'.", c));
                }
            }
            Entry::SearchFiles(q) => {
                let base = known_folder(&folders::PROFILE).unwrap_or_else(|| "C:\\".into());
                crate::fm::open_window(crate::vfs::Loc::Search(Box::new(crate::vfs::Loc::Local(base)), q.clone()), None);
            }
            Entry::SearchWeb(q) => {
                let enc: String = q.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                shell_exec(0, &format!("https://www.bing.com/search?q={enc}"), "", None, None);
            }
        }
    }
    fn entry_for(&self, h: Hot) -> Option<Entry> {
        match h {
            Hot::List(i) => self.apps.get(i).cloned().map(Entry::App),
            Hot::Pin(i) => self.pins.get(i).cloned(),
            Hot::Result(i) => self.results.get(i).cloned(),
            _ => None,
        }
    }
    fn context(&mut self, hwnd: HWND, h: Hot) {
        let Some(e) = self.entry_for(h) else { return };
        let Some(target) = e.target() else { return };
        let path = match &e {
            Entry::App(a) => app_path(&a.parsing),
            Entry::Pin { path, .. } => Some(path.clone()).filter(|p| path_exists(p)),
            _ => None,
        };
        let cfg = config::snapshot();
        let start_pinned = cfg.start_pins.iter().any(|p| p.eq_ignore_ascii_case(&target)) || matches!(h, Hot::Pin(_));
        let tb_pinned = cfg.pinned.iter().any(|p| p.eq_ignore_ascii_case(&target));
        let m = Menu::new();
        m.item(1, tr!("Open")).item(2, tr!("Run as administrator")).sep();
        m.item(3, if start_pinned { tr!("Unpin from Start") } else { tr!("Pin to Start") });
        m.item(4, if tb_pinned { tr!("Unpin from taskbar") } else { tr!("Pin to taskbar") });
        if let Hot::Pin(i) = h {
            m.item_if(7, tr!("Move to front"), i > 0);
        }
        if path.is_some() {
            m.sep().item(5, tr!("Open file location"));
        }
        m.item(6, tr!("Uninstall..."));
        let p = self.menu_place(hwnd, h);
        let id = m.show(hwnd, p.x, p.y);
        match id {
            1 => self.activate(hwnd, &e, false),
            2 => self.activate(hwnd, &e, true),
            3 => {
                let cur: Vec<String> = self.pins.iter().filter_map(|p| p.target()).collect();
                config::update(|c| {
                    if c.start_pins.is_empty() {
                        c.start_pins = cur.clone();
                    }
                    if start_pinned {
                        c.start_pins.retain(|p| !p.eq_ignore_ascii_case(&target));
                    } else {
                        c.start_pins.push(target.clone());
                    }
                });
                self.reload();
            }
            4 => config::update(|c| {
                if tb_pinned {
                    c.pinned.retain(|p| !p.eq_ignore_ascii_case(&target));
                } else {
                    c.pinned.push(target.clone());
                }
            }),
            5 => {
                if let Some(p) = path {
                    slide::close(hwnd);
                    unsafe { ShowWindow(hwnd, SW_HIDE) };
                    if let Some(par) = parent_path(&p) {
                        crate::fm::open_window(crate::vfs::Loc::Local(par), Some(file_name(&p).to_string()));
                    }
                }
            }
            6 => {
                slide::close(hwnd);
                unsafe { ShowWindow(hwnd, SW_HIDE) };
                taskbar::launch("ms-settings:appsfeatures");
            }
            7 => {
                if let Hot::Pin(i) = h {
                    let mut cur: Vec<String> = self.pins.iter().filter_map(|p| p.target()).collect();
                    let it = cur.remove(i);
                    cur.insert(0, it);
                    config::update(|c| c.start_pins = cur.clone());
                    self.reload();
                }
            }
            _ => {}
        }
        invalidate(hwnd);
    }
    fn power_menu(&mut self, hwnd: HWND) {
        // in the order and with the icons of Windows' Start, which hides some of them
        let items = [
            (1, tr!("Lock"), g::LOCK),
            (2, tr!("Sign out"), g::SIGNOUT),
            (3, tr!("Sleep"), g::SLEEP),
            (4, tr!("Hibernate"), g::HIBERNATE),
            (6, tr!("Shut down"), g::POWER),
            (5, tr!("Restart"), g::RESTART),
        ];
        let hibernate = crate::cpanel::can_hibernate();
        let items = items.iter().filter(|x| x.0 != 4 || hibernate).map(|x| PItem::new(x.0, x.1, Icon::Glyph(x.2))).collect();
        let p = self.menu_place(hwnd, Hot::Power);
        let id = popmenu::track_large(hwnd, p.x, p.y, items).unwrap_or(0);
        if id != 0 {
            slide::close(hwnd);
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
        match id {
            1 => shell::power(Power::Lock),
            2 => shell::power(Power::SignOut),
            3 => shell::power(Power::Sleep),
            4 => shell::power(Power::Hibernate),
            5 => shell::power(Power::Restart),
            6 => shell::power(Power::Shutdown),
            _ => {}
        }
    }
    fn draw_icon(&self, dc: HDC, icon: i32, glyph: char, r: &RECT, big: bool) {
        let t = gfx::theme();
        let size = if big { icons::Size::Large } else { icons::Size::Small };
        if icon >= 0 {
            icons::draw_centered(dc, icon, r, size);
        } else {
            gfx::glyph(dc, if big { self.fonts.icon_lg } else { self.fonts.icon }, glyph, r, t.accent);
        }
    }
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        let s = |v| sc(v, self.dpi);
        let bg = if t.dark { gfx::rgb(32, 32, 32) } else { gfx::rgb(243, 243, 243) };
        gfx::fill(dc, r, bg);
        gfx::round_frame(dc, &gfx::rc(0, 0, r.right, r.bottom), s(8), t.border);
        self.rects.clear();
        let hot = self.hot;
        // search box
        let sr = gfx::rc(s(20), s(18), r.right - s(20), s(54));
        gfx::round_fill(dc, &sr, s(18), t.input);
        gfx::round_frame(dc, &sr, s(18), t.accent);
        gfx::glyph(dc, self.fonts.icon, g::SEARCH, &gfx::rcw(sr.left + s(8), sr.top, s(30), gfx::height(&sr)), t.dim);
        let bottom_h = s(60);
        let content = gfx::rc(s(12), s(68), r.right - s(12), r.bottom - bottom_h);
        if !self.query.is_empty() {
            gfx::label(dc, if self.guessed { tr!("Did you mean") } else { tr!("Best matches") }, &gfx::rc(content.left + s(12), content.top, content.right, content.top + s(28)), t.dim, self.fonts.bold);
            let rh = s(40);
            self.result_rows = ((content.bottom - content.top - s(32)) / rh).max(1) as usize;
            for (i, e) in self.results.iter().enumerate().skip(self.result_scroll) {
                let y = content.top + s(32) + (i - self.result_scroll) as i32 * rh;
                if y + rh > content.bottom {
                    break;
                }
                let rr = gfx::rc(content.left, y, content.right, y + rh - s(2));
                if self.sel == i {
                    gfx::round_fill(dc, &rr, s(4), if hot == Hot::Result(i) { t.sel_hover } else { t.sel });
                } else if hot == Hot::Result(i) {
                    gfx::round_fill(dc, &rr, s(4), t.hover);
                }
                let ir = gfx::rcw(rr.left + s(8), rr.top, s(32), gfx::height(&rr));
                let (icon, glyph) = match e {
                    Entry::App(a) => (a.icon, g::APPS),
                    Entry::Pin { icon, .. } => (*icon, g::SETTINGS),
                    Entry::RunCmd(_) => (-1, g::RUN),
                    Entry::SearchFiles(_) => (-1, g::SEARCH),
                    Entry::SearchWeb(_) => (-1, g::GLOBE),
                    Entry::Plugin { glyph, .. } => (-1, *glyph),
                };
                self.draw_icon(dc, icon, glyph, &ir, false);
                gfx::label(dc, &e.name(), &gfx::rc(ir.right + s(10), rr.top, rr.right - s(10), rr.bottom), t.text, self.fonts.ui);
                self.rects.push((rr, Hot::Result(i)));
            }
        } else {
            // all apps (left)
            let lw = s(290);
            let lr = gfx::rc(content.left, content.top, content.left + lw, content.bottom);
            gfx::label(dc, tr!("All apps"), &gfx::rc(lr.left + s(12), lr.top, lr.right, lr.top + s(28)), t.text, self.fonts.bold);
            let list = gfx::rc(lr.left, lr.top + s(32), lr.right, lr.bottom);
            self.list_rect = list;
            let rh = s(36);
            self.list_scroll.set(self.apps.len() as i32 * rh + s(4), gfx::height(&list));
            unsafe {
                let sv = SaveDC(dc);
                IntersectClipRect(dc, list.left, list.top, list.right, list.bottom);
                if self.apps.is_empty() {
                    gfx::text(dc, tr!("Loading apps…"), &list, t.dim, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_TOP);
                }
                let first = (self.list_scroll.pos / rh).max(0) as usize;
                let mut last_letter = None;
                for i in first..self.apps.len() {
                    let y = list.top + i as i32 * rh - self.list_scroll.pos;
                    if y > list.bottom {
                        break;
                    }
                    let a = &self.apps[i];
                    let rr = gfx::rc(list.left, y, list.right - s(10), y + rh - s(2));
                    if hot == Hot::List(i) {
                        gfx::round_fill(dc, &rr, s(4), t.hover);
                    }
                    let letter = a.name.chars().next().map(|c| c.to_ascii_uppercase());
                    let _ = last_letter.replace(letter);
                    let ir = gfx::rcw(rr.left + s(8), rr.top, s(24), gfx::height(&rr));
                    self.draw_icon(dc, a.icon, g::APPS, &ir, false);
                    gfx::label(dc, &a.name, &gfx::rc(ir.right + s(10), rr.top, rr.right - s(6), rr.bottom), t.text, self.fonts.ui);
                    self.rects.push((rr, Hot::List(i)));
                }
                self.list_scroll.draw(dc, &gfx::rc(list.right - s(8), list.top, list.right, list.bottom), &t, self.dpi);
                RestoreDC(dc, sv);
            }
            // pins (right)
            let pr = gfx::rc(lr.right + s(16), content.top, content.right, content.bottom);
            gfx::label(dc, tr!("Pinned"), &gfx::rc(pr.left + s(8), pr.top, pr.right, pr.top + s(28)), t.text, self.fonts.bold);
            let cols = 4;
            let cw = (gfx::width(&pr)) / cols;
            let ch = s(92);
            for (i, e) in self.pins.iter().enumerate() {
                let (x, y) = (pr.left + (i as i32 % cols) * cw, pr.top + s(34) + (i as i32 / cols) * ch);
                if y + ch > pr.bottom {
                    break;
                }
                let cr = gfx::rcw(x + s(2), y, cw - s(4), ch - s(4));
                if hot == Hot::Pin(i) {
                    gfx::round_fill(dc, &cr, s(6), t.hover);
                }
                let (icon, name) = match e {
                    Entry::Pin { icon, name, .. } => (*icon, name.clone()),
                    _ => (-1, e.name()),
                };
                let ir = gfx::rcw(cr.left, cr.top + s(10), gfx::width(&cr), s(36));
                self.draw_icon(dc, icon, g::APPS, &ir, true);
                gfx::text(dc, &name, &gfx::rc(cr.left + s(4), ir.bottom + s(6), cr.right - s(4), cr.bottom - s(2)), t.text, self.fonts.small, DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL | DT_NOPREFIX);
                self.rects.push((cr, Hot::Pin(i)));
            }
            if self.pins.is_empty() {
                gfx::text(dc, tr!("Right-click an app and choose Pin to Start."), &gfx::rc(pr.left + s(8), pr.top + s(40), pr.right, pr.top + s(80)), t.dim, self.fonts.ui, DT_WORDBREAK);
            }
        }
        // bottom bar
        let br = gfx::rc(0, r.bottom - bottom_h, r.right, r.bottom);
        gfx::fill(dc, &gfx::rc(1, br.top, r.right - 1, r.bottom - 1), if t.dark { gfx::rgb(26, 26, 26) } else { gfx::rgb(234, 234, 234) });
        gfx::hline(dc, 0, r.right, br.top, t.border);
        // as wide as the name needs, up to the buttons
        let wide = (s(56) + gfx::measure(dc, self.fonts.ui, &self.user.0)).max(s(236)).min(r.right - s(24) - s(140) - s(24));
        let ur = gfx::rc(s(24), br.top + s(10), s(24) + wide, br.bottom - s(10));
        if hot == Hot::User {
            gfx::round_fill(dc, &ur, s(4), t.hover);
        }
        let face = gfx::rcw(ur.left + s(4), ur.top, s(32), gfx::height(&ur));
        match &self.user.1 {
            Some(p) => crate::thumbs::draw_in(dc, p, &face, false),
            None => gfx::glyph(dc, self.fonts.icon_lg, g::USER, &face, t.text),
        }
        gfx::label(dc, &self.user.0, &gfx::rc(ur.left + s(44), ur.top, ur.right, ur.bottom), t.text, self.fonts.ui);
        self.rects.push((ur, Hot::User));
        let bw = s(40);
        let mut x = r.right - s(24) - bw;
        for (h, gl) in [(Hot::Power, g::POWER), (Hot::Settings, g::SETTINGS), (Hot::Files, g::FOLDER)] {
            let rr = gfx::rc(x, br.top + s(10), x + bw, br.bottom - s(10));
            if hot == h {
                gfx::round_fill(dc, &rr, s(4), t.hover);
            }
            gfx::glyph(dc, self.fonts.icon, gl, &rr, t.text);
            self.rects.push((rr, h));
            x -= bw + s(4);
        }
        // (the search box has its caret)
        if let Some((rr, _)) = self.rects.iter().find(|(_, h)| self.keyboard && *h == self.hot) {
            gfx::round_frame(dc, rr, s(4), t.accent);
            gfx::round_frame(dc, &gfx::inflate(rr, -1, -1), s(4), t.accent);
        }
    }
    fn hit(&self, x: i32, y: i32) -> Hot {
        self.rects.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, h)| *h).unwrap_or(Hot::None)
    }
    fn choose(&mut self, hwnd: HWND, h: Hot, admin: bool) {
        match h {
            Hot::List(_) | Hot::Pin(_) | Hot::Result(_) => {
                if let Some(e) = self.entry_for(h) {
                    self.activate(hwnd, &e, admin);
                }
            }
            Hot::User => {
                let p = self.menu_place(hwnd, h);
                hide();
                let m = Menu::new();
                m.item(1, tr!("Open my folder")).item(2, tr!("Change account settings")).sep().item(3, tr!("Lock")).item(4, tr!("Sign out"));
                match m.show(taskbar::primary(), p.x, p.y) {
                    1 => {
                        if let Some(p) = known_folder(&folders::PROFILE) {
                            crate::fm::open_window(crate::vfs::Loc::Local(p), None)
                        }
                    }
                    2 => taskbar::launch("ms-settings:accounts"),
                    3 => shell::power(Power::Lock),
                    4 => shell::power(Power::SignOut),
                    _ => {}
                }
            }
            Hot::Settings => {
                hide();
                crate::cpanel::open(None);
            }
            Hot::Files => {
                hide();
                crate::fm::open_window(crate::fm::start_loc(), None);
            }
            Hot::Power => self.power_menu(hwnd),
            Hot::Search | Hot::None => {}
        }
    }
    fn name_of(&self, h: Hot) -> String {
        match h {
            Hot::List(i) => self.apps.get(i).map(|a| a.name.clone()).unwrap_or_default(),
            Hot::Pin(i) => self.pins.get(i).map(|e| e.name()).unwrap_or_default(),
            Hot::Result(i) => self.results.get(i).map(|e| e.name()).unwrap_or_default(),
            Hot::User => self.user.0.clone(),
            Hot::Settings => tr!("Settings").into(),
            Hot::Files => tr!("File Explorer").into(),
            Hot::Power => tr!("Power").into(),
            Hot::Search | Hot::None => String::new(),
        }
    }
    fn reader_key(&self, h: Hot) -> usize {
        crate::reader::key(&format!("{h:?} {}", self.name_of(h)))
    }
    /// For screen readers (the search box is a window of its own, which Windows describes).
    fn reader_items(&self) -> Vec<crate::reader::Item> {
        self.rects.iter().filter(|(_, h)| !matches!(h, Hot::Search | Hot::None)).map(|&(rect, h)| {
            let listed = matches!(h, Hot::List(_) | Hot::Pin(_) | Hot::Result(_));
            let on = self.keyboard && self.hot == h;
            crate::reader::Item { key: self.reader_key(h), name: self.name_of(h), role: if listed { crate::reader::LIST_ITEM } else { crate::reader::BUTTON }, rect, pressed: false, toggle: false, focused: on, selected: on && listed, invoke: true }
        }).collect()
    }
    fn select(&mut self, h: Hot) {
        self.keyboard = true;
        self.hot = h;
        if let Hot::Result(i) = h {
            self.sel = i;
            self.result_scroll = self.result_scroll.min(i).max((i + 1).saturating_sub(self.result_rows));
        }
        if let Hot::List(i) = h {
            let rh = sc(36, self.dpi);
            self.list_scroll.ensure_visible(i as i32 * rh, (i as i32 + 1) * rh);
        }
    }
    /// Where a menu opens: at the mouse, or at what the keys chose.
    fn menu_place(&self, hwnd: HWND, h: Hot) -> POINT {
        match self.rects.iter().find(|(_, x)| self.keyboard && *x == h) {
            Some((r, _)) => {
                let mut p = POINT { x: r.left + sc(12, self.dpi), y: r.bottom };
                unsafe { ClientToScreen(hwnd, &mut p) };
                p
            }
            None => cursor_pos(),
        }
    }
    /// The app of the list (or the pin) at the height of this one.
    fn across(&self, from: Hot, list: bool) -> Option<Hot> {
        let y = self.rects.iter().find(|(_, h)| *h == from).map_or(0, |(r, _)| r.top + r.bottom);
        let there = self.rects.iter().filter(|(_, h)| if list { matches!(h, Hot::List(_)) } else { matches!(h, Hot::Pin(i) if i % 4 == 0) });
        there.min_by_key(|(r, _)| (r.top + r.bottom - y).abs()).map(|x| x.1)
    }
    fn key(&mut self, hwnd: HWND, key: u32) {
        if !self.keyboard {
            // the mouse was the last one: from the search box again
            self.hot = Hot::Search;
            self.keyboard = true;
        }
        let searching = !self.query.is_empty();
        if key == VK_ESCAPE {
            if searching {
                set_text(self.edit, "");
                self.select(Hot::Search);
            } else {
                hide();
            }
            return;
        }
        if key == VK_RETURN {
            let h = if self.hot == Hot::Search && searching { Hot::Result(self.sel) } else { self.hot };
            self.choose(hwnd, h, key_down(VK_CONTROL) && key_down(VK_SHIFT));
            return;
        }
        if key == VK_APPS {
            let h = if self.hot == Hot::Search && searching { Hot::Result(self.sel) } else { self.hot };
            self.context(hwnd, h);
            return;
        }
        let bottom = [Hot::User, Hot::Files, Hot::Settings, Hot::Power];
        let areas = if searching {
            vec![Hot::Search, Hot::Result(self.sel.min(self.results.len().saturating_sub(1))), Hot::User]
        } else {
            let mut v = vec![Hot::Search];
            if !self.apps.is_empty() { v.push(Hot::List(0)); }
            if !self.pins.is_empty() { v.push(Hot::Pin(0)); }
            v.push(Hot::User);
            v
        };
        if key == VK_TAB {
            let area = match self.hot {
                Hot::List(_) => areas.iter().position(|h| matches!(h, Hot::List(_))),
                Hot::Pin(_) => areas.iter().position(|h| matches!(h, Hot::Pin(_))),
                Hot::Result(_) => areas.iter().position(|h| matches!(h, Hot::Result(_))),
                Hot::User | Hot::Files | Hot::Settings | Hot::Power => Some(areas.len() - 1),
                _ => Some(0),
            }.unwrap_or(0);
            let next = if key_down(VK_SHIFT) { (area + areas.len() - 1) % areas.len() } else { (area + 1) % areas.len() };
            self.select(areas[next]);
            return;
        }
        let next = match self.hot {
            Hot::Search if searching => match key {
                // (the first one is chosen already)
                VK_DOWN => Some(Hot::Result((self.sel + 1).min(self.results.len().saturating_sub(1)))),
                VK_NEXT => Some(Hot::Result(self.results.len().saturating_sub(1))),
                _ => None,
            },
            Hot::Search => match key {
                VK_DOWN => Some(if self.pins.is_empty() { Hot::List(0) } else { Hot::Pin(0) }),
                _ => None,
            },
            Hot::Result(i) => match key {
                VK_DOWN => Some(Hot::Result((i + 1).min(self.results.len().saturating_sub(1)))),
                VK_UP if i == 0 => Some(Hot::Search),
                VK_UP => Some(Hot::Result(i - 1)),
                VK_NEXT | VK_END => Some(Hot::Result(self.results.len().saturating_sub(1))),
                VK_PRIOR | VK_HOME => Some(Hot::Result(0)),
                _ => None,
            },
            Hot::List(i) => match key {
                VK_DOWN => Some(Hot::List((i + 1).min(self.apps.len().saturating_sub(1)))),
                VK_UP if i == 0 => Some(Hot::Search),
                VK_UP => Some(Hot::List(i - 1)),
                VK_NEXT => Some(Hot::List((i + (self.list_scroll.view / sc(36, self.dpi)).max(1) as usize).min(self.apps.len().saturating_sub(1)))),
                VK_PRIOR => Some(Hot::List(i.saturating_sub((self.list_scroll.view / sc(36, self.dpi)).max(1) as usize))),
                VK_HOME => Some(Hot::List(0)),
                VK_END => Some(Hot::List(self.apps.len().saturating_sub(1))),
                VK_RIGHT => self.across(self.hot, false),
                _ => None,
            },
            Hot::Pin(i) => match key {
                VK_LEFT if i % 4 == 0 => self.across(self.hot, true),
                VK_LEFT => Some(Hot::Pin(i - 1)),
                VK_RIGHT => Some(Hot::Pin((i + 1).min(self.pins.len().saturating_sub(1)))),
                // from the last row to the buttons below
                VK_DOWN if i / 4 == self.pins.len().saturating_sub(1) / 4 => Some(Hot::User),
                VK_DOWN => Some(Hot::Pin((i + 4).min(self.pins.len().saturating_sub(1)))),
                VK_UP if i < 4 => Some(Hot::Search),
                VK_UP => Some(Hot::Pin(i - 4)),
                VK_HOME => Some(Hot::Pin(0)),
                VK_END => Some(Hot::Pin(self.pins.len().saturating_sub(1))),
                _ => None,
            },
            Hot::User | Hot::Files | Hot::Settings | Hot::Power => {
                let i = bottom.iter().position(|h| *h == self.hot).unwrap_or(0);
                match key {
                    VK_UP if searching => Some(Hot::Result(self.sel)),
                    VK_UP => Some(if self.pins.is_empty() { Hot::List(0) } else { Hot::Pin(0) }),
                    VK_LEFT => Some(bottom[i.saturating_sub(1)]),
                    VK_RIGHT => Some(bottom[(i + 1).min(bottom.len() - 1)]),
                    VK_HOME => Some(bottom[0]),
                    VK_END => Some(bottom[bottom.len() - 1]),
                    _ => None,
                }
            }
            Hot::None => None,
        };
        if let Some(h) = next {
            // (nothing there: a list that isn't read yet)
            if !matches!(h, Hot::List(_) if self.apps.is_empty()) && !matches!(h, Hot::Pin(_) if self.pins.is_empty()) && !matches!(h, Hot::Result(_) if self.results.is_empty()) {
                self.select(h);
            }
        }
    }
}

impl Wnd for Start {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            crate::reader::WM_GETOBJECT if crate::reader::wants(lp) => crate::reader::get_object(hwnd, wp, lp, tr!("Start"), self.reader_items()),
            crate::reader::WM_INVOKE | crate::reader::WM_SELECT => {
                if let Some(h) = self.rects.iter().map(|x| x.1).find(|&h| self.reader_key(h) == wp) {
                    if msg == crate::reader::WM_INVOKE { self.choose(hwnd, h, false); } else {
                        self.select(h);
                        unsafe { SetFocus(self.edit) };
                        invalidate(hwnd);
                    }
                }
                Some(0)
            }
            WM_DESTROY => { crate::reader::forget(hwnd); None }
            WM_CREATE => unsafe {
                self.edit = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | WS_VISIBLE | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, ID_SEARCH as isize, hinst(), std::ptr::null_mut());
                gfx::center_edit(self.edit);
                SetWindowSubclass(self.edit, edit_proc, ID_SEARCH, hwnd as usize);
                SendMessageW(self.edit, EM_SETCUEBANNER, 1, wz(tr!("Type here to search apps, settings, files and commands")).as_ptr() as isize);
                self.brush = CreateSolidBrush(gfx::theme().input);
                self.reload();
                Some(0)
            },
            m if m == WM_APP + 3 => {
                let dpi = wp as u32;
                if dpi != self.dpi {
                    self.dpi = dpi;
                    self.fonts = Fonts::new(dpi);
                }
                unsafe {
                    SendMessageW(self.edit, WM_SETFONT, self.fonts.ui as usize, 0);
                    DeleteObject(self.brush);
                    self.brush = CreateSolidBrush(gfx::theme().input);
                }
                self.reload();
                set_text(self.edit, "");
                self.query.clear();
                self.results.clear();
                self.list_scroll.pos = 0;
                self.hot = Hot::Search;
                self.keyboard = true;
                self.mouse_at = None;
                self.result_scroll = 0;
                // (again each time: they may have changed)
                let px = sc(28, dpi);
                std::thread::spawn(move || post_box(hwnd, WM_USER_CARD, 0, crate::cpanel::user_card(px)));
                Some(0)
            }
            WM_USER_CARD => {
                self.user = *unsafe { take_box::<Card>(lp) };
                invalidate(hwnd);
                Some(0)
            }
            m if m == WM_APP + 4 => {
                unsafe { SetFocus(self.edit) };
                Some(0)
            }
            WM_APPS_READY => {
                self.reload();
                if !self.query.is_empty() {
                    self.search();
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_SIZE => {
                let r = client_rect(hwnd);
                let s = |v| sc(v, self.dpi);
                let eh = s(22);
                unsafe { MoveWindow(self.edit, s(56), s(18) + (s(36) - eh) / 2, r.right - s(96), eh, 1) };
                Some(0)
            }
            WM_PAINT => {
                unsafe {
                    let mut ps: PAINTSTRUCT = zeroed();
                    let wdc = BeginPaint(hwnd, &mut ps);
                    let r = client_rect(hwnd);
                    let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
                    self.draw(dc, &r);
                    if crate::reader::requested(hwnd) { crate::reader::update(hwnd, tr!("Start"), self.reader_items()); }
                    self.bb.present(wdc, &ps.rcPaint);
                    EndPaint(hwnd, &ps);
                }
                Some(0)
            }
            slide::WM_PICTURE => {
                let dc = wp as HDC;
                let r = client_rect(hwnd);
                self.draw(dc, &r);
                let er = window_rect(self.edit);
                let wr = window_rect(hwnd);
                let box_at = gfx::rc(er.left - wr.left, er.top - wr.top, er.right - wr.left, er.bottom - wr.top);
                let typed = get_text(self.edit);
                let t = gfx::theme();
                gfx::label(dc, if typed.is_empty() { tr!("Type here to search apps, settings, files and commands") } else { &typed }, &box_at, if typed.is_empty() { t.dim } else { t.text }, self.fonts.ui);
                Some(0)
            }
            slide::WM_ARRIVED => { slide::arrived(hwnd); Some(0) }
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
                    self.search();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_IN_SEARCH => Some((!self.keyboard || self.hot == Hot::Search) as LRESULT),
            WM_KEYCMD => {
                self.key(hwnd, wp as u32);
                invalidate(hwnd);
                Some(0)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                let p = POINT { x: x_of(lp), y: y_of(lp) };
                if self.mouse_at == Some(p) {
                    return Some(0);
                }
                if self.mouse_at.replace(p).is_none() && self.keyboard {
                    return Some(0);
                }
                let h = self.hit(p.x, p.y);
                if h != self.hot || self.keyboard {
                    self.keyboard = false;
                    self.hot = h;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if !self.keyboard {
                    self.hot = Hot::None;
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                let h = self.hit(x_of(lp), y_of(lp));
                self.keyboard = false;
                self.choose(hwnd, h, false);
                Some(0)
            }
            WM_RBUTTONUP => {
                let h = self.hit(x_of(lp), y_of(lp));
                self.keyboard = false;
                self.context(hwnd, h);
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                self.list_scroll.by(-d * sc(108, self.dpi) / 120);
                invalidate(hwnd);
                Some(0)
            }
            WM_ACTIVATE => {
                if loword(wp) == 0 && unsafe { IsWindowVisible(hwnd) } != 0 && !crate::app::test_mode() {
                    // Deactivated (clicked elsewhere): hide unless a menu of ours took focus.
                    let fg = lp as HWND;
                    if fg == 0 || window_pid(fg) != unsafe { GetCurrentProcessId() } || class_name(fg) != "#32768" {
                        unsafe { PostMessageW(hwnd, WM_APP + 5, SHOWN.with(|c| c.get()), 0) };
                    }
                }
                None
            }
            m if m == WM_APP + 5 => {
                let fg = unsafe { GetForegroundWindow() };
                if wp == SHOWN.with(|c| c.get()) && fg != hwnd && unsafe { IsWindowVisible(hwnd) } != 0 {
                    hide();
                    HIDDEN_AT.with(|c| c.set(Some(std::time::Instant::now())));
                }
                Some(0)
            }
            app_cfg if app_cfg == crate::app::WM_APP_CONFIG => {
                self.reload();
                invalidate(hwnd);
                Some(0)
            }
            WM_CLOSE => {
                hide();
                Some(0)
            }
            _ => None,
        }
    }
}
