//! The taskbar: one window per monitor ("Shell_TrayWnd" on the primary one,
//! "Shell_SecondaryTrayWnd" elsewhere). Tracks top level windows through the
//! shell hook, groups them by application with pinned apps first, hosts the
//! notification area (tray icons from other processes), the built-in network /
//! volume / battery / clock widgets, notifications and the Start button.
//! Everything shell-wide runs on this (the main) thread.
use crate::app;
use crate::config::{self, Config};
use crate::flyouts;
use crate::gfx::{self, g, rgb, sc, Fonts};
use crate::notify::{self, Notification};
use crate::popmenu::{Icon, PItem};
use crate::preview;
use crate::shell;
use crate::startmenu;
use crate::sys::*;
use crate::sysinfo::{self, Net};
use crate::tooltip;
use crate::tray::{self, Tray, TrayEvent};
use crate::util::*;
use core::ffi::c_void;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;

pub const CLASS_PRIMARY: &str = "Shell_TrayWnd";
pub const CLASS_SECONDARY: &str = "Shell_SecondaryTrayWnd";
/// Commands from the hotkey thread and other modules (wparam = Cmd as usize).
pub const WM_SHELL_CMD: u32 = WM_APP + 50;
const WM_FOCUS_SHORTCUT: u32 = WM_APP + 52;
const WM_NUMBER_MENU: u32 = WM_APP + 53;
const WM_ICON_READY: u32 = WM_APP + 51;
const T_CLOCK: usize = 1;
const T_STATUS: usize = 2;
const T_SYNC: usize = 3;
const T_AUTOHIDE: usize = 4;
const T_WORKAREA: usize = 5;
const T_PREVIEW: usize = 6;
/// How long a button waits to show its previews while the mouse goes over it to those of another.
const AIM_MS: u32 = 250;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(usize)]
pub enum Cmd {
    ToggleStart = 1,
    Explorer,
    Run,
    ShowDesktop,
    MinimizeAll,
    Settings,
    SnapLeft,
    SnapRight,
    Maximize,
    RestoreDown,
    QuickMenu,
    ScreenClip,
    TaskMgr,
    Search,
    NotificationCenter,
    Activate1,
    // Activate1..Activate1+8 are Win+1..9; keep new commands clear of that range.
    SnapLayouts = 40,
    QuickSettings = 41,
    Calculator = 42,
    /// Win+Space, with Shift, and the Win key let go after it.
    NextInput = 43,
    PrevInput = 44,
    InputDone = 45,
    /// Our own tools (hotkeys.rs).
    Palette = 46,
    PickColor = 47,
    OnTop = 48,
    Calendar = 49,
    Emoji = 50,
    Dictate = 51,
    ClipHistory = 52,
    /// shortcuts.rs
    Project = 53,
    Cast = 54,
    Accessibility = 55,
    FocusTray = 56,
    FocusTasks = 57,
    Peek = 58,
    MinimizeOthers = 59,
    UndoMinimize = 60,
    MoveLeft = 61,
    MoveRight = 62,
    /// As high as the screen, its width kept.
    Tall = 63,
    About = 70,
    TallDown = 71,
    PeekEnd = 72,
    NumberNew = 80,
    NumberMenu = 90,
    NumberLast = 100,
}

// ------------------------------------------------------------------ shared state

pub struct Task {
    pub hwnd: HWND,
    pub title: String,
    pub icon: HICON,
    pub exe: String,
    pub aumid: Option<String>,
    pub flashing: bool,
    pub icon_requested: bool,
}

pub struct Pin {
    pub path: String,
    pub key: String,
    pub name: String,
    pub icon: HICON,
}

pub struct Shared {
    pub tasks: Vec<Task>,
    pub active: HWND,
    pub tray: Tray,
    /// Icons shown in the hidden-icons flyout (indices into tray.icons), and
    /// how many of them lead the list only because the taskbar ran out of room.
    pub overflow_icons: Vec<usize>,
    pub overflow_spill: usize,
    pub volume: sysinfo::Volume,
    pub network: sysinfo::Network,
    pub net: Net,
    pub vol: Option<(f32, bool)>,
    pub battery: Option<(u8, bool)>,
    pub notifications: Vec<Notification>,
    pub unread: usize,
    pub bars: Vec<HWND>,
    pub pins: Vec<Pin>,
    pub pins_gen: Vec<String>,
    /// Button order the user dragged into place (group keys), this session.
    pub order: Vec<String>,
    pub exe_icons: HashMap<String, HICON>,
    pub desktop_shown: Vec<HWND>,
    pub last_start_toggle: Instant,
    pub popup_open: bool,
    /// Screen rect of the Start button of each bar (for placing the Start menu).
    pub start_anchors: Vec<(HMONITOR, RECT)>,
}

thread_local! {
    static SHARED: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

/// Borrow the shared shell state. Never call anything that pumps messages inside `f`.
pub fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> Option<R> {
    SHARED.with(|s| match s.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

fn init_shared() {
    SHARED.with(|s| {
        *s.borrow_mut() = Some(Shared {
            tasks: vec![],
            active: 0,
            tray: Tray::new(),
            overflow_icons: vec![],
            overflow_spill: 0,
            volume: sysinfo::Volume::new(),
            network: sysinfo::Network::new(),
            net: Net::Ethernet,
            vol: None,
            battery: None,
            notifications: vec![],
            unread: 0,
            bars: vec![],
            pins: vec![],
            pins_gen: vec![],
            order: vec![],
            exe_icons: HashMap::new(),
            desktop_shown: vec![],
            last_start_toggle: Instant::now() - std::time::Duration::from_secs(5),
            popup_open: false,
            start_anchors: vec![],
        })
    });
}

pub fn repaint_all() {
    for h in with(|s| s.bars.clone()).unwrap_or_default() {
        invalidate(h);
    }
}
pub fn primary() -> HWND {
    app::shell_hwnd()
}
pub fn post_cmd(c: Cmd) {
    unsafe { PostMessageW(primary(), WM_SHELL_CMD, c as usize, 0) };
}
pub fn focus_shortcut(tray: bool, previous: HWND) {
    unsafe { PostMessageW(primary(), WM_FOCUS_SHORTCUT, tray as usize, previous) };
}

// ------------------------------------------------------------------ window tracking

fn own_pid() -> u32 {
    unsafe { GetCurrentProcessId() }
}

pub fn is_task_window(h: HWND) -> bool {
    unsafe {
        if IsWindowVisible(h) == 0 {
            return false;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4) == 0 && cloaked != 0 {
            return false;
        }
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if window_pid(h) == own_pid() {
            let c = class_name(h);
            // Settings, Control Panel...: any window of ours that can be minimized
            let own = ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0 && GetWindow(h, GW_OWNER) == 0 && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_MINIMIZEBOX != 0;
            return own || c == crate::fm::CLASS || c == "BS_Transfers";
        }
        if ex & WS_EX_APPWINDOW != 0 {
            return true;
        }
        if ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0 {
            return false;
        }
        if GetWindow(h, GW_OWNER) != 0 {
            return false;
        }
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        if style & WS_CHILD != 0 {
            return false;
        }
        true
    }
}

const IID_IPROPERTYSTORE: GUID = guid(0x886D8EEB, 0x8CF2, 0x4446, [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99]);
#[repr(C)]
struct PROPERTYKEY {
    fmtid: GUID,
    pid: u32,
}
const PKEY_APPUSERMODEL_ID: PROPERTYKEY = PROPERTYKEY { fmtid: guid(0x9F4C2855, 0x9F79, 0x4B39, [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3]), pid: 5 };

/// The explicit AppUserModelID of a window, if it has one.
pub fn window_aumid(h: HWND) -> Option<String> {
    unsafe {
        let mut ps: *mut c_void = std::ptr::null_mut();
        if SHGetPropertyStoreForWindow(h, &IID_IPROPERTYSTORE, &mut ps) != 0 || ps.is_null() {
            return None;
        }
        let ps = Com(ps);
        let mut pv = [0u64; 3];
        type GetValue = unsafe extern "system" fn(*mut c_void, *const PROPERTYKEY, *mut c_void) -> HRESULT;
        if ps.f::<GetValue>(5)(ps.0, &PKEY_APPUSERMODEL_ID, pv.as_mut_ptr() as *mut c_void) != 0 {
            return None;
        }
        let vt = (pv[0] & 0xFFFF) as u16;
        let r = if vt == 31 { Some(from_ptr(pv[1] as *const u16)) } else { None };
        PropVariantClear(pv.as_mut_ptr() as *mut c_void);
        r.filter(|s| !s.is_empty())
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn GetApplicationUserModelId(process: HANDLE, len: *mut u32, id: *mut u16) -> i32;
}
/// The AppUserModelID of a packaged process. Not every packaged app puts it on its windows.
pub fn process_aumid(pid: u32) -> Option<String> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p == 0 {
            return None;
        }
        let mut buf = [0u16; 256];
        let mut n = buf.len() as u32;
        let r = GetApplicationUserModelId(p, &mut n, buf.as_mut_ptr());
        CloseHandle(p);
        (r == 0 && n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
    }
}

/// A window with a button here: apps can take one off.
fn has_button(h: HWND) -> bool {
    is_task_window(h) && !crate::taskband::is_deleted(h)
}

fn make_task(h: HWND) -> Task {
    crate::taskband::button_made(h);
    let exe = process_path(window_pid(h)).unwrap_or_default().to_ascii_lowercase();
    let aumid = window_aumid(h).or_else(|| process_aumid(window_pid(h)));
    if let Some(a) = &aumid {
        crate::applink::seen(a);
    }
    Task { hwnd: h, title: window_text(h), icon: 0, exe, aumid, flashing: false, icon_requested: false }
}

unsafe extern "system" fn enum_tasks(h: HWND, lp: LPARAM) -> BOOL {
    let v = &mut *(lp as *mut Vec<HWND>);
    if has_button(h) {
        v.push(h);
    }
    1
}

/// Re-enumerate top level windows, keeping z-independent order (existing first).
pub fn sync_tasks() -> bool {
    let mut found: Vec<HWND> = Vec::new();
    unsafe { EnumWindows(enum_tasks, &mut found as *mut _ as isize) };
    let changed = with(|s| {
        let mut changed = false;
        let before = s.tasks.len();
        s.tasks.retain(|t| found.contains(&t.hwnd));
        changed |= before != s.tasks.len();
        // EnumWindows returns z-order (top first); append new ones in creation-like order.
        for &h in found.iter().rev() {
            if !s.tasks.iter().any(|t| t.hwnd == h) {
                s.tasks.push(make_task(h));
                changed = true;
            }
        }
        for t in s.tasks.iter_mut() {
            let title = window_text(t.hwnd);
            if title != t.title {
                t.title = title;
                changed = true;
            }
            // a Store app's frame window is there before it's told which app it shows
            if t.aumid.is_none() && t.exe.ends_with("applicationframehost.exe") {
                t.aumid = window_aumid(t.hwnd);
                if t.aumid.is_some() {
                    t.icon_requested = false;
                    changed = true;
                }
            }
        }
        changed
    })
    .unwrap_or(false);
    crate::taskband::clean();
    request_icons();
    changed
}

unsafe extern "system" fn icon_cb(h: HWND, _msg: u32, stage: usize, result: LRESULT) {
    // stage: 0 = ICON_BIG, 1 = ICON_SMALL2
    if result != 0 {
        with(|s| {
            if let Some(t) = s.tasks.iter_mut().find(|t| t.hwnd == h) {
                t.icon = result;
            }
        });
        repaint_all();
    } else if stage == 0 {
        SendMessageCallbackW(h, WM_GETICON, ICON_SMALL2, 0, icon_cb, 1);
    } else {
        // packaged apps (Settings, Store) have their icon in the Apps folder, not on the window
        let app = with(|s| s.tasks.iter().find(|t| t.hwnd == h).and_then(|t| t.aumid.clone())).flatten().filter(|a| a.contains('!'));
        let mut ic = app.map_or(0, |a| pin_icon(&format!("shell:AppsFolder\\{a}")));
        if ic == 0 {
            ic = GetClassLongPtrW(h, GCLP_HICON) as HICON;
        }
        if ic == 0 {
            ic = GetClassLongPtrW(h, GCLP_HICONSM) as HICON;
        }
        if ic == 0 {
            let exe = with(|s| s.tasks.iter().find(|t| t.hwnd == h).map(|t| t.exe.clone())).flatten().unwrap_or_default();
            ic = exe_icon(&exe);
        }
        with(|s| {
            if let Some(t) = s.tasks.iter_mut().find(|t| t.hwnd == h) {
                t.icon = ic;
            }
        });
        repaint_all();
    }
}

fn request_icons() {
    let need: Vec<(HWND, String, Option<String>)> = with(|s| {
        s.tasks
            .iter_mut()
            .filter(|t| !t.icon_requested)
            .map(|t| {
                t.icon_requested = true;
                (t.hwnd, t.exe.clone(), t.aumid.clone())
            })
            .collect()
    })
    .unwrap_or_default();
    for (h, exe, aumid) in need {
        // our own programs: the icon chosen for them, also for one that couldn't be told (run as administrator)
        let ours = crate::appicons::of_window(&exe, aumid.as_deref()).map_or(0, own_icon);
        if ours != 0 {
            with(|s| {
                if let Some(t) = s.tasks.iter_mut().find(|t| t.hwnd == h) {
                    t.icon = ours;
                }
            });
            repaint_all();
            continue;
        }
        unsafe { SendMessageCallbackW(h, WM_GETICON, ICON_BIG, 0, icon_cb, 0) };
    }
}

/// The icon of one of our programs (appicons.rs) in the size of the others.
fn own_icon(i: usize) -> HICON {
    crate::appicons::hicon(i, unsafe { GetSystemMetrics(11 /*SM_CXICON*/) })
}
/// Another one was chosen for some of them.
fn icons_changed() {
    with(|s| {
        s.exe_icons.clear();
        s.tasks.iter_mut().for_each(|t| t.icon_requested = false);
    });
    request_icons();
    reload_pins();
    crate::startmenu::icons_changed();
    // their shortcuts on the desktop
    for d in [&folders::DESKTOP, &folders::PUBLIC_DESKTOP] {
        if let Some(d) = known_folder(d) {
            app::location_changed(&d);
        }
    }
}

/// Large icon of an executable/shortcut/any path, cached.
pub fn exe_icon(path: &str) -> HICON {
    if path.is_empty() {
        return 0;
    }
    if let Some(Some(i)) = with(|s| s.exe_icons.get(path).copied()) {
        return i;
    }
    if let Some(h) = crate::appicons::find("", path).map(own_icon).filter(|h| *h != 0) {
        return h;
    }
    let mut sfi: SHFILEINFOW = zeroed();
    let p = wz(path);
    unsafe { SHGetFileInfoW(p.as_ptr(), 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) };
    let ic = sfi.hIcon;
    with(|s| s.exe_icons.insert(path.to_string(), ic));
    ic
}

// ------------------------------------------------------------------ pins

/// Icon of a pinned item from the system image list: shortcuts without the
/// arrow overlay, and Apps folder items (web apps too) through their ID list.
fn pin_icon(path: &str) -> HICON {
    if let Some(Some(i)) = with(|s| s.exe_icons.get(&format!("pin:{0}", path)).copied()) {
        return i;
    }
    let mut pidl: *mut std::ffi::c_void = std::ptr::null_mut();
    let w = wz(&expand_env(path));
    // (without the square Windows puts behind the icon of some packaged apps)
    let mut ic = crate::appicons::packaged(path).map_or(0, |i| crate::icons::icon_handle(i, crate::icons::Size::Large));
    if ic == 0 && unsafe { SHParseDisplayName(w.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) } >= 0 && !pidl.is_null() {
        let mut sfi: SHFILEINFOW = zeroed();
        let ok = unsafe { SHGetFileInfoW(pidl as *const u16, 0, &mut sfi, std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_PIDL | SHGFI_SYSICONINDEX | SHGFI_LARGEICON) };
        unsafe { ILFree(pidl) };
        if ok != 0 {
            ic = crate::icons::icon_handle(sfi.iIcon, crate::icons::Size::Large);
        }
    }
    if ic == 0 {
        return exe_icon(path);
    }
    with(|s| s.exe_icons.insert(format!("pin:{0}", path), ic));
    ic
}

/// The matching key of a pinned item: lowercase exe path, or an AUMID.
const FILE_EXPLORER: &str = "Microsoft.Windows.Explorer";
fn pin_key(path: &str) -> (String, String) {
    let lower = path.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("shell:appsfolder\\") {
        let orig = &path["shell:AppsFolder\\".len()..];
        // Desktop apps appear as {KNOWNFOLDERID}\relative\path.exe
        if rest.starts_with('{') {
            if let Some(end) = orig.find('}') {
                let id = &orig[1..end];
                if let Some(base) = crate::startmenu::known_folder_from_str(id) {
                    let full = join_path(&base, orig[end + 1..].trim_start_matches('\\'));
                    return (full.to_ascii_lowercase(), split_ext(file_name(&full)).0.to_string());
                }
            }
        }
        let name = crate::startmenu::app_name(orig).unwrap_or_else(|| orig.split('!').next().unwrap_or(orig).to_string());
        return (rest.to_string(), name);
    }
    if lower.ends_with(".lnk") {
        let name = split_ext(file_name(path)).0.to_string();
        // web apps share the browser's exe: only the id tells them apart
        let id = crate::applink::id_of(&expand_env(path));
        if crate::applink::is_web_app(&id) || (!id.is_empty() && parent_path(path).is_some_and(|d| same_path(&d, &join_path(&config::config_dir(), "pins")))) {
            return (id.to_ascii_lowercase(), name);
        }
        if let Some(t) = crate::fileops::resolve_lnk(path) {
            return (t.to_ascii_lowercase(), name);
        }
        // (leads to no file, see opens_file_explorer)
        if id.eq_ignore_ascii_case(FILE_EXPLORER) {
            return (id.to_ascii_lowercase(), name);
        }
        return (lower, name);
    }
    (lower, split_ext(file_name(path)).0.to_string())
}

fn refresh_pins(cfg: &Config) {
    let same = with(|s| s.pins_gen == cfg.pinned).unwrap_or(true);
    if same {
        return;
    }
    let own = crate::applink::CONTROL_PANEL.to_ascii_lowercase();
    let mut own_pinned = cfg.pinned.iter().any(|p| pin_key(p).0 == own);
    let mut keys: Vec<String> = cfg.pinned.iter().map(|p| pin_key(p).0).collect();
    let pins: Vec<Pin> = cfg
        .pinned
        .iter()
        .map(|p| {
            // a pin of Windows' Control Panel opens ours: it is the button of its windows, too
            // (only one, the buttons are told apart by their key)
            if !own_pinned && opens_control_panel(p) {
                own_pinned = true;
                let icon = own_icon(crate::appicons::of_icon(ICON_CONTROL_PANEL));
                return Pin { path: p.clone(), key: own.clone(), name: tr!("Control Panel").into(), icon };
            }
            let (key, name) = pin_key(p);
            // the same for Windows' Calculator, Notepad and Snipping Tool
            if let Some((a, k)) = crate::standin::of(p).and_then(|a| Some((a, a.key()?))).filter(|(_, k)| !keys.contains(k)) {
                keys.push(k.clone());
                return Pin { path: p.clone(), key: k, name, icon: own_icon(a.icon()) };
            }
            let ours = crate::appicons::find(&name, &key).map_or(0, own_icon);
            if ours != 0 {
                return Pin { path: p.clone(), key, name, icon: ours };
            }
            let icon = if p.to_ascii_lowercase().starts_with("shell:appsfolder\\") { crate::startmenu::app_icon(&p[17..]).unwrap_or(0) } else { 0 };
            let icon = if icon != 0 { icon } else { pin_icon(p) };
            Pin { path: p.clone(), key, name, icon }
        })
        .collect();
    with(|s| {
        s.pins = pins;
        s.pins_gen = cfg.pinned.clone();
    });
}

pub fn pin_path_for_task(t: &Task) -> Option<String> {
    if let Some(a) = &t.aumid {
        return Some(format!("shell:AppsFolder\\{a}"));
    }
    if t.exe.is_empty() || t.exe.ends_with("applicationframehost.exe") {
        return None;
    }
    process_path(window_pid(t.hwnd))
}

// ------------------------------------------------------------------ groups

#[derive(Clone)]
pub struct Group {
    /// Identity across refreshes: the pin key, AUMID, exe path or hwnd.
    pub key: String,
    pub pin: Option<usize>,
    pub windows: Vec<HWND>,
    pub title: String,
    pub icon: HICON,
    pub flashing: bool,
    pub active: bool,
    pub launch: Option<String>,
}

fn groups_for(monitor: HMONITOR, primary: bool, all_monitors: bool, apps_on: u8) -> Vec<Group> {
    with(|s| {
        let on_this = |h: HWND| -> bool {
            if !all_monitors {
                return primary;
            }
            if apps_on == 0 || (apps_on == 1 && primary) {
                return true;
            }
            let m = unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
            m == monitor || (primary && !s.bars.iter().any(|&b| unsafe { MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST) } == m))
        };
        let mut out: Vec<Group> = s
            .pins
            .iter()
            .enumerate()
            .map(|(i, p)| Group { key: p.key.clone(), pin: Some(i), windows: vec![], title: p.name.clone(), icon: p.icon, flashing: false, active: false, launch: Some(p.path.clone()) })
            .collect();
        let mut index: HashMap<String, usize> = HashMap::new();
        let own = exe_path().to_ascii_lowercase();
        for t in &s.tasks {
            if !on_this(t.hwnd) {
                continue;
            }
            let id = t.aumid.as_ref().map(|a| a.to_ascii_lowercase());
            let apart = id.as_ref().is_some_and(|a| crate::applink::is_apart(a));
            let pin = s.pins.iter().position(|p| Some(&p.key) == id.as_ref()).or_else(|| s.pins.iter().position(|p| !apart && (!t.exe.is_empty() && (p.key == t.exe || (t.aumid.is_none() && package_exe_matches(&p.key, &t.exe))))))
                // the pin of Windows' File Explorer opens our folders (opens_file_explorer), so they are its windows
                .or_else(|| if !apart && t.exe == own { s.pins.iter().position(|p| p.key.eq_ignore_ascii_case(FILE_EXPLORER) || p.key.ends_with("\\explorer.exe")) } else { None });
            let gi = match pin {
                Some(pi) => pi,
                None => {
                    let key = match &t.aumid {
                        Some(a) => a.to_ascii_lowercase(),
                        None if t.exe.is_empty() || t.exe.ends_with("applicationframehost.exe") => format!("hwnd:{0}", t.hwnd),
                        None => t.exe.clone(),
                    };
                    *index.entry(key.clone()).or_insert_with(|| {
                        out.push(Group { key, pin: None, windows: vec![], title: String::new(), icon: 0, flashing: false, active: false, launch: None });
                        out.len() - 1
                    })
                }
            };
            let g = &mut out[gi];
            g.windows.push(t.hwnd);
            if g.icon == 0 || (g.pin.is_none() && g.windows.len() == 1) {
                if t.icon != 0 {
                    g.icon = t.icon;
                }
            }
            if g.title.is_empty() || g.pin.is_none() {
                g.title = t.title.clone();
            }
            if g.windows.len() == 1 && g.pin.is_some() {
                g.title = t.title.clone();
            }
            g.flashing |= t.flashing;
            g.active |= t.hwnd == s.active;
            if g.launch.is_none() && !t.exe.is_empty() && !t.exe.ends_with("applicationframehost.exe") {
                g.launch = pin_path_for_task(t);
            }
        }
        apply_order(&mut out, &s.order);
        out
    })
    .unwrap_or_default()
}

/// Does a packaged app's window (exe under WindowsApps, no AUMID reported)
/// belong to a pin by AUMID? "microsoft.windowsterminal_8wekyb3d8bbwe!app"
/// matches "...\windowsapps\microsoft.windowsterminal_1.2_x64__8wekyb3d8bbwe\wt.exe".
pub(crate) fn package_exe_matches(aumid: &str, exe: &str) -> bool {
    let Some((family, _)) = aumid.split_once('!') else { return false };
    let Some((name, publisher)) = family.rsplit_once('_') else { return false };
    const DIR: &str = "\\windowsapps\\";
    let Some(i) = exe.find(DIR) else { return false };
    let pkg = exe[i + DIR.len()..].split('\\').next().unwrap_or("");
    pkg.starts_with(&format!("{name}_")) && pkg.ends_with(&format!("__{publisher}"))
}

/// Put the groups named in `order` first, in that order; the rest keep
/// their natural order after them.
fn apply_order(groups: &mut Vec<Group>, order: &[String]) {
    if order.is_empty() {
        return;
    }
    let mut rest = std::mem::take(groups);
    for k in order {
        if let Some(i) = rest.iter().position(|g| &g.key == k) {
            groups.push(rest.remove(i));
        }
    }
    groups.extend(rest);
}

/// Move `keys[from]` to index `to` (both into the same list).
fn move_item<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if from < v.len() {
        let x = v.remove(from);
        v.insert(to.min(v.len()), x);
    }
}

fn plugin_icon(d: &crate::plugins::panels::Def) -> String {
    format!("plugin/{}/{}", d.key.plugin, d.key.id).replace([',', '\r', '\n'], "_")
}
/// The icons beside the clock in the order of the user (`saved`): indices into `there`, which has them as they come.
/// One that isn't in it, such as a new plugin's, goes after the one it comes after.
fn order_icons(there: &[String], saved: &[String]) -> Vec<usize> {
    let mut out: Vec<usize> = saved.iter().filter_map(|k| there.iter().position(|t| t == k)).collect();
    for n in 0..there.len() {
        if !out.contains(&n) {
            let at = (0..n).rev().find_map(|before| out.iter().position(|o| *o == before)).map_or(0, |i| i + 1);
            out.insert(at, n);
        }
    }
    out
}
/// The order to save: `shown`, and the ones that aren't there now (a plugin that is off, the battery), each after
/// the one it was after.
fn keep_order(shown: &[String], saved: &[String]) -> Vec<String> {
    let mut out = shown.to_vec();
    for (n, k) in saved.iter().enumerate() {
        if !out.contains(k) {
            let at = saved[..n].iter().rev().find_map(|before| out.iter().position(|o| o == before)).map_or(0, |i| i + 1);
            out.insert(at, k.clone());
        }
    }
    out
}

/// Commit a drag: `shown` is the final button order (group key, pinned?).
/// Pinned apps keep their relative order in the config, so it survives a
/// restart; the full order is kept for this session.
fn commit_order(shown: &[(String, bool)]) {
    let pinned_keys: Vec<&String> = shown.iter().filter(|(_, p)| *p).map(|(k, _)| k).collect();
    let pins = with(|s| s.pins.iter().map(|p| (p.key.clone(), p.path.clone())).collect::<Vec<_>>()).unwrap_or_default();
    let mut new_pins: Vec<String> = pinned_keys.iter().filter_map(|k| pins.iter().find(|(pk, _)| pk == *k).map(|(_, path)| path.clone())).collect();
    with(|s| s.order = shown.iter().map(|(k, _)| k.clone()).collect());
    let cfg = config::shared();
    // keep any pin we could not match (should not happen) at the end
    for p in &cfg.pinned {
        if !new_pins.iter().any(|x| x.eq_ignore_ascii_case(p)) {
            new_pins.push(p.clone());
        }
    }
    if new_pins != cfg.pinned {
        config::update(|c| c.pinned = new_pins);
    } else {
        repaint_all();
    }
}

// ------------------------------------------------------------------ window activation helpers

pub fn activate_window(h: HWND) {
    unsafe {
        if IsIconic(h) != 0 && ShowWindowAsync(h, SW_RESTORE) == 0 {
            // Windows refuses that for a program run as administrator, but not this
            SwitchToThisWindow(h, 1);
        }
        let popup = GetLastActivePopup(h);
        let target = if popup != 0 && IsWindowVisible(popup) != 0 { popup } else { h };
        if SetForegroundWindow(target) == 0 {
            SwitchToThisWindow(target, 1);
        }
    }
    with(|s| {
        s.active = h;
        if let Some(t) = s.tasks.iter_mut().find(|t| t.hwnd == h) {
            t.flashing = false;
        }
    });
    repaint_all();
}
fn minimize_window(h: HWND) {
    unsafe { ShowWindowAsync(h, SW_MINIMIZE) };
    with(|s| s.active = 0);
}
pub fn close_window(h: HWND) {
    unsafe { PostMessageW(h, WM_SYSCOMMAND, SC_CLOSE, 0) };
}

pub fn toggle_show_desktop() {
    let restore = with(|s| std::mem::take(&mut s.desktop_shown)).unwrap_or_default();
    let restore: Vec<HWND> = restore.into_iter().filter(|&h| unsafe { IsWindow(h) != 0 && IsIconic(h) != 0 }).collect();
    if !restore.is_empty() {
        for &h in restore.iter().rev() {
            unsafe { ShowWindowAsync(h, SW_SHOWNOACTIVATE) };
        }
        if let Some(&h) = restore.first() {
            activate_window(h);
        }
        return;
    }
    let tasks: Vec<HWND> = with(|s| s.tasks.iter().map(|t| t.hwnd).collect()).unwrap_or_default();
    let mut z: Vec<HWND> = Vec::new();
    // Remember z-order (top first) so restoring keeps the arrangement.
    let mut h = unsafe { GetTopWindow(0) };
    while h != 0 {
        if tasks.contains(&h) && unsafe { IsIconic(h) } == 0 {
            z.push(h);
        }
        h = unsafe { GetWindow(h, GW_HWNDNEXT) };
    }
    for &h in &z {
        unsafe { ShowWindowAsync(h, SW_MINIMIZE) };
    }
    with(|s| s.desktop_shown = z);
    // the shell window may be the app host's, which is hidden
    let desk = match crate::desktop::hwnd() {
        0 => unsafe { GetShellWindow() },
        h => h,
    };
    if desk != 0 {
        unsafe { SetForegroundWindow(desk) };
    }
}

pub fn minimize_all() {
    crate::shortcuts::minimize_all();
}

// ------------------------------------------------------------------ the taskbar window

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Start,
    Search,
    Group(usize),
    Chevron,
    TrayIcon(usize),
    /// The keyboard layout, when there are several.
    Lang,
    Net,
    Volume,
    /// A panel of a plugin (index into `Taskbar::panels`).
    Plugin(usize),
    Quick,
    Battery,
    Eject,
    Clock,
    Bell,
    ShowDesktop,
}

/// In the middle of its part of the bar: the dpi to draw it with, and its left top corner.
fn strip_at(c: &crate::canvas::Canvas, r: &RECT, dpi: u32) -> (f32, i32, i32) {
    let (d, (w, h)) = c.fit(gfx::height(r), dpi);
    (d, (r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2)
}

pub struct Taskbar {
    hwnd: HWND,
    /// Last z-order applied by check_fullscreen (Some(true) = behind a
    /// fullscreen app). Re-asserting TOPMOST on every foreground change would
    /// lift the bar above its own context menus and popups.
    fs_state: Option<bool>,
    primary: bool,
    monitor: HMONITOR,
    /// The names of that display, for the icons that are only on some.
    display: Vec<String>,
    mon_rect: RECT,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    parts: Vec<(RECT, Part)>,
    /// Panels of plugins with an icon here.
    panels: Vec<crate::plugins::panels::Def>,
    /// There is room for the drawings some of them have instead of an icon.
    strips: bool,
    /// The place of a drawing under the mouse, or "".
    strip_hot: String,
    groups: Vec<Group>,
    hover: Option<Part>,
    key_part: Option<Part>,
    key_tray: bool,
    key_previous: HWND,
    pressed: Option<Part>,
    clock_text: (String, String),
    hidden: bool,
    hide_at: Option<Instant>,
    overflow: Vec<usize>,
    notify_stub: HWND,
    /// An app button being pressed or dragged to a new place.
    gdrag: Option<GroupDrag>,
    /// The same for one of the icons beside the clock.
    idrag: Option<GroupDrag>,
    /// The icons that can be moved, by key, of each `Side`; and how long the part of the hidden ones is.
    sides: [Vec<String>; 3],
    tray_len: i32,
    /// How far the icon being dragged can go.
    icon_ends: (i32, i32),
    glide: Glide,
}

/// The app buttons and icons on their way to a new place while they are rearranged.
#[derive(Default)]
struct Glide {
    /// Where each button is drawn along the bar, by the key of its group.
    at: HashMap<String, f32>,
    /// Some may be away from their place.
    moving: bool,
    last: Option<Instant>,
    /// Somebody asks for a new picture with each frame of the monitor.
    frames: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// The guide uses the ordinary taskbar painter with a fixed, made-up layout.
pub fn guide_draw(dc: HDC, y: i32, plugin: Option<(&str, char)>, strip: Option<std::sync::Arc<crate::canvas::Canvas>>) -> RECT {
    #[link(name = "gdi32", kind = "raw-dylib")]
    extern "system" { fn SetViewportOrgEx(dc: HDC, x: i32, y: i32, old: *mut POINT) -> BOOL; }
    use crate::plugins::panels::{Def, Key, Place, Picture};
    let h = 52;
    let mut tb = Taskbar {
        hwnd: 0, fs_state: None, primary: true, monitor: 0, display: vec![], mon_rect: gfx::rc(0, 0, 1280, 720),
        dpi: 96, fonts: Fonts::new(96), bb: Default::default(), parts: vec![], panels: vec![], strips: strip.is_some(),
        strip_hot: String::new(), groups: vec![], hover: None, pressed: None, clock_text: ("10:24".into(), "1/1/2027".into()),
        hidden: false, hide_at: None, overflow: vec![], notify_stub: 0, gdrag: None, idrag: None,
        sides: Default::default(), tray_len: 0, icon_ends: (0, 0), glide: Glide::default(), key_part: None, key_tray: false, key_previous: 0,
    };
    let cell = |x, w| gfx::rc(x, 0, x + w, h);
    tb.parts.push((cell(12, 52), Part::Start));
    tb.parts.push((cell(66, 44), Part::Search));
    for (i, x) in [(0, 114), (1, 160), (2, 206)] {
        tb.groups.push(Group { key: format!("guide-{i}"), pin: None, windows: vec![], title: String::new(), icon: crate::appicons::ours(i, 24), flashing: false, active: false, launch: None });
        tb.parts.push((cell(x, 42), Part::Group(i)));
    }
    if let Some((id, glyph)) = plugin {
        let exe = crate::guideshot::plugin_exe(id);
        let icon = if ["aula", "logitech", "steelseries", "focusrite", "spotify"].contains(&id) && std::path::Path::new(&exe).exists() {
            Some(Picture { file: exe, index: 1, version: "guide".into(), tint: true })
        } else { None };
        tb.panels.push(Def { key: Key { plugin: "guide".into(), id: "sample".into() }, title: String::new(), glyph,
            icon, gauge: None, strip: strip.clone(), tip: String::new(), place: Place::Taskbar, pinnable: false,
            resizable: false, before: None, displays: vec![] });
        tb.parts.push((cell(if strip.is_some() { 780 } else { 1028 }, if strip.is_some() { 260 } else { 42 }), Part::Plugin(0)));
    }
    tb.parts.push((cell(1072, 32), Part::Net));
    tb.parts.push((cell(1104, 32), Part::Volume));
    tb.parts.push((cell(1138, 100), Part::Clock));
    let r = gfx::rc(0, y, 1280, y + h);
    unsafe { SaveDC(dc); SetViewportOrgEx(dc, 0, y, std::ptr::null_mut()); }
    tb.draw(dc, &gfx::rc(0, 0, 1280, h));
    unsafe { RestoreDC(dc, -1); }
    r
}

struct GroupDrag {
    key: String,
    start: POINT,
    active: bool,
    /// Index the button is shown at while dragging.
    to: usize,
    /// Along the bar: where in the button it was taken, and where the mouse is.
    grab: i32,
    at: i32,
    /// Of an icon beside the clock.
    side: Side,
}

/// Where the user put one of the icons that can be moved.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    /// At the start of the bar, before the Start button (`tb_left`).
    Start,
    /// Before the hidden icons (`tb_before`).
    Before,
    /// Beside the clock.
    Clock,
}

/// The screen edge the taskbar is on. In --shell-test mode a bottom bar is
/// moved to the top so it doesn't cover Explorer's own taskbar.
pub fn edge_of(cfg: &Config) -> u8 {
    if app::test_mode() && cfg.tb_edge == config::EDGE_BOTTOM {
        config::EDGE_TOP
    } else {
        cfg.tb_edge.min(3)
    }
}
pub fn edge() -> u8 {
    edge_of(&config::shared())
}
fn is_vertical(e: u8) -> bool {
    e == config::EDGE_LEFT || e == config::EDGE_RIGHT
}

/// Taskbar thickness (height of a horizontal bar, width of a vertical one).
fn thickness_px(cfg: &Config, dpi: u32) -> i32 {
    let t = sc(cfg.tb_height.clamp(32, 64), dpi);
    if is_vertical(edge_of(cfg)) {
        t.max(sc(52, dpi))
    } else {
        t
    }
}

/// Desired taskbar rectangle on a monitor.
fn bar_rect(mon: &RECT, cfg: &Config, dpi: u32) -> RECT {
    let t = thickness_px(cfg, dpi);
    match edge_of(cfg) {
        config::EDGE_TOP => gfx::rc(mon.left, mon.top, mon.right, mon.top + t),
        config::EDGE_LEFT => gfx::rc(mon.left, mon.top, mon.left + t, mon.bottom),
        config::EDGE_RIGHT => gfx::rc(mon.right - t, mon.top, mon.right, mon.bottom),
        _ => gfx::rc(mon.left, mon.bottom - t, mon.right, mon.bottom),
    }
}
/// Where an auto-hidden bar parks: off screen except a thin strip.
fn hidden_rect(mon: &RECT, cfg: &Config, dpi: u32) -> RECT {
    let r = bar_rect(mon, cfg, dpi);
    let (w, h) = (gfx::width(&r), gfx::height(&r));
    let peek = 2;
    match edge_of(cfg) {
        config::EDGE_TOP => gfx::rc(r.left, r.top - h + peek, r.right, r.top + peek),
        config::EDGE_LEFT => gfx::rc(r.left - w + peek, r.top, r.left + peek, r.bottom),
        config::EDGE_RIGHT => gfx::rc(r.right - peek, r.top, r.right - peek + w, r.bottom),
        _ => gfx::rc(r.left, r.bottom - peek, r.right, r.bottom - peek + h),
    }
}

/// Work area of a monitor minus any taskbar on it (also correct in test mode,
/// where the work area is not reserved).
pub fn usable_area(m: HMONITOR) -> RECT {
    let mi = monitor_info_of_monitor(m);
    let mut wa = mi.rcWork;
    let e = edge();
    for b in with(|s| s.bars.clone()).unwrap_or_default() {
        if unsafe { MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST) } != m {
            continue;
        }
        let br = window_rect(b);
        match e {
            config::EDGE_TOP => wa.top = wa.top.max(br.bottom),
            config::EDGE_LEFT => wa.left = wa.left.max(br.right),
            config::EDGE_RIGHT => wa.right = wa.right.min(br.left),
            _ => wa.bottom = wa.bottom.min(br.top),
        }
    }
    wa
}
fn monitor_info_of_monitor(m: HMONITOR) -> MONITORINFO {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    unsafe { GetMonitorInfoW(m, &mut mi) };
    mi
}

/// Top-left corner for a w x h popup that belongs to the taskbar item at
/// `anchor` (screen coordinates): next to the bar, centred on the item along
/// the bar and kept on screen.
pub fn popup_origin(anchor: &RECT, w: i32, h: i32, gap: i32) -> (i32, i32) {
    let (cx, cy) = ((anchor.left + anchor.right) / 2, (anchor.top + anchor.bottom) / 2);
    let m = unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTOPRIMARY) };
    let wa = usable_area(m);
    place_popup(&wa, edge(), cx, cy, w, h, gap)
}
/// Pure placement logic of `popup_origin` (unit tested).
pub fn place_popup(wa: &RECT, edge: u8, cx: i32, cy: i32, w: i32, h: i32, gap: i32) -> (i32, i32) {
    let cx_ = |x: i32| x.clamp(wa.left + gap, (wa.right - w - gap).max(wa.left + gap));
    let cy_ = |y: i32| y.clamp(wa.top + gap, (wa.bottom - h - gap).max(wa.top + gap));
    match edge {
        config::EDGE_TOP => (cx_(cx - w / 2), wa.top + gap),
        config::EDGE_LEFT => (wa.left + gap, cy_(cy - h / 2)),
        config::EDGE_RIGHT => (wa.right - w - gap, cy_(cy - h / 2)),
        _ => (cx_(cx - w / 2), wa.bottom - h - gap),
    }
}
/// Screen rect of the Start button on the bar of `monitor` (or of the primary bar).
pub fn start_anchor(monitor: HMONITOR) -> RECT {
    with(|s| s.start_anchors.iter().find(|(m, _)| *m == monitor).or(s.start_anchors.first()).map(|(_, r)| *r))
        .flatten()
        .unwrap_or_else(|| {
            let wa = monitor_info_of_monitor(monitor).rcWork;
            gfx::rc(wa.left, wa.bottom - 1, wa.left + 1, wa.bottom)
        })
}
/// What the Start menu is centred on: the Start button, or the middle of its screen when the taskbar is centred
/// (the button is then at the left of the app buttons, and moves with each one that comes or goes).
pub fn start_menu_anchor(monitor: HMONITOR) -> RECT {
    let a = start_anchor(monitor);
    let centred = config::get().tb_align == 1;
    if !centred {
        return a;
    }
    let at = POINT { x: (a.left + a.right) / 2, y: (a.top + a.bottom) / 2 };
    monitor_info_of_monitor(unsafe { MonitorFromPoint(at, MONITOR_DEFAULTTOPRIMARY) }).rcMonitor
}
/// The clock of the primary bar, where a click on it opens the calendar.
pub fn clock_anchor() -> RECT {
    let h = primary();
    let bar = unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } as *const Taskbar;
    let at = if bar.is_null() { None } else { unsafe { (*bar).part_rect(Part::Clock).map(|r| (*bar).screen_rect(&r)) } };
    at.unwrap_or_else(end_anchor)
}
/// A small rect at the far end of the primary bar (where the clock is).
pub fn end_anchor() -> RECT {
    let r = window_rect(primary());
    if is_vertical(edge()) {
        gfx::rc(r.left, r.bottom - 40, r.right, r.bottom)
    } else {
        gfx::rc(r.right - 40, r.top, r.right, r.bottom)
    }
}
/// Show a menu for a taskbar item, opening away from the bar's edge.
pub fn menu_at(hwnd: HWND, m: &Menu, anchor: &RECT) -> usize {
    unsafe { SetForegroundWindow(hwnd) };
    const TPM_RIGHTALIGN: u32 = 0x0008;
    const TPM_BOTTOMALIGN: u32 = 0x0020;
    match edge() {
        config::EDGE_TOP => m.show_aligned(hwnd, anchor.left, anchor.bottom, 0),
        config::EDGE_LEFT => m.show_aligned(hwnd, anchor.right, anchor.top, 0),
        config::EDGE_RIGHT => m.show_aligned(hwnd, anchor.left, anchor.top, TPM_RIGHTALIGN),
        _ => m.show_aligned(hwnd, anchor.left, anchor.top, TPM_BOTTOMALIGN),
    }
}

pub fn monitor_dpi(m: HMONITOR) -> u32 {
    let (mut x, mut y) = (96u32, 96u32);
    unsafe { GetDpiForMonitor(m, 0, &mut x, &mut y) };
    x.max(96)
}

impl Taskbar {
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn place(&mut self) {
        let cfg = config::shared();
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        unsafe { GetMonitorInfoW(self.monitor, &mut mi) };
        self.mon_rect = mi.rcMonitor;
        self.display = crate::displays::ids(&crate::floating::monitor_name(self.monitor));
        self.dpi = monitor_dpi(self.monitor);
        self.fonts = Fonts::new(self.dpi);
        let r = if cfg.tb_autohide && self.hidden { hidden_rect(&self.mon_rect, &cfg, self.dpi) } else { bar_rect(&self.mon_rect, &cfg, self.dpi) };
        unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
        invalidate(self.hwnd);
    }
    fn set_hidden(&mut self, hide: bool) {
        if self.hidden == hide {
            return;
        }
        self.hidden = hide;
        let cfg = config::shared();
        let r = if hide { hidden_rect(&self.mon_rect, &cfg, self.dpi) } else { bar_rect(&self.mon_rect, &cfg, self.dpi) };
        unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE) };
    }

    // -------------------------------------------------------------- layout
    fn layout(&mut self, dc: HDC) {
        let cfg = config::shared();
        let e = edge_of(&cfg);
        let vert = is_vertical(e);
        let r = client_rect(self.hwnd);
        // Positions run along the bar (x for horizontal bars, y for vertical
        // ones); every item spans the full thickness of the bar.
        let (len, th) = if vert { (r.bottom, r.right) } else { (r.right, r.bottom) };
        let cell = |pos: i32, size: i32| -> RECT {
            if vert {
                gfx::rcw(0, pos, th, size)
            } else {
                gfx::rcw(pos, 0, size, th)
            }
        };
        self.parts.clear();
        self.groups = groups_for(self.monitor, self.primary, cfg.tb_all_monitors, cfg.tb_apps_on);
        if let Some(d) = self.gdrag.as_ref().filter(|d| d.active) {
            if let Some(from) = self.groups.iter().position(|g| g.key == d.key) {
                move_item(&mut self.groups, from, d.to);
            }
        }
        let btn = if vert { self.s(44) } else { th.min(self.s(48)) };
        let labels = !vert && cfg.tb_labels;
        // ---- far end, from the edge inwards
        let mut rx = len;
        let sd = self.s(10);
        self.parts.push((cell(rx - sd, sd), Part::ShowDesktop));
        rx -= sd + self.s(2);
        let bell = if vert { self.s(36) } else { self.s(40) };
        self.parts.push((cell(rx - bell, bell), Part::Bell));
        rx -= bell;
        let now = local_time();
        let t = fmt_clock_st(&now, cfg.clock_seconds);
        let d = if vert { fmt_date_noyear_st(&now) } else { fmt_date_st(&now) };
        let cw = if vert {
            self.s(42)
        } else {
            gfx::measure(dc, self.fonts.ui, &t).max(gfx::measure(dc, self.fonts.ui, &d)) + self.s(20)
        };
        self.parts.push((cell(rx - cw, cw), Part::Clock));
        self.clock_text = (t, d);
        rx -= cw;
        let (battery, has_vol) = with(|s| (s.battery, s.volume.available())).unwrap_or((None, false));
        // the icons that can be dragged to another place, from the start of the bar
        self.panels = crate::plugins::panels::on_taskbar(&self.display);
        let mut there = vec![];
        if crate::inputlang::count() > 1 {
            there.push(Part::Lang);
        }
        there.push(Part::Net);
        there.extend((0..self.panels.len()).map(Part::Plugin));
        if has_vol {
            there.push(Part::Volume);
        }
        there.push(Part::Quick);
        if cfg.tb_eject && crate::eject::present() { there.push(Part::Eject); }
        if battery.is_some() {
            there.push(Part::Battery);
        }
        let keys: Vec<String> = there.iter().filter_map(|p| self.icon_key(*p)).collect();
        let order = order_icons(&keys, &cfg.tb_icons);
        // some are at the other side of the hidden icons, or of the Start button
        let before = |n: usize| match there[n] {
            Part::Plugin(i) if self.panels[i].before.is_some() => self.panels[i].before == Some(true),
            _ => cfg.tb_before.contains(&keys[n]),
        };
        let mut sides: [Vec<usize>; 3] = Default::default();
        for n in order {
            let side = if cfg.tb_left.contains(&keys[n]) { Side::Start } else if before(n) { Side::Before } else { Side::Clock };
            sides[side as usize].push(n);
        }
        if let Some(d) = self.idrag.as_ref().filter(|d| d.active) {
            if let Some(me) = keys.iter().position(|k| *k == d.key) {
                sides.iter_mut().for_each(|s| s.retain(|n| *n != me));
                let list = &mut sides[d.side as usize];
                list.insert(d.to.min(list.len()), me);
            }
        }
        self.sides = sides.each_ref().map(|s| s.iter().map(|n| keys[*n].clone()).collect());
        // the drawings of plugins are icons again before they take the room of an app button or a tray icon
        self.strips = !vert;
        if self.strips {
            let icons: i32 = there.iter().map(|p| self.icon_room(*p, dc, th, vert)).sum();
            let tray = if self.primary { self.s(28) * (cfg.tray_shown.len() as i32 + 1).clamp(3, 10) + self.s(44) } else { 0 };
            let apps = 2 * btn + self.s(8) + self.groups.len() as i32 * (btn + self.s(2));
            self.strips = rx - icons - tray - self.s(12) >= apps;
        }
        let icon_w = |n: usize| self.icon_room(there[n], dc, th, vert);
        let [first, before, after] = sides.map(|s| s.into_iter().map(|n| (n, icon_w(n))).collect::<Vec<(usize, i32)>>());
        let before_w: i32 = before.iter().map(|b| b.1).sum();
        for &(n, w) in after.iter().rev() {
            self.parts.push((cell(rx - w, w), there[n]));
            rx -= w;
        }
        let tray_end = rx;
        rx -= self.s(4);
        // ---- start of the bar: icons the user put there, Start, Search, then the app buttons
        let groups_w = self.groups_width(&cfg, btn, labels);
        let block = 2 * btn + self.s(4) + groups_w;
        let mut x = self.s(4);
        for &(n, w) in &first {
            self.parts.push((cell(x, w), there[n]));
            x += w;
        }
        if !first.is_empty() {
            x += self.s(4);
        }
        // tray icons (primary only), overflow beyond the available room
        self.overflow.clear();
        if self.primary {
            let tw = self.s(28);
            // The user's arrangement: icons on the bar and hidden icons.
            let (bar, hidden) = with(|s| {
                let vis: Vec<(usize, &str)> = s.tray.visible().map(|(i, t)| (i, t.key.as_str())).collect();
                let keys: Vec<&str> = vis.iter().map(|v| v.1).collect();
                let (b, h) = crate::traydrag::arrange(&keys, &cfg.tray_shown, &cfg.tray_hidden, cfg.tray_new_hidden);
                (b.into_iter().map(|k| vis[k].0).collect::<Vec<_>>(), h.into_iter().map(|k| vis[k].0).collect::<Vec<_>>())
            })
            .unwrap_or_default();
            let dragging = crate::traydrag::is_active();
            let room = (rx - x - block - before_w - self.s(40)).max(tw * 3);
            let max_inline = ((room / tw).max(0) as usize).saturating_sub(1);
            let inline = bar.len().min(max_inline);
            let first_tray = self.parts.len();
            for &i in bar[..inline].iter().rev() {
                self.parts.push((cell(rx - tw, tw), Part::TrayIcon(i)));
                rx -= tw;
            }
            // Icons that did not fit lead the hidden list.
            self.overflow = bar[inline..].iter().chain(hidden.iter()).copied().collect();
            let spill = bar.len() - inline;
            let mut chevron = RECT::default();
            if !self.overflow.is_empty() || dragging {
                chevron = cell(rx - tw, tw);
                self.parts.push((chevron, Part::Chevron));
                rx -= tw;
            }
            // Publish slots for dragging icons (screen coordinates, left to right).
            let mut slots: Vec<RECT> = self.parts[first_tray..].iter().filter(|(_, p)| matches!(p, Part::TrayIcon(_))).map(|(r, _)| self.screen_rect(r)).collect();
            slots.reverse();
            let zone_c = {
                let mut z = if chevron.right > chevron.left { chevron } else { cell(rx - tw, tw) };
                for (r, p) in &self.parts[first_tray..] {
                    if matches!(p, Part::TrayIcon(_)) {
                        z = gfx::rc(z.left.min(r.left), z.top.min(r.top), z.right.max(r.right), z.bottom.max(r.bottom));
                    }
                }
                // a little extra room after the last icon
                if is_vertical(e) { gfx::rc(z.left, z.top, z.right, z.bottom + tw / 2) } else { gfx::rc(z.left, z.top, z.right + tw / 2, z.bottom) }
            };
            crate::traydrag::publish_bar(self.hwnd, slots, self.screen_rect(&zone_c), self.screen_rect(&chevron), is_vertical(e));
            let ovf = self.overflow.clone();
            let changed = with(|s| {
                let c = s.overflow_icons != ovf || s.overflow_spill != spill;
                s.overflow_icons = ovf;
                s.overflow_spill = spill;
                c
            })
            .unwrap_or(false);
            if changed {
                flyouts::overflow_refresh_later();
            }
            if self.notify_stub != 0 {
                let sr = cell(rx - before_w, len - rx + before_w);
                unsafe { MoveWindow(self.notify_stub, sr.left, sr.top, gfx::width(&sr), gfx::height(&sr), 0) };
            }
        }
        self.tray_len = tray_end - rx;
        for &(n, w) in before.iter().rev() {
            self.parts.push((cell(rx - w, w), there[n]));
            rx -= w;
        }
        let limit = rx - self.s(8);
        if cfg.tb_align == 1 {
            // centred like Windows 11, but never into the tray area or over the icons before it
            x = ((len - block) / 2).min(limit - block).max(x);
        }
        self.parts.push((cell(x, btn), Part::Start));
        let sr = cell(x, btn);
        let anchor = self.screen_rect(&sr);
        let mon = self.monitor;
        with(|s| {
            s.start_anchors.retain(|(m, _)| *m != mon);
            s.start_anchors.push((mon, anchor));
        });
        x += btn;
        self.parts.push((cell(x, btn), Part::Search));
        x += btn + self.s(4);
        // ---- app buttons
        let n = self.groups.len() as i32;
        let mut bw = if labels { self.s(170) } else { btn };
        if labels && n > 0 && x + bw * n > limit {
            bw = ((limit - x) / n).max(btn);
        }
        for i in 0..self.groups.len() {
            let w = if labels && self.groups[i].windows.is_empty() { btn } else { bw };
            if x + w > limit {
                break;
            }
            self.parts.push((cell(x, w), Part::Group(i)));
            x += w + self.s(2);
        }
    }
    /// How much of the bar one of the icons beside the clock takes. `th`: how thick the bar is.
    fn icon_room(&self, p: Part, dc: HDC, th: i32, vert: bool) -> i32 {
        match p {
            Part::Plugin(i) => match (self.strip(i), &self.panels[i].gauge) {
                (Some(c), _) => c.fit(th, self.dpi).1 .0 + self.s(8),
                (None, Some(g)) => g.room(dc, &self.fonts, vert),
                _ => self.s(32),
            },
            Part::Lang => self.s(38),
            _ => self.s(32),
        }
    }
    /// The drawing of a plugin that is shown instead of its icon.
    fn strip(&self, i: usize) -> Option<&std::sync::Arc<crate::canvas::Canvas>> {
        self.panels.get(i)?.strip.as_ref().filter(|_| self.strips)
    }
    /// The place of such a drawing at this point of the bar.
    fn strip_place(&self, p: Part, x: i32, y: i32) -> Option<String> {
        let Part::Plugin(i) = p else { return None };
        let c = self.strip(i)?;
        let (dpi, left, top) = strip_at(c, &self.part_rect(p)?, self.dpi);
        c.places(dpi).into_iter().find(|(_, r)| gfx::hit(r, x - left, y - top)).map(|(id, _)| id)
    }
    fn groups_width(&self, cfg: &Config, btn: i32, labels: bool) -> i32 {
        let _ = cfg;
        if labels {
            self.groups.iter().map(|g| if g.windows.is_empty() { btn } else { self.s(170) } + self.s(2)).sum()
        } else {
            self.groups.len() as i32 * (btn + self.s(2))
        }
    }
    fn part_rect(&self, p: Part) -> Option<RECT> {
        self.parts.iter().find(|(_, x)| *x == p).map(|(r, _)| *r)
    }
    /// Mouse move while an app button is held: past the drag threshold the
    /// button follows the cursor and the others make room. True if handled.
    fn group_drag_move(&mut self, x: i32, y: i32) -> bool {
        let vert = is_vertical(edge());
        let Some(d) = self.gdrag.as_mut() else { return false };
        if !d.active {
            let (tx, ty) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
            if (x - d.start.x).abs() <= tx.max(4) && (y - d.start.y).abs() <= ty.max(4) {
                return false;
            }
            d.active = true;
            unsafe { SetCapture(self.hwnd) };
            tooltip::hide();
            preview::hide();
            unsafe { KillTimer(self.hwnd, T_PREVIEW) };
        }
        // The slot under the cursor along the bar (clamped to the first/last button).
        let pos = if vert { y } else { x };
        let slots: Vec<(i32, i32, usize)> = self
            .parts
            .iter()
            .filter_map(|(r, p)| match p {
                Part::Group(i) => Some(if vert { (r.top, r.bottom, *i) } else { (r.left, r.right, *i) }),
                _ => None,
            })
            .collect();
        if let (Some(first), Some(last)) = (slots.first(), slots.last()) {
            let to = if pos < first.0 {
                first.2
            } else if pos >= last.1 {
                last.2
            } else {
                slots.iter().find(|s| pos < s.1).map(|s| s.2).unwrap_or(last.2)
            };
            let d = self.gdrag.as_mut().unwrap();
            d.to = to;
            d.at = pos;
            self.glide.moving = true;
            self.hover = Some(Part::Group(to));
        }
        invalidate(self.hwnd);
        true
    }
    /// What an icon that can be moved is called in the settings.
    fn icon_key(&self, p: Part) -> Option<String> {
        Some(match p {
            Part::Lang => "lang".into(),
            Part::Net => "net".into(),
            Part::Volume => "volume".into(),
            Part::Quick => "quick".into(),
            Part::Battery => "battery".into(),
            Part::Eject => "eject".into(),
            Part::Plugin(i) => plugin_icon(self.panels.get(i)?),
            _ => return None,
        })
    }
    fn side(&self, key: &str) -> Side {
        let on = |s: Side| self.sides[s as usize].iter().any(|k| k == key);
        if on(Side::Start) { Side::Start } else if on(Side::Before) { Side::Before } else { Side::Clock }
    }
    /// The icons that can be moved, from the start of the bar: where each starts, its size and key.
    fn icons(&self, vert: bool) -> Vec<(i32, i32, String)> {
        let mut v: Vec<_> = self.parts.iter().filter_map(|(r, p)| Some((if vert { r.top } else { r.left }, if vert { gfx::height(r) } else { gfx::width(r) }, self.icon_key(*p)?))).collect();
        v.sort_by_key(|x| x.0);
        v
    }
    /// The same as `group_drag_move` for the icons beside the clock.
    fn icon_drag_move(&mut self, x: i32, y: i32) -> bool {
        let vert = is_vertical(edge());
        let Some(d) = self.idrag.as_mut() else { return false };
        if !d.active {
            let (tx, ty) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
            if (x - d.start.x).abs() <= tx.max(4) && (y - d.start.y).abs() <= ty.max(4) {
                return false;
            }
            d.active = true;
            unsafe { SetCapture(self.hwnd) };
            tooltip::hide();
        }
        d.at = if vert { y } else { x };
        let (left, key, was) = (d.at - d.grab, d.key.clone(), d.side);
        // the place nearest to it among the others (they aren't all of the same size), on each side
        let icons = self.icons(vert);
        let me = icons.iter().find(|i| i.2 == key).map_or(0, |i| i.1);
        let sizes = |side: Side| -> Vec<i32> { icons.iter().filter(|i| i.2 != key && self.side(&i.2) == side).map(|i| i.1).collect() };
        let (first, before, last) = (sizes(Side::Start), sizes(Side::Before), sizes(Side::Clock));
        let clock = self.part_rect(Part::Clock).map_or(0, |r| if vert { r.top } else { r.left });
        let tray = clock - last.iter().sum::<i32>() - self.tray_len;
        let mut places = vec![];
        let from = |others: &Vec<i32>, end: i32| end - others.iter().sum::<i32>() - me;
        for (side, others, start) in [(Side::Clock, &last, from(&last, clock)), (Side::Before, &before, from(&before, tray)), (Side::Start, &first, self.s(4))] {
            let mut at = start;
            for n in 0..=others.len() {
                // (only the main bar has the hidden icons: on another one the end of one side is the start of the
                // next, a single place, where the icon stays on the side it is of)
                let same = match side {
                    Side::Before => n == others.len() && was != Side::Before,
                    Side::Clock => n == 0 && was == Side::Before,
                    Side::Start => false,
                };
                if self.primary || !same {
                    places.push((at, n, side));
                }
                at += others.get(n).copied().unwrap_or(0);
            }
        }
        let best = places.iter().min_by_key(|p| ((p.0 - left).abs(), p.2 != was)).map_or((0, was), |p| (p.1, p.2));
        self.icon_ends = (places.iter().map(|p| p.0).min().unwrap_or(0), places.iter().map(|p| p.0).max().unwrap_or(0));
        if let Some(d) = self.idrag.as_mut() {
            (d.to, d.side) = best;
        }
        self.glide.moving = true;
        invalidate(self.hwnd);
        true
    }
    fn hit(&self, x: i32, y: i32) -> Option<Part> {
        self.parts.iter().find(|(r, _)| gfx::hit(r, x, y)).map(|(_, p)| *p)
    }
    fn screen_rect(&self, r: &RECT) -> RECT {
        let mut a = POINT { x: r.left, y: r.top };
        let mut b = POINT { x: r.right, y: r.bottom };
        unsafe {
            ClientToScreen(self.hwnd, &mut a);
            ClientToScreen(self.hwnd, &mut b);
        }
        gfx::rc(a.x, a.y, b.x, b.y)
    }

    // -------------------------------------------------------------- painting
    /// Moves the app buttons and icons in `parts` to where they are drawn: the dragged one under the mouse, on
    /// top of the others, which slide to their places. A click counts where the button belongs.
    fn glide(&mut self, parts: &mut Vec<(RECT, Part)>, vert: bool) {
        use std::sync::atomic::Ordering::SeqCst;
        let start = |r: &RECT| if vert { r.top } else { r.left };
        // (the keys of the icons can't be the ones of an app button)
        let icon = |k: &str| format!("icon:{0}", k);
        let mut slots: Vec<(usize, i32, String)> = vec![];
        for (n, (r, p)) in parts.iter().enumerate() {
            let key = match p {
                Part::Group(i) => self.groups.get(*i).map(|g| g.key.clone()),
                // (these make room for an icon that comes from their other side)
                Part::TrayIcon(i) => Some(icon(&format!("tray/{i}"))),
                Part::Chevron => Some(icon("chevron")),
                Part::Start => Some(icon("start")),
                Part::Search => Some(icon("search")),
                p => self.icon_key(*p).map(|k| icon(&k)),
            };
            if let Some(k) = key {
                slots.push((n, start(r), k));
            }
        }
        let drag = self.gdrag.as_ref().filter(|d| d.active).map(|d| (d.key.clone(), d.at - d.grab));
        let drag = drag.or_else(|| self.idrag.as_ref().filter(|d| d.active).map(|d| (icon(&d.key), d.at - d.grab)));
        if !self.glide.moving {
            // everything is where it belongs
            self.glide.at = slots.into_iter().map(|(_, x, k)| (k, x as f32)).collect();
            return;
        }
        let now = Instant::now();
        let dt = self.glide.last.replace(now).map_or(0.008, |l| (now - l).as_secs_f32()).min(0.05);
        // most of the way in a tenth of a second, slower at the end
        let part = if !animations() { 1.0 } else { 1.0 - (-dt / 0.045).exp() };
        // it stays among its own kind
        let icons = self.idrag.as_ref().is_some_and(|d| d.active);
        let ends = || slots.iter().filter(|s| matches!(parts[s.0].1, Part::Group(_))).map(|s| s.1);
        let (lo, hi) = if icons { self.icon_ends } else { (ends().min().unwrap_or(0), ends().max().unwrap_or(0)) };
        let mut at = HashMap::new();
        let mut away = false;
        let mut top = None;
        for (n, x, key) in slots {
            let mut p = self.glide.at.get(&key).copied().unwrap_or(x as f32);
            match &drag {
                Some((k, mouse)) if *k == key => {
                    p = (*mouse).clamp(lo, hi) as f32;
                    top = Some(n);
                }
                _ => {
                    p += (x as f32 - p) * part;
                    if (p - x as f32).abs() < 0.5 {
                        p = x as f32;
                    } else {
                        away = true;
                    }
                }
            }
            let d = p.round() as i32 - x;
            let r = &mut parts[n].0;
            *r = if vert { gfx::rc(r.left, r.top + d, r.right, r.bottom + d) } else { gfx::rc(r.left + d, r.top, r.right + d, r.bottom) };
            at.insert(key, p);
        }
        if let Some(n) = top {
            let x = parts.remove(n);
            parts.push(x);
        }
        self.glide.at = at;
        if away {
            if !self.glide.frames.swap(true, SeqCst) {
                let (frames, h) = (self.glide.frames.clone(), self.hwnd);
                std::thread::spawn(move || {
                    while frames.load(SeqCst) && unsafe { IsWindow(h) } != 0 {
                        crate::slide::wait_frame();
                        invalidate(h);
                    }
                });
            }
        } else {
            self.glide.frames.store(false, SeqCst);
            self.glide.last = None;
            self.glide.moving = drag.is_some();
        }
    }
    fn paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let wdc = BeginPaint(self.hwnd, &mut ps);
            let r = client_rect(self.hwnd);
            let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
            self.layout(dc);
            if crate::reader::requested(self.hwnd) { crate::reader::update(self.hwnd, tr!("Taskbar"), self.reader_items()); }
            self.draw(dc, &r);
            self.bb.present(wdc, &ps.rcPaint);
            EndPaint(self.hwnd, &ps);
        }
    }
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        let cfg = config::shared();
        let bg = t.taskbar;
        gfx::fill(dc, r, bg);
        let e = edge_of(&cfg);
        let vert = is_vertical(e);
        match e {
            config::EDGE_TOP => gfx::hline(dc, r.left, r.right, r.bottom - 1, t.border),
            config::EDGE_LEFT => gfx::vline(dc, r.right - 1, r.top, r.bottom, t.border),
            config::EDGE_RIGHT => gfx::vline(dc, r.left, r.top, r.bottom, t.border),
            _ => gfx::hline(dc, r.left, r.right, r.top, t.border),
        }
        let mut parts = self.parts.clone();
        self.glide(&mut parts, vert);
        let s = |v| sc(v, self.dpi);
        let icon_px = s(24);
        let (net, vol, battery, unread, active_start) = with(|sh| (sh.net, sh.vol, sh.battery, sh.unread, startmenu::is_open())).unwrap_or((Net::Ethernet, None, None, 0, false));
        let dragged = crate::traydrag::dragging_key();
        // Where a dragged tray icon would land on the bar.
        if let (true, Some((false, k))) = (self.primary, crate::traydrag::target()) {
            let tray: Vec<RECT> = parts.iter().filter(|(_, p)| matches!(p, Part::TrayIcon(_))).map(|(r, _)| *r).rev().collect();
            let mark = if let Some(r) = tray.get(k) {
                if vert { gfx::rc(r.left + s(6), r.top - s(1), r.right - s(6), r.top + s(1)) } else { gfx::rc(r.left - s(1), r.top + s(8), r.left + s(1), r.bottom - s(8)) }
            } else if let Some(r) = tray.last() {
                if vert { gfx::rc(r.left + s(6), r.bottom - s(1), r.right - s(6), r.bottom + s(1)) } else { gfx::rc(r.right - s(1), r.top + s(8), r.right + s(1), r.bottom - s(8)) }
            } else if let Some((r, _)) = parts.iter().find(|(_, p)| *p == Part::Chevron) {
                if vert { gfx::rc(r.left + s(6), r.bottom - s(1), r.right - s(6), r.bottom + s(1)) } else { gfx::rc(r.right - s(1), r.top + s(8), r.right + s(1), r.bottom - s(8)) }
            } else {
                RECT::default()
            };
            gfx::round_fill(dc, &mark, s(1), t.accent);
        }
        for (pr, p) in parts {
            let hot = self.hover == Some(p);
            let pressed = self.pressed == Some(p) && hot;
            let cell = gfx::inflate(&pr, -s(2), -s(4));
            let hover_bg = |dc| {
                if pressed {
                    gfx::round_fill(dc, &cell, s(4), t.press);
                } else if hot {
                    gfx::round_fill(dc, &cell, s(4), t.hover);
                }
            };
            match p {
                Part::Start => {
                    if active_start {
                        gfx::round_fill(dc, &cell, s(4), t.hover);
                    } else {
                        hover_bg(dc);
                    }
                    let lr = gfx::rcw((pr.left + pr.right - s(18)) / 2, (pr.top + pr.bottom - s(18)) / 2, s(18), s(18));
                    gfx::draw_logo(dc, &lr, t.accent, self.dpi);
                }
                Part::Search => {
                    hover_bg(dc);
                    gfx::glyph(dc, self.fonts.icon, g::SEARCH, &pr, t.text);
                }
                Part::Group(i) => {
                    let Some(gr) = self.groups.get(i) else { continue };
                    let running = !gr.windows.is_empty();
                    let (badge, progress) = crate::taskband::of(&gr.windows);
                    // it asks for attention: a soft red, with a bright bar at its edge
                    let alert = if t.dark { rgb(0xFF, 0x8A, 0x94) } else { rgb(0xC4, 0x2B, 0x3A) };
                    if gr.flashing {
                        gfx::round_fill(dc, &cell, s(6), gfx::blend(alert, t.taskbar, if hot { 0.46 } else { 0.36 }));
                        gfx::round_frame(dc, &cell, s(6), gfx::blend(alert, t.taskbar, 0.55));
                    } else if gr.active {
                        gfx::round_fill(dc, &cell, s(4), if hot { t.sel_hover } else { t.sel });
                    } else {
                        hover_bg(dc);
                    }
                    let labels = !vert && cfg.tb_labels && running;
                    let ix = if labels { cell.left + s(8) } else { (pr.left + pr.right - icon_px) / 2 };
                    let iy = (pr.top + pr.bottom - icon_px) / 2;
                    if gr.icon != 0 {
                        crate::thumbs::draw_hicon(dc, gr.icon, ix, iy, icon_px);
                    } else {
                        gfx::glyph(dc, self.fonts.icon_lg, g::APPS, &gfx::rcw(ix, iy, icon_px, icon_px), t.dim);
                    }
                    if labels {
                        let lr = gfx::rc(ix + icon_px + s(8), cell.top, cell.right - s(6), cell.bottom);
                        gfx::label(dc, &gr.title, &lr, t.text, self.fonts.ui);
                    }
                    if let Some(p) = progress {
                        use crate::taskband::Progress;
                        let (color, part) = match p {
                            Progress::Busy => (gfx::blend(t.accent, t.taskbar, 0.6), 100),
                            Progress::Normal(v) => (rgb(0x3F, 0xB9, 0x50), v),
                            Progress::Error(v) => (rgb(0xE5, 0x48, 0x4D), v),
                            Progress::Paused(v) => (rgb(0xE8, 0xB3, 0x39), v),
                        };
                        let y = if e == config::EDGE_TOP { cell.top } else { cell.bottom - s(3) };
                        let track = gfx::rc(cell.left + s(4), y, cell.right - s(4), y + s(3));
                        gfx::round_fill(dc, &track, s(2), gfx::blend(t.text, t.taskbar, 0.2));
                        let w = gfx::width(&track) * part as i32 / 100;
                        if w > 0 {
                            gfx::round_fill(dc, &gfx::rcw(track.left, y, w, s(3)), s(2), color);
                        }
                    }
                    // a Store app's own number or sign, also when it isn't running
                    let sign = if badge == 0 { crate::wpn::badge(&[&gr.key, gr.launch.as_deref().unwrap_or("")]) } else { None };
                    if let Some(b) = sign {
                        use crate::wpn::Badge;
                        let (text, font, warn) = match b {
                            Badge::Number(n) => (if n > 99 { "99+".to_string() } else { n.to_string() }, self.fonts.badge, true),
                            Badge::Sign(c, warn) => (c.to_string(), self.fonts.badge_icon, warn),
                        };
                        let h = s(15);
                        let w = (gfx::measure(dc, font, &text) + s(7)).max(h);
                        let x = (ix + icon_px + s(6) - w).min(pr.right - w).max(pr.left);
                        let y = (iy - s(5)).max(pr.top + s(1));
                        let r = gfx::rcw(x, y, w, h);
                        // (a rim in the color of the bar keeps it apart from the icon)
                        gfx::round_fill(dc, &gfx::inflate(&r, s(1), s(1)), s(8), t.taskbar);
                        gfx::round_fill(dc, &r, h / 2, if warn { rgb(0xD1, 0x34, 0x38) } else { t.accent });
                        gfx::text(dc, &text, &r, if warn { rgb(255, 255, 255) } else { t.accent_text }, font, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX);
                    }
                    if badge != 0 {
                        // on the corner of the icon, inside of the button
                        let px = s(16);
                        let x = (ix + icon_px - s(9)).min(pr.right - px);
                        let y = (iy - s(6)).max(pr.top + s(1));
                        crate::thumbs::draw_hicon(dc, badge, x, y, px);
                    }
                    // (a progress takes the place of the bar below)
                    if running && (vert || progress.is_none()) {
                        // running indicator: wide for the active group, short otherwise
                        let w = if gr.active { s(16) } else { s(6) };
                        let w = if gr.windows.len() > 1 && !gr.active { s(10) } else { w };
                        let w = if gr.flashing { s(20) } else { w };
                        let color = if gr.flashing { alert } else if gr.active { t.accent } else { t.dim };
                        if vert {
                            // a short vertical bar on the left of the button
                            let cy = (pr.top + pr.bottom) / 2;
                            let x = cell.left;
                            gfx::round_fill(dc, &gfx::rc(x, cy - w / 2, x + s(3), cy + w / 2), s(2), color);
                        } else {
                            let y = if e == config::EDGE_TOP { cell.top } else { cell.bottom - s(3) };
                            let cx = if labels { (cell.left + cell.right) / 2 } else { (pr.left + pr.right) / 2 };
                            gfx::round_fill(dc, &gfx::rc(cx - w / 2, y, cx + w / 2, y + s(3)), s(2), color);
                        }
                    }
                }
                Part::Chevron => {
                    hover_bg(dc);
                    let gl = match e {
                        config::EDGE_TOP => g::CHEVRON_DOWN,
                        config::EDGE_LEFT => g::CHEVRON_RIGHT,
                        config::EDGE_RIGHT => g::CHEVRON_LEFT,
                        _ => g::CHEVRON_UP,
                    };
                    gfx::glyph(dc, self.fonts.icon_sm, gl, &pr, t.text);
                }
                Part::TrayIcon(i) => {
                    let (ic, key) = with(|sh| sh.tray.icons.get(i).map(|x| (x.icon, x.key.clone()))).flatten().unwrap_or((0, String::new()));
                    if dragged.as_deref() == Some(key.as_str()) {
                        // the icon is being dragged: leave its slot empty
                        continue;
                    }
                    hover_bg(dc);
                    let ip = s(16);
                    if ic != 0 {
                        crate::thumbs::draw_hicon(dc, ic, (pr.left + pr.right - ip) / 2, (pr.top + pr.bottom - ip) / 2, ip);
                    }
                }
                Part::Lang => {
                    hover_bg(dc);
                    let code = crate::inputlang::all().get(crate::inputlang::now()).map(|i| i.code.clone()).unwrap_or_default();
                    gfx::text(dc, &code, &pr, t.text, self.fonts.small, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                }
                Part::Eject => { hover_bg(dc); gfx::glyph(dc, self.fonts.icon, '\u{E74C}', &pr, t.text); }
                Part::Net => {
                    hover_bg(dc);
                    let gl = match net {
                        Net::Wifi => g::WIFI,
                        Net::Ethernet => g::ETHERNET,
                        Net::Local | Net::None => g::NO_NET,
                    };
                    gfx::glyph(dc, self.fonts.icon, gl, &pr, t.text);
                }
                Part::Volume => {
                    hover_bg(dc);
                    let gl = match vol {
                        Some((_, true)) | None => g::MUTE,
                        Some((v, _)) if v <= 0.01 => g::VOLUME0,
                        Some((v, _)) if v < 0.34 => g::VOLUME1,
                        Some((v, _)) if v < 0.67 => g::VOLUME2,
                        _ => g::VOLUME3,
                    };
                    gfx::glyph(dc, self.fonts.icon, gl, &pr, t.text);
                }
                Part::Plugin(i) if self.strip(i).is_some() => {
                    if let Some(c) = self.strip(i) {
                        let (dpi, x, y) = strip_at(c, &pr, self.dpi);
                        c.draw(dc, x, y, dpi, &t, if hot { &self.strip_hot } else { "" });
                    }
                }
                Part::Plugin(i) => {
                    hover_bg(dc);
                    if let Some(gauge) = self.panels.get(i).and_then(|d| d.gauge.as_ref()) {
                        gauge.draw(dc, &pr, &self.fonts, &t);
                    } else if let Some(d) = self.panels.get(i) {
                        crate::panelview::panel_icon(dc, d, self.fonts.icon, &pr, s(16), t.text);
                    }
                }
                Part::Quick => {
                    hover_bg(dc);
                    gfx::glyph(dc, self.fonts.icon, '\u{F0E2}', &pr, t.text);
                }
                Part::Battery => {
                    hover_bg(dc);
                    if let Some((pct, charging)) = battery {
                        let idx = ((pct as usize + 5) / 10).min(10);
                        let gl = if charging { g::BATTERY_CHARGING[idx] } else { g::BATTERY[idx] };
                        gfx::glyph(dc, self.fonts.icon, gl, &pr, if pct <= 10 && !charging { t.danger } else { t.text });
                    }
                }
                Part::Clock => {
                    hover_bg(dc);
                    let tall = gfx::height(&pr) >= s(38);
                    if vert {
                        let mid = (pr.top + pr.bottom) / 2;
                        gfx::text(dc, &self.clock_text.0, &gfx::rc(pr.left, pr.top, pr.right, mid + s(1)), t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_BOTTOM);
                        gfx::text(dc, &self.clock_text.1, &gfx::rc(pr.left, mid + s(1), pr.right, pr.bottom), t.dim, self.fonts.small, DT_SINGLELINE | DT_CENTER | DT_TOP);
                    } else if tall {
                        let mid = (pr.top + pr.bottom) / 2;
                        gfx::text(dc, &self.clock_text.0, &gfx::rc(pr.left, pr.top, pr.right, mid + s(1)), t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_BOTTOM);
                        gfx::text(dc, &self.clock_text.1, &gfx::rc(pr.left, mid + s(1), pr.right, pr.bottom), t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_TOP);
                    } else {
                        gfx::text(dc, &self.clock_text.0, &pr, t.text, self.fonts.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                    }
                }
                Part::Bell => {
                    hover_bg(dc);
                    let dnd = crate::quiet::on();
                    gfx::glyph(dc, self.fonts.icon, if dnd { g::BELL_OFF } else { g::BELL }, &pr, t.text);
                    if unread > 0 {
                        // (as wide as the number needs, like the ones of the app buttons)
                        let n = if unread > 9 { "9+".to_string() } else { unread.to_string() };
                        let h = s(15);
                        let w = (gfx::measure(dc, self.fonts.badge, &n) + s(7)).max(h);
                        let b = gfx::rcw((pr.right - s(11) - w / 2).min(pr.right - s(1) - w), pr.top + s(5), w, h);
                        gfx::round_fill(dc, &gfx::inflate(&b, s(1), s(1)), s(8), t.taskbar);
                        gfx::round_fill(dc, &b, h / 2, t.accent);
                        gfx::text(dc, &n, &b, t.accent_text, self.fonts.badge, DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOPREFIX);
                    }
                }
                Part::ShowDesktop => {
                    if hot {
                        gfx::fill(dc, &pr, t.hover);
                    }
                    if vert {
                        gfx::hline(dc, pr.left + s(10), pr.right - s(10), pr.top, t.border);
                    } else {
                        gfx::vline(dc, pr.left, pr.top + s(10), pr.bottom - s(10), t.border);
                    }
                }
            }
            if self.key_part == Some(p) { gfx::round_frame(dc, &gfx::inflate(&pr, -s(2), -s(2)), s(8), t.accent); }
        }
    }

    // -------------------------------------------------------------- for screen readers
    fn reader_key(&self, p: Part) -> usize {
        crate::reader::key(&match p {
            Part::Group(i) => format!("group {}", self.groups.get(i).map_or("", |g| &g.key)),
            Part::TrayIcon(i) => format!("tray {}", with(|s| s.tray.icons.get(i).map(|x| format!("{} {} {}", x.key, x.hwnd, x.uid))).flatten().unwrap_or_default()),
            _ => format!("{p:?}"),
        })
    }
    fn reader_items(&self) -> Vec<crate::reader::Item> {
        let mut parts: Vec<&(RECT, Part)> = self.parts.iter().collect();
        parts.sort_by_key(|(r, _)| if is_vertical(edge()) { r.top } else { r.left });
        parts.into_iter().map(|&(rect, p)| {
            let name = self.tooltip_for(p);
            let pressed = match p { Part::Start => startmenu::is_open(), Part::Group(i) => self.groups.get(i).is_some_and(|g| g.active), _ => false };
            crate::reader::Item { key: self.reader_key(p), name: if name.is_empty() { tr!("Notification area icon").into() } else { name }, role: crate::reader::BUTTON, rect, pressed,
                toggle: matches!(p, Part::Start | Part::Group(_)), focused: self.key_part == Some(p), selected: false, invoke: true }
        }).collect()
    }
    // -------------------------------------------------------------- input
    fn tooltip_for(&self, p: Part) -> String {
        match p {
            Part::Start => tr!("Start").into(),
            Part::Search => tr!("Search").into(),
            Part::Group(i) => self.groups.get(i).map(|g| if g.windows.len() > 1 { tf!("{0} ({1} windows)", g.title, g.windows.len()) } else { g.title.clone() }).unwrap_or_default(),
            Part::Chevron => tr!("Show hidden icons").into(),
            Part::Eject => tr!("Safely Remove Hardware").into(),
            Part::TrayIcon(i) => with(|s| s.tray.icons.get(i).filter(|x| x.show_tip).map(|x| x.tip.clone())).flatten().unwrap_or_default(),
            Part::Lang => crate::inputlang::all().get(crate::inputlang::now()).map(|i| tf!("{0}\n{1}\nTo switch, press Win+Space", i.language, i.layout)).unwrap_or_default(),
            Part::Net => match with(|s| s.net).unwrap_or(Net::None) {
                Net::Wifi => tr!("Wi-Fi: Internet access").into(),
                Net::Ethernet => tr!("Network: Internet access").into(),
                Net::Local => tr!("Network: No internet").into(),
                Net::None => tr!("Not connected").into(),
            },
            Part::Volume => match with(|s| s.vol).flatten() {
                Some((_, true)) => tr!("Volume: muted").into(),
                Some((v, _)) => tf!("Volume: {0}%", (v * 100.0).round() as i32),
                None => tr!("No audio device").into(),
            },
            Part::Plugin(i) => self.panels.get(i).map(|d| d.tip.clone()).unwrap_or_default(),
            Part::Quick => tr!("Quick settings").into(),
            Part::Battery => match with(|s| s.battery).flatten() {
                Some((p, true)) => tf!("{0}% available (plugged in)", p),
                Some((p, false)) => tf!("{0}% remaining", p),
                None => String::new(),
            },
            Part::Clock => {
                let st = local_time();
                let clocks = crate::clocks::extra();
                let mut tip = fmt_long_date(&st);
                if !clocks.is_empty() {
                    tip += &tf!("\n\nLocal time: {0}", fmt_clock_st(&st, false));
                    for (name, time) in clocks {
                        tip += &format!("\n{name}: {time}");
                    }
                }
                tip
            }
            Part::Bell => {
                let n = with(|s| s.unread).unwrap_or(0);
                if crate::quiet::on() {
                    crate::quiet::text()
                } else if n == 0 {
                    tr!("No new notifications").into()
                } else {
                    tf!("{0} new notification(s)", n)
                }
            }
            Part::ShowDesktop => tr!("Show desktop").into(),
        }
    }
    fn show_tip(&self, p: Part) {
        let text = self.tooltip_for(p);
        // a tip would cover the panel that is open above the bar
        if text.is_empty() || crate::quick::is_open() || crate::plugpanel::is_open() {
            tooltip::hide();
            return;
        }
        let Some(r) = self.part_rect(p) else { return };
        let sr = self.screen_rect(&r);
        tooltip::show_beside(&text, &sr, edge());
    }
    fn tray_mouse(&self, i: usize, msg: u32) {
        let p = cursor_pos();
        with(|s| {
            if let Some(it) = s.tray.icons.get(i) {
                tray::send_mouse(it, msg, p.x, p.y);
            }
        });
    }
    fn anchor(&self, p: Part) -> RECT {
        self.part_rect(p).map(|r| self.screen_rect(&r)).unwrap_or_else(|| window_rect(self.hwnd))
    }
    fn click(&mut self, p: Part, shift: bool) {
        tooltip::hide();
        match p {
            Part::Start => startmenu::toggle(self.monitor, false),
            Part::Search => startmenu::toggle(self.monitor, true),
            Part::Group(i) => {
                let Some(gr) = self.groups.get(i).cloned() else { return };
                if gr.windows.len() <= 1 || shift {
                    preview::hide();
                }
                if gr.windows.is_empty() || shift {
                    if let Some(l) = &gr.launch {
                        launch(l);
                    }
                    return;
                }
                if gr.windows.len() == 1 {
                    let h = gr.windows[0];
                    let active = with(|s| s.active).unwrap_or(0);
                    let fg = unsafe { GetForegroundWindow() };
                    if (h == active || h == fg) && unsafe { IsIconic(h) } == 0 {
                        minimize_window(h);
                    } else {
                        activate_window(h);
                    }
                    return;
                }
                // Several windows: show the previews (or a list when previews are off).
                if config::get().tb_previews {
                    self.open_preview(i);
                    return;
                }
                let r = self.anchor(p);
                let m = Menu::new();
                let titles: Vec<(HWND, String)> = with(|s| gr.windows.iter().map(|&h| (h, s.tasks.iter().find(|t| t.hwnd == h).map(|t| t.title.clone()).unwrap_or_default())).collect()).unwrap_or_default();
                let active = with(|s| s.active).unwrap_or(0);
                for (k, (h, t)) in titles.iter().enumerate() {
                    let label = if t.is_empty() { "(untitled)".to_string() } else { t.replace('&', "&&") };
                    m.check(1 + k, &label, *h == active);
                }
                m.sep().item(900, tr!("Minimize all")).item(901, tr!("Close all windows"));
                with(|s| s.popup_open = true);
                let id = self.show_menu(&m, &r);
                with(|s| s.popup_open = false);
                match id {
                    900 => gr.windows.iter().for_each(|&h| minimize_window(h)),
                    901 => gr.windows.iter().for_each(|&h| close_window(h)),
                    k if k >= 1 && k <= titles.len() => activate_window(titles[k - 1].0),
                    _ => {}
                }
            }
            Part::Chevron => {
                let r = self.anchor(p);
                flyouts::show_overflow(r);
            }
            Part::Eject => { let a = self.anchor(p); let (x, y) = beside(&a); crate::eject::menu(self.hwnd, x, y); }
            Part::TrayIcon(i) => self.tray_mouse(i, WM_LBUTTONUP),
            Part::Lang => flyouts::show_inputs(self.anchor(p)),
            Part::Net => crate::quick::toggle(self.anchor(p), crate::quick::Entry::Network),
            Part::Volume => crate::quick::toggle(self.anchor(p), crate::quick::Entry::Volume),
            Part::Plugin(i) => {
                if let Some(d) = self.panels.get(i).cloned() {
                    crate::plugpanel::toggle(self.anchor(p), d);
                }
            }
            Part::Quick => crate::quick::toggle(self.anchor(p), crate::quick::Entry::Quick),
            Part::Battery => crate::quick::toggle(self.anchor(p), crate::quick::Entry::Battery),
            Part::Clock => flyouts::show_calendar(self.anchor(p)),
            Part::Bell => flyouts::show_notifications(self.anchor(p)),
            Part::ShowDesktop => toggle_show_desktop(),
        }
        invalidate(self.hwnd);
    }
    fn layout_now(&mut self) {
        unsafe {
            let dc = GetDC(self.hwnd);
            self.layout(dc);
            ReleaseDC(self.hwnd, dc);
        }
    }
    fn open_preview(&mut self, i: usize) {
        let Some(gr) = self.groups.get(i) else { return };
        if gr.windows.is_empty() {
            return;
        }
        let anchor = self.anchor(Part::Group(i));
        preview::show(self.monitor, anchor, gr.windows.clone());
    }
    fn show_menu(&self, m: &Menu, anchor: &RECT) -> usize {
        preview::hide();
        menu_at(self.hwnd, m, anchor)
    }
    fn right_click(&mut self, p: Option<Part>) {
        tooltip::hide();
        let cur = cursor_pos();
        // Anchor on the bar's inner edge at the cursor, so the menu opens
        // beside the bar instead of overlapping it.
        let br = window_rect(self.hwnd);
        let anchor = if p.is_some() && p == self.key_part { self.anchor(p.unwrap()) } else if is_vertical(edge()) { gfx::rc(br.left, cur.y, br.right, cur.y) } else { gfx::rc(cur.x, br.top, cur.x, br.bottom) };
        match p {
            Some(Part::TrayIcon(i)) => {
                if self.key_part == p {
                    with(|s| { if let Some(it) = s.tray.icons.get(i) { for m in [WM_RBUTTONDOWN, WM_RBUTTONUP] { tray::send_mouse(it, m, (anchor.left + anchor.right) / 2, (anchor.top + anchor.bottom) / 2); } } });
                } else {
                    self.tray_mouse(i, WM_RBUTTONDOWN);
                    self.tray_mouse(i, WM_RBUTTONUP);
                }
            }
            Some(Part::Group(i)) => {
                let Some(gr) = self.groups.get(i).cloned() else { return };
                preview::hide();
                // what the program offers (its jump list), then what can be done with the button
                let list = crate::jumplist::of(jump_program(&gr));
                let mut m = list.as_ref().map(|l| l.menu()).unwrap_or_default();
                let mut item = |id, text: &str, icon| m.push(PItem::new(id, text, icon));
                if let Some(l) = &gr.launch {
                    let open = tf!("Open {0}", if gr.title.is_empty() { file_name(l) } else { trim_title(&gr.title) }).replace('&', "&&");
                    item(1, &open, if gr.icon != 0 { Icon::HIcon(gr.icon) } else { Icon::None });
                }
                if gr.pin.is_some() {
                    item(2, tr!("Unpin from taskbar"), Icon::Glyph(g::UNPIN));
                } else if gr.launch.is_some() {
                    item(3, tr!("Pin to taskbar"), Icon::Glyph(g::PIN));
                }
                if gr.launch.as_ref().is_some_and(|l| !l.to_ascii_lowercase().starts_with("shell:")) {
                    item(5, tr!("Open file location"), Icon::Glyph(g::FOLDER));
                }
                if !gr.windows.is_empty() {
                    m.push(PItem::sep());
                    m.push(PItem::new(4, if gr.windows.len() == 1 { tr!("Close window") } else { tr!("Close all windows") }, Icon::Glyph(g::CLOSE)));
                }
                with(|s| s.popup_open = true);
                let (x, y) = beside(&anchor);
                let id = crate::popmenu::track(self.hwnd, x, y, m, &mut |_| vec![], false).unwrap_or(0);
                with(|s| s.popup_open = false);
                if list.as_ref().is_some_and(|l| l.chosen(id)) {
                    return;
                }
                match id {
                    1 => {
                        if let Some(l) = &gr.launch {
                            launch(l)
                        }
                    }
                    2 => {
                        if let Some(pi) = gr.pin {
                            config::update(|c| {
                                if pi < c.pinned.len() {
                                    c.pinned.remove(pi);
                                }
                            });
                        }
                    }
                    3 => {
                        if let Some(l) = gr.launch.as_ref().map(|l| crate::applink::real(l)) {
                            config::update(|c| {
                                if !c.pinned.iter().any(|x| x.eq_ignore_ascii_case(&l)) {
                                    c.pinned.push(l)
                                }
                            });
                        }
                    }
                    4 => gr.windows.iter().for_each(|&h| close_window(h)),
                    5 => {
                        if let Some(l) = &gr.launch {
                            if let Some(par) = parent_path(l) {
                                crate::fm::open_window(crate::vfs::Loc::Local(par), Some(file_name(l).to_string()));
                            }
                        }
                    }
                    _ => {}
                }
            }
            Some(Part::Start) => {
                with(|s| s.popup_open = true);
                let m = quick_menu();
                let id = self.show_menu(&m, &anchor);
                with(|s| s.popup_open = false);
                run_quick(id);
            }
            _ => {
                with(|s| s.popup_open = true);
                // right at the cursor, over the bar
                let chosen = crate::tbmenu::show(self.hwnd, cur.x, cur.y, self.s(16));
                with(|s| s.popup_open = false);
                if let Some(c) = chosen {
                    crate::tbmenu::run(self.hwnd, c);
                }
            }
        }
        invalidate(self.hwnd);
    }
}

/// The mark of the windows that stay above the taskbar, which reads it whenever it comes to the front. A property, so
/// that it also works for windows of our other processes.
const ABOVE: &str = "RustyExplorerAboveTaskbar";
/// Keep a topmost window of ours above the taskbar, for as long as it is there.
pub fn keep_above(h: HWND) {
    unsafe { SetPropW(h, wz(ABOVE).as_ptr(), 1) };
}
fn is_topmost(h: HWND) -> bool {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
}
/// The lowest of those on the screen.
fn lowest_above() -> Option<HWND> {
    struct Look {
        name: Vec<u16>,
        found: HWND,
    }
    // from the front to the back
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let l = &mut *(lp as *mut Look);
        if GetPropW(h, l.name.as_ptr()) != 0 && IsWindowVisible(h) != 0 && is_topmost(h) {
            l.found = h;
        }
        1
    }
    let mut l = Look { name: wz(ABOVE), found: 0 };
    unsafe { EnumWindows(each, &mut l as *mut Look as LPARAM) };
    (l.found != 0).then_some(l.found)
}

/// Where a menu of ours opens: it goes to the side of this point where there is room, away from the bar.
fn beside(anchor: &RECT) -> (i32, i32) {
    match edge() {
        config::EDGE_TOP => (anchor.left, anchor.bottom),
        config::EDGE_LEFT => (anchor.right, anchor.top),
        _ => (anchor.left, anchor.top),
    }
}
fn trim_title(t: &str) -> &str {
    // "Document - App" -> "App"
    t.rsplit(" - ").next().unwrap_or(t)
}

pub fn launch(path: &str) {
    let real = crate::applink::real(path.trim());
    let p = real.as_str();
    if opens_file_explorer(p) {
        crate::fm::open_window(crate::fm::start_loc(), None);
        return;
    }
    if opens_control_panel(p) {
        crate::cpanel::open_command(p);
        return;
    }
    if opens_settings(p) {
        crate::cpanel::open_uri("ms-settings:");
        return;
    }
    if crate::standin::launch(p) {
        return;
    }
    // Windows' own apps answer when they have started: never wait for that on this thread
    let low = p.to_ascii_lowercase();
    if crate::util::packaged_app_id(p).is_some() || low.starts_with("ms-") || low == "calculator:" {
        // Started with a key, while another program is in front: its window would open behind and
        // flash. Take the front meanwhile, and `came_from_launch` hands it over.
        LAUNCHED.store(unsafe { GetTickCount64() }, std::sync::atomic::Ordering::SeqCst);
        if window_pid(unsafe { GetForegroundWindow() }) != unsafe { GetCurrentProcessId() } {
            force_foreground(primary());
        }
        let p = p.to_string();
        std::thread::spawn(move || {
            com_init();
            launch_app(&p);
        });
        return;
    }
    let ok = if p.to_ascii_lowercase().starts_with("shell:") || p.contains("://") || path_exists(&expand_env(p)) {
        let full = expand_env(p);
        let dir = parent_path(&full).filter(|d| is_dir(d));
        shell_exec(0, &full, "", None, dir.as_deref())
    } else {
        run_command(0, p)
    };
    if !ok {
        crate::notify::send_warning("Couldn't start", &format!("{p}\n{}", last_error()), "Rusty Explorer", crate::notify::Action::None);
    }
}

/// When `launch` last started a packaged app.
static LAUNCHED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// A window flashes because Windows didn't let it come to the front: is it the app just started,
/// with the taskbar still in front waiting for it?
fn came_from_launch() -> bool {
    let t = LAUNCHED.load(std::sync::atomic::Ordering::SeqCst);
    t != 0 && unsafe { GetTickCount64() } - t < 15_000 && unsafe { GetForegroundWindow() } == primary()
}

/// Start a program as administrator, and say so when that fails (not when the user said no to Windows' question).
pub fn launch_admin(exe: &str, args: &str, dir: Option<String>) {
    let (exe, args) = (exe.to_string(), args.to_string());
    std::thread::spawn(move || {
        com_init();
        if shell_exec(0, &exe, &args, Some("runas"), dir.as_deref()) {
            return;
        }
        let code = unsafe { GetLastError() };
        if code != ERROR_CANCELLED {
            warn!("a program didn't start as administrator: {code}");
            crate::notify::send_warning("Couldn't start", &format!("{exe}\n{}", error_text(code)), "Rusty Explorer", crate::notify::Action::None);
        }
    });
}

/// Start a packaged app or a Settings page (see `apphost`).
fn launch_app(p: &str) {
    if shell_exec(0, p, "", None, None) {
        return;
    }
    let why = last_error();
    let host = crate::apphost::ready();
    warn!("{p} didn't start: {why} (app host: {host})");
    let mut body = format!("{p}\n{why}");
    if !host {
        body += tr!("\nThis Windows has no ShellAppRuntime.exe, which its own apps need when Rusty Explorer is the shell.");
        // the nearest thing Rusty Explorer has itself
        if p.eq_ignore_ascii_case("ms-settings:personalization") {
            crate::cpanel::open_own("Desktop and colors");
        } else if p.to_ascii_lowercase().starts_with("ms-settings:") {
            crate::cpanel::open(None);
        }
    }
    crate::notify::send_warning("Couldn't start", &body, "Rusty Explorer", crate::notify::Action::None);
}

/// Windows' Settings app (its Start entry or a pin of it, with or without `shell:AppsFolder\`): the
/// Settings of our Control Panel open instead.
pub fn opens_settings(p: &str) -> bool {
    let l = p.trim().to_ascii_lowercase();
    l.trim_start_matches("shell:appsfolder\\").starts_with("windows.immersivecontrolpanel_")
}

/// The Windows Control Panel (its Start entry, control.exe, a shortcut to either): Rusty
/// Explorer's Control Panel opens instead. control.exe hands its work to explorer.exe, so on its
/// own it does nothing while Rusty Explorer is the shell.
pub fn opens_control_panel(p: &str) -> bool {
    let raw = p.trim();
    let l = raw.trim_matches('"').to_ascii_lowercase();
    if l == r"shell:appsfolder\microsoft.windows.controlpanel"
        || l == "shell:controlpanelfolder"
        || l.ends_with("::{26ee0668-a00a-44d7-9371-beb064c98683}")
        || l.ends_with("::{5399e694-6ce5-4d6c-8fce-1d8870fdcba0}")
    {
        return true;
    }
    let target = if l.ends_with(".lnk") {
        match crate::fileops::resolve_lnk(raw.trim_matches('"')) {
            Some(t) => t,
            None => return false,
        }
    } else {
        // "control", "control.exe", a full path, or a command line ("control /name ...")
        crate::util::split_command(raw).0
    };
    let name = file_name(&target).to_ascii_lowercase();
    // and its Folder Options: "rundll32 shell32.dll,Options_RunDLL 0"
    name == "control.exe" || name == "control" || (name.starts_with("rundll32") && l.contains("options_rundll"))
}

/// Whose jump list belongs to a button.
fn jump_program(gr: &Group) -> crate::jumplist::Program {
    let launch = gr.launch.clone().unwrap_or_default();
    let low = launch.to_ascii_lowercase();
    let exe = gr.windows.first().and_then(|&h| process_path(window_pid(h))).filter(|p| !p.to_ascii_lowercase().ends_with("\\applicationframehost.exe"));
    let shortcut = low.ends_with(".lnk");
    let target = if shortcut { crate::fileops::resolve_lnk(&launch) } else { Some(launch.clone()) }.filter(|p| p.to_ascii_lowercase().ends_with(".exe"));
    let exe = exe.or(target);
    let mut ids: Vec<String> = gr.windows.first().and_then(|&h| window_aumid(h).or_else(|| process_aumid(window_pid(h)))).into_iter().collect();
    if low.starts_with("shell:appsfolder\\") {
        ids.push(launch["shell:appsfolder\\".len()..].to_string());
    } else if shortcut {
        ids.push(crate::applink::id_of(&launch));
    }
    let packaged = ids.iter().find(|i| i.contains('!')).cloned();
    if let Some(e) = &exe {
        ids.extend([notify::id_of_path(e), e.clone()]);
    }
    ids.retain(|i| !i.is_empty());
    // our own windows are the file manager's, but for the ones with an id of their own (Control Panel...)
    let apart = ids.first().is_some_and(|i| crate::applink::is_apart(i));
    let folders = opens_file_explorer(&launch) || !apart && exe.as_ref().is_some_and(|e| same_path(e, &exe_path()));
    crate::jumplist::Program { program: packaged.or(exe).unwrap_or_default(), ids, folders }
}
/// A pin for Windows' File Explorer (imported from the Windows taskbar):
/// open Rusty Explorer's file manager instead of starting explorer.exe.
fn opens_file_explorer(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    if l == "shell:appsfolder\\microsoft.windows.explorer" {
        return true;
    }
    if l.ends_with(".lnk") {
        return match crate::fileops::resolve_lnk(p).filter(|t| !t.is_empty()) {
            Some(t) => file_name(&t).eq_ignore_ascii_case("explorer.exe"),
            // the one Windows pins for a new user leads to no file, only to its app
            None => crate::applink::id_of(p).eq_ignore_ascii_case(FILE_EXPLORER),
        };
    }
    false
}

pub fn local_time() -> SYSTEMTIME {
    let mut st: SYSTEMTIME = zeroed();
    unsafe { GetLocalTime(&mut st) };
    st
}
pub fn fmt_long_date(st: &SYSTEMTIME) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetDateFormatEx(std::ptr::null(), DATE_LONGDATE, st, std::ptr::null(), buf.as_mut_ptr(), 128, std::ptr::null()) };
    if n > 0 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        fmt_date_st(st)
    }
}

/// Win+X / right click on Start.
pub fn quick_menu() -> Menu {
    let m = Menu::new();
    m.item(1, tr!("Apps and features")).item(2, tr!("Power options")).item(3, tr!("Event Viewer")).item(4, tr!("System")).item(5, tr!("Device Manager")).item(6, tr!("Network connections")).item(7, tr!("Disk Management")).item(8, tr!("Computer Management")).item(17, tr!("Control Panel"));
    m.item(9, tr!("Terminal")).item(10, tr!("Terminal (Admin)")).sep();
    m.item(11, tr!("Task Manager")).item(12, tr!("Settings")).item(13, tr!("File Explorer")).item(14, tr!("Search")).item(15, tr!("Run")).sep();
    let p = Menu::new();
    p.item(20, tr!("Lock")).item(21, tr!("Sign out")).item(22, tr!("Sleep")).item(23, tr!("Restart")).item(24, tr!("Shut down"));
    m.sub(tr!("Shut down or sign out"), p);
    m.item(16, tr!("Desktop"));
    m
}
pub fn run_quick(id: usize) {
    match id {
        1 => launch("ms-settings:appsfeatures"),
        2 => launch("ms-settings:powersleep"),
        3 => launch("eventvwr.msc"),
        4 => launch("ms-settings:about"),
        5 => launch("devmgmt.msc"),
        // ncpa.cpl is hosted by explorer.exe: use our Network page.
        6 => crate::cpanel::open(Some("network")),
        17 => crate::cpanel::open(None),
        7 => launch("diskmgmt.msc"),
        8 => launch("compmgmt.msc"),
        9 => shell::open_terminal(false),
        10 => shell::open_terminal(true),
        11 => launch("taskmgr.exe"),
        12 => launch("ms-settings:"),
        13 => crate::fm::open_window(crate::fm::start_loc(), None),
        14 => startmenu::toggle(unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTOPRIMARY) }, true),
        15 => startmenu::run_dialog(),
        16 => toggle_show_desktop(),
        20 => shell::power(shell::Power::Lock),
        21 => shell::power(shell::Power::SignOut),
        22 => shell::power(shell::Power::Sleep),
        23 => shell::power(shell::Power::Restart),
        24 => shell::power(shell::Power::Shutdown),
        _ => {}
    }
}

fn shellhook_msg() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(wz("SHELLHOOK").as_ptr()) })
}
pub fn taskbar_created_msg() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(wz("TaskbarCreated").as_ptr()) })
}

pub fn is_fullscreen(h: HWND, mon: &RECT) -> bool {
    if h == 0 || h == unsafe { GetShellWindow() } {
        return false;
    }
    let c = class_name(h);
    if c == "Progman" || c == "WorkerW" || c == CLASS_PRIMARY || c == CLASS_SECONDARY {
        return false;
    }
    let r = window_rect(h);
    r.left <= mon.left && r.top <= mon.top && r.right >= mon.right && r.bottom >= mon.bottom
}

/// The window in full screen on a display while another display has the one in front: the first of its windows, if it
/// covers all of it. A small one that is always on top (picture in picture) doesn't count, nor one that is only
/// maximized while the bar hides itself.
fn fullscreen_on(monitor: HMONITOR, mon: &RECT) -> Option<HWND> {
    struct Look {
        monitor: HMONITOR,
        mon: RECT,
        found: Option<HWND>,
    }
    // from the front to the back
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let l = &mut *(lp as *mut Look);
        if IsIconic(h) != 0 || MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) != l.monitor || !is_task_window(h) {
            return 1;
        }
        if GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION && is_fullscreen(h, &l.mon) {
            l.found = Some(h);
            return 0;
        }
        is_topmost(h) as BOOL
    }
    let mut l = Look { monitor, mon: *mon, found: None };
    unsafe { EnumWindows(each, &mut l as *mut Look as LPARAM) };
    l.found
}

/// The keys for the volume, of a keyboard or a headset: Windows leaves them to the shell (APPCOMMAND_VOLUME_MUTE, _DOWN,
/// _UP). False: it is another key.
fn volume_key(command: u32) -> bool {
    if !(8..=10).contains(&command) {
        return false;
    }
    let level = with(|s| {
        s.volume.tick();
        if let Some((v, muted)) = s.volume.get() {
            match command {
                8 => s.volume.set_mute(!muted),
                // 2% each, as in Windows
                n => s.volume.set_level(((v * 50.0).round() + if n == 10 { 1.0 } else { -1.0 }) / 50.0),
            }
        }
        s.vol = s.volume.get();
        s.vol
    })
    .flatten();
    debug!("volume key {command}: now {level:?}");
    if let Some((v, muted)) = level {
        crate::osd::volume(v, muted);
    }
    crate::audio::mixer_levels();
    true
}

impl Taskbar {
    fn on_shellhook(&mut self, code: usize, lp: LPARAM) -> Option<LRESULT> {
        let h = lp as HWND;
        // Windows' switch "Show flashing on taskbar apps", also turned off by focus sessions
        let flash = !matches!(code & 0x7FFF, HSHELL_REDRAW | HSHELL_FLASH) || reg_get_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", "TaskbarFlashing") != Some(0);
        match code & 0x7FFF {
            HSHELL_WINDOWCREATED => {
                if has_button(h) {
                    with(|s| {
                        if !s.tasks.iter().any(|t| t.hwnd == h) {
                            s.tasks.push(make_task(h));
                        }
                    });
                    request_icons();
                }
            }
            HSHELL_WINDOWDESTROYED => {
                with(|s| {
                    s.tasks.retain(|t| t.hwnd != h);
                    if s.active == h {
                        s.active = 0;
                    }
                });
            }
            HSHELL_WINDOWACTIVATED => {
                crate::switcher::note_foreground(h);
                if h != 0 && window_pid(h) == own_pid() && !is_task_window(h) {
                    // Our own taskbar/flyouts: keep the tracked active window.
                } else {
                    with(|s| {
                        s.active = h;
                        if let Some(t) = s.tasks.iter_mut().find(|t| t.hwnd == h) {
                            t.flashing = false;
                        }
                        if h != 0 && !s.tasks.iter().any(|t| t.hwnd == h) && has_button(h) {
                            s.tasks.push(make_task(h));
                        }
                    });
                    request_icons();
                    self.check_fullscreen();
                    if crate::inputlang::follow() {
                        repaint_all();
                    }
                }
            }
            HSHELL_LANGUAGE => {
                if crate::inputlang::refresh(false) | crate::inputlang::follow() {
                    repaint_all();
                }
            }
            HSHELL_REDRAW if code & 0x8000 != 0 && came_from_launch() && is_task_window(h) => {
                LAUNCHED.store(0, std::sync::atomic::Ordering::SeqCst);
                activate_window(h);
            }
            HSHELL_REDRAW => {
                let title = window_text(h);
                with(|s| {
                    if let Some(t) = s.tasks.iter_mut().find(|t| t.hwnd == h) {
                        t.title = title;
                        if flash && code & 0x8000 != 0 {
                            t.flashing = true;
                        }
                        t.icon_requested = false;
                    }
                });
                request_icons();
            }
            HSHELL_FLASH => {
                with(|s| {
                    if let Some(t) = s.tasks.iter_mut().find(|t| t.hwnd == h) {
                        if flash && s.active != h {
                            t.flashing = true;
                        }
                    }
                });
            }
            HSHELL_WINDOWREPLACED => {
                sync_tasks();
            }
            HSHELL_GETMINRECT => {
                let info = unsafe { &mut *(lp as *mut SHELLHOOKINFO) };
                let target = info.hwnd;
                for (r, p) in &self.parts {
                    if let Part::Group(i) = p {
                        if self.groups.get(*i).is_some_and(|g| g.windows.contains(&target)) {
                            info.rc = self.screen_rect(r);
                            return Some(1);
                        }
                    }
                }
                return Some(0);
            }
            HSHELL_TASKMAN => {
                toggle_start_dedup(self.monitor);
            }
            HSHELL_MONITORCHANGED => {}
            HSHELL_APPCOMMAND if self.primary && { let c = (hiword(lp as usize) & 0xFFF) as u32; if c == 24 { crate::osd::microphone_key(); true } else { volume_key(c) || crate::mediakeys::command(c) } } => {}
            _ => return None,
        }
        repaint_all();
        Some(0)
    }
    fn check_fullscreen(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        // in front on another screen, or the desktop (one window for all of them): a video here stays in full screen
        let here = fg != 0 && fg != crate::desktop::hwnd() && unsafe { MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST) } == self.monitor;
        let above = if here { is_fullscreen(fg, &self.mon_rect).then_some(fg) } else { fullscreen_on(self.monitor, &self.mon_rect) };
        let full = above.is_some();
        // Only touch the z-order when it actually changes (see fs_state).
        if self.fs_state == Some(full) && !full {
            return;
        }
        self.fs_state = Some(full);
        crate::floating::fullscreen(self.monitor, full);
        unsafe {
            if full {
                SetWindowPos(self.hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                SetWindowPos(self.hwnd, above.unwrap_or(fg), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            } else {
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                // the first only makes it a topmost window again; this one goes below what stays above it
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
    /// The timer that looks where the pointer is only runs while the bar hides itself.
    fn autohide_timer(&mut self) {
        if config::get().tb_autohide {
            unsafe { SetTimer(self.hwnd, T_AUTOHIDE, 120, std::ptr::null()) };
        } else {
            unsafe { KillTimer(self.hwnd, T_AUTOHIDE) };
            self.hide_at = None;
            self.set_hidden(false);
        }
    }
    fn autohide_tick(&mut self) {
        let p = cursor_pos();
        let wr = window_rect(self.hwnd);
        let popup = with(|s| s.popup_open).unwrap_or(false) || startmenu::is_open() || flyouts::is_open() || crate::plugpanel::is_open() || preview::is_open();
        let inside = gfx::hit(&wr, p.x, p.y);
        if self.hidden {
            if inside {
                self.set_hidden(false);
            }
            self.hide_at = None;
        } else if inside || popup {
            self.hide_at = None;
        } else {
            match self.hide_at {
                None => self.hide_at = Some(Instant::now()),
                Some(t) if t.elapsed().as_millis() > 700 => {
                    self.set_hidden(true);
                    self.hide_at = None;
                }
                _ => {}
            }
        }
    }
    fn on_copydata(&mut self, cds: &COPYDATASTRUCT) -> LRESULT {
        let data = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
        match cds.dwData {
            1 => {
                let (r, ev) = with(|s| s.tray.handle(data)).unwrap_or((0, TrayEvent::None));
                match ev {
                    TrayEvent::Changed => repaint_all(),
                    TrayEvent::Balloon(mut n) => {
                        if let notify::Action::Tray { hwnd, .. } = n.action {
                            n.id = notify::app_id(hwnd).unwrap_or_default();
                        }
                        repaint_all();
                        // Show it after returning: the sender is blocked in SendMessage.
                        post_box(self.hwnd, notify::WM_APP_NOTIFY, 0, n);
                    }
                    TrayEvent::None => {}
                }
                r
            }
            0 => self.appbar(data),
            3 => {
                let Some((msg, hwnd, uid, guid)) = tray::identify(data) else { return 0 };
                let idx = with(|s| s.tray.icons.iter().position(|i| (i.hwnd == hwnd && i.uid == uid) || (i.guid.is_some() && i.guid == Some(guid)))).flatten();
                let r = idx.and_then(|i| self.part_rect(Part::TrayIcon(i))).or_else(|| self.part_rect(Part::Chevron)).map(|r| self.screen_rect(&r));
                match (r, msg) {
                    (Some(r), 1) => makelong(r.left, r.top),
                    (Some(r), 2) => makelong(r.right - r.left, r.bottom - r.top),
                    _ => 0,
                }
            }
            _ => 0,
        }
    }
    /// Minimal SHAppBarMessage support: state and taskbar position queries.
    fn appbar(&mut self, data: &[u8]) -> LRESULT {
        // What shell32 sends, 64 bytes: the APPBARDATA (40), the message at 40, the shared memory at 48 (8 bytes),
        // the process that asks at 56.
        if data.len() < 60 {
            return 0;
        }
        let rd = |o: usize| u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
        let msg = rd(40);
        let shared = (rd(48) as u64 | (rd(52) as u64) << 32) as isize;
        let pid = rd(56);
        let cfg = config::shared();
        const ABM_GETSTATE: u32 = 4;
        const ABM_GETTASKBARPOS: u32 = 5;
        const ABM_GETAUTOHIDEBAR: u32 = 7;
        const ABM_GETAUTOHIDEBAREX: u32 = 11;
        match msg {
            ABM_GETSTATE => (if cfg.tb_autohide { 1 } else { 0 }) | 2,
            ABM_GETTASKBARPOS => {
                let r = bar_rect(&self.mon_rect, &cfg, self.dpi);
                // ABE_LEFT 0, ABE_TOP 1, ABE_RIGHT 2, ABE_BOTTOM 3
                let edge: u32 = match edge_of(&cfg) {
                    config::EDGE_TOP => 1,
                    config::EDGE_LEFT => 0,
                    config::EDGE_RIGHT => 2,
                    _ => 3,
                };
                unsafe {
                    let lock: Option<unsafe extern "system" fn(isize, u32) -> *mut u8> = dynproc("shell32.dll", b"SHLockShared\0").or_else(|| dynord("shlwapi.dll", 8)).map(|p| std::mem::transmute(p));
                    let unlock: Option<unsafe extern "system" fn(*mut u8) -> BOOL> = dynproc("shell32.dll", b"SHUnlockShared\0").or_else(|| dynord("shlwapi.dll", 9)).map(|p| std::mem::transmute(p));
                    if let (Some(lock), Some(unlock)) = (lock, unlock) {
                        let p = lock(shared, pid);
                        if !p.is_null() {
                            // APPBARDATA3264: cbSize hWnd uCallbackMessage uEdge rc lParam
                            (p.add(12) as *mut u32).write_unaligned(edge);
                            (p.add(16) as *mut RECT).write_unaligned(r);
                            unlock(p);
                            return 1;
                        }
                    }
                }
                0
            }
            ABM_GETAUTOHIDEBAR | ABM_GETAUTOHIDEBAREX => {
                if cfg.tb_autohide {
                    self.hwnd
                } else {
                    0
                }
            }
            _ => 0,
        }
    }
}

/// Start toggles requested by the system (Win tap / Ctrl+Esc via SC_TASKLIST or
/// HSHELL_TASKMAN). A Win tap is already handled by our keyboard hook, unless a program
/// run as administrator is in front: the hook doesn't see the keys then, and this is all we get.
fn toggle_start_dedup(monitor: HMONITOR) {
    let since_win = unsafe { GetTickCount64() }.saturating_sub(shell::LAST_WIN_UP.load(std::sync::atomic::Ordering::SeqCst));
    let fg = unsafe { GetForegroundWindow() };
    let unseen = fg != 0 && crate::snap::process_elevated(window_pid(fg));
    if since_win < 1500 && !unseen {
        return;
    }
    let recent = with(|s| {
        // (both ways may tell of the same press; nobody presses this fast)
        let r = s.last_start_toggle.elapsed().as_millis() < 80;
        if !r {
            s.last_start_toggle = Instant::now();
        }
        r
    })
    .unwrap_or(false);
    if !recent {
        startmenu::toggle_by_key(monitor, false);
    }
}

impl Wnd for Taskbar {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.primary && wp == 1 && msg == crate::appicons::message() {
            icons_changed();
            return Some(0);
        }
        if msg == shellhook_msg() && msg != 0 {
            return self.on_shellhook(wp, lp);
        }
        match msg {
            WM_CREATE => {
                self.hwnd = hwnd;
                with(|s| s.bars.push(hwnd));
                if self.primary && app::test_mode() {
                    // --shell-test: apps register their icons with Explorer, not
                    // us. BS_FAKE_TRAY=n adds n placeholder icons to try the
                    // notification area UI with.
                    let n: u32 = std::env::var("BS_FAKE_TRAY").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                    with(|s| {
                        for k in 0..n.min(24) {
                            let icon = unsafe { CopyIcon(LoadIconW(0, IDI_APPLICATION + (k as usize % 6))) };
                            s.tray.icons.push(tray::TrayIcon { hwnd, uid: k, guid: None, cbmsg: 0, icon, tip: tf!("Test icon {0}", k), hidden: false, version: 4, show_tip: true, pid: 0, key: format!("test*{0}", k) });
                        }
                    });
                }
                app::register(hwnd);
                unsafe {
                    ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
                    SetTimer(hwnd, T_CLOCK, 1000, std::ptr::null());
                    if self.primary {
                        SetTimer(hwnd, T_STATUS, 2000, std::ptr::null());
                        SetTimer(hwnd, T_SYNC, 2500, std::ptr::null());
                        RegisterShellHookWindow(hwnd);
                        if let Some(f) = dynproc("user32.dll", b"SetTaskmanWindow\0").filter(|_| !app::test_mode()) {
                            let f: unsafe extern "system" fn(HWND) -> BOOL = std::mem::transmute(f);
                            f(hwnd);
                        }
                        register_class::<Stub>("TrayNotifyWnd", 0, IDC_ARROW);
                        self.notify_stub = create_window(Stub, "TrayNotifyWnd", "", WS_CHILD, 0, 0, 0, 0, 0, hwnd);
                        if !app::test_mode() {
                            let buttons = with(|s| s.tasks.iter().map(|t| t.hwnd).collect::<Vec<_>>()).unwrap_or_default();
                            crate::taskband::start(hwnd, &buttons);
                        }
                    }
                }
                self.place();
                self.autohide_timer();
                if self.primary && !app::test_mode() {
                    crate::autoplay::start(hwnd);
                    crate::eject::refresh(hwnd);
                }
                Some(0)
            }
            WM_DEVICECHANGE if self.primary => {
                crate::autoplay::on_device_change(wp, lp);
                if matches!(wp, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE | DBT_DEVNODES_CHANGED) { crate::eject::refresh(hwnd); }
                Some(1)
            }
            crate::eject::WM_READY if self.primary => { self.layout_now(); invalidate(hwnd); Some(0) }
            crate::autoplay::WM_APP_AUTOPLAY => {
                let ui = unsafe { take_box::<crate::autoplay::Ui>(lp) };
                crate::autoplay::on_ui(*ui);
                Some(0)
            }
            WM_PAINT => {
                self.paint();
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            crate::reader::WM_GETOBJECT if crate::reader::wants(lp) => {
                self.layout_now();
                crate::reader::get_object(hwnd, wp, lp, tr!("Taskbar"), self.reader_items())
            }
            crate::reader::WM_INVOKE | crate::reader::WM_SELECT => {
                let p = self.parts.iter().map(|x| x.1).find(|&p| self.reader_key(p) == wp);
                if let Some(p) = p {
                    if msg == crate::reader::WM_INVOKE { self.click(p, false); } else {
                        self.key_tray = !matches!(p, Part::Group(_));
                        unsafe { SetFocus(hwnd) };
                        self.key_part = Some(p);
                        invalidate(hwnd);
                    }
                }
                Some(0)
            }
            WM_FOCUS_SHORTCUT => {
                let tray = wp != 0;
                let choices: Vec<Part> = self.parts.iter().map(|(_, p)| *p).filter(|p| if tray { matches!(p, Part::Chevron | Part::TrayIcon(_) | Part::Lang | Part::Net | Part::Volume | Part::Plugin(_) | Part::Quick | Part::Eject | Part::Battery | Part::Clock | Part::Bell) } else { matches!(p, Part::Group(_)) }).collect();
                if !choices.is_empty() {
                    if self.key_part.is_none() { self.key_previous = lp as HWND; }
                    self.key_tray = tray;
                    let i = self.key_part.and_then(|p| choices.iter().position(|x| *x == p));
                    let back = unsafe { GetKeyState(VK_SHIFT) } < 0;
                    self.key_part = Some(choices[match i { Some(i) if back => (i + choices.len() - 1) % choices.len(), Some(i) => (i + 1) % choices.len(), None if back => choices.len() - 1, None => 0 }]);
                    force_foreground(hwnd);
                    unsafe { SetFocus(hwnd) };
                    if let Some(p) = self.key_part { self.show_tip(p); if let Part::Group(i) = p { self.open_preview(i); } }
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_NUMBER_MENU => {
                let p = Part::Group(wp);
                if self.parts.iter().any(|(_, x)| *x == p) { self.key_part = Some(p); self.right_click(Some(p)); self.key_part = None; invalidate(hwnd); }
                Some(0)
            }
            // (Shift+F10 comes as a WM_SYSKEYDOWN)
            WM_KEYDOWN | WM_SYSKEYDOWN if self.key_part.is_some() => {
                let choices: Vec<Part> = self.parts.iter().map(|(_, p)| *p).filter(|p| if self.key_tray { matches!(p, Part::Chevron | Part::TrayIcon(_) | Part::Lang | Part::Net | Part::Volume | Part::Plugin(_) | Part::Quick | Part::Eject | Part::Battery | Part::Clock | Part::Bell) } else { matches!(p, Part::Group(_)) }).collect();
                let p = self.key_part.unwrap();
                match wp as u32 {
                    VK_ESCAPE => {
                        self.key_part = None;
                        tooltip::hide(); preview::hide();
                        if unsafe { IsWindow(self.key_previous) } != 0 { force_foreground(self.key_previous); }
                    }
                    VK_RETURN | VK_SPACE => self.click(p, false),
                    VK_APPS => self.right_click(Some(p)),
                    VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN if !choices.is_empty() => {
                        let i = choices.iter().position(|x| *x == p).unwrap_or(0);
                        let back = matches!(wp as u32, VK_LEFT | VK_UP) || wp as u32 == VK_TAB && unsafe { GetKeyState(VK_SHIFT) } < 0;
                        self.key_part = Some(choices[if back { (i + choices.len() - 1) % choices.len() } else { (i + 1) % choices.len() }]);
                        if let Some(p) = self.key_part { self.show_tip(p); if let Part::Group(i) = p { self.open_preview(i); } else { preview::hide(); } }
                    }
                    0x79 /* F10 */ if unsafe { GetKeyState(VK_SHIFT) } < 0 => self.right_click(Some(p)),
                    _ => {}
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_KILLFOCUS => { self.key_part = None; invalidate(hwnd); None }
            WM_MOUSEMOVE => {
                if crate::traydrag::on_move(cursor_pos()) {
                    return Some(0);
                }
                if self.group_drag_move(x_of(lp), y_of(lp)) || self.icon_drag_move(x_of(lp), y_of(lp)) {
                    return Some(0);
                }
                track_leave(hwnd);
                let p = self.hit(x_of(lp), y_of(lp));
                let heading = preview::heading();
                if p != self.hover {
                    self.hover = p;
                    let previews = config::get().tb_previews;
                    let running_group = match p {
                        Some(Part::Group(i)) => self.groups.get(i).is_some_and(|g| !g.windows.is_empty()),
                        _ => false,
                    };
                    if previews && running_group {
                        tooltip::hide();
                        if heading {
                            // this button is only on the way to the previews of another
                            unsafe { SetTimer(hwnd, T_PREVIEW, AIM_MS, std::ptr::null()) };
                        } else if preview::is_open() {
                            unsafe { KillTimer(hwnd, T_PREVIEW) };
                            if let Some(Part::Group(i)) = p {
                                self.open_preview(i);
                            }
                        } else {
                            unsafe { SetTimer(hwnd, T_PREVIEW, 400, std::ptr::null()) };
                        }
                    } else {
                        unsafe { KillTimer(hwnd, T_PREVIEW) };
                        match p {
                            Some(pp) => self.show_tip(pp),
                            None => tooltip::hide(),
                        }
                    }
                    invalidate(hwnd);
                }
                let place = p.and_then(|p| self.strip_place(p, x_of(lp), y_of(lp))).unwrap_or_default();
                if place != self.strip_hot {
                    self.strip_hot = place;
                    invalidate(hwnd);
                }
                if let Some(Part::TrayIcon(i)) = p {
                    self.tray_mouse(i, WM_MOUSEMOVE);
                }
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp as HWND != hwnd && crate::traydrag::is_active() {
                    crate::traydrag::cancel();
                }
                if lp as HWND != hwnd && [self.gdrag.take(), self.idrag.take()].into_iter().flatten().any(|d| d.active) {
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_MOUSELEAVE => {
                if crate::traydrag::is_active() || [&self.gdrag, &self.idrag].into_iter().flatten().any(|d| d.active) {
                    return Some(0);
                }
                self.gdrag = None;
                self.idrag = None;
                self.hover = None;
                self.pressed = None;
                tooltip::hide();
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDOWN => {
                self.pressed = self.hit(x_of(lp), y_of(lp));
                if let Some(Part::TrayIcon(i)) = self.pressed {
                    // may become a drag (rearranging the notification area)
                    if self.primary {
                        if let Some((key, icon)) = with(|s| s.tray.icons.get(i).map(|t| (t.key.clone(), t.icon))).flatten() {
                            crate::traydrag::press(hwnd, &key, icon, cursor_pos());
                        }
                    }
                    self.tray_mouse(i, WM_LBUTTONDOWN);
                }
                if let Some((p, key)) = self.pressed.and_then(|p| Some((p, self.icon_key(p)?))) {
                    // may become a drag (rearranging the icons beside the clock)
                    let (x, y) = (x_of(lp), y_of(lp));
                    let r = self.part_rect(p).unwrap_or_default();
                    let (at, grab) = if is_vertical(edge()) { (y, y - r.top) } else { (x, x - r.left) };
                    let side = self.side(&key);
                    self.idrag = Some(GroupDrag { key, start: POINT { x, y }, active: false, to: 0, grab, at, side });
                }
                if let Some(Part::Group(i)) = self.pressed {
                    // may become a drag (reordering the app buttons)
                    if let Some(g) = self.groups.get(i) {
                        let (x, y) = (x_of(lp), y_of(lp));
                        let r = self.part_rect(Part::Group(i)).unwrap_or_default();
                        let (at, grab) = if is_vertical(edge()) { (y, y - r.top) } else { (x, x - r.left) };
                        self.gdrag = Some(GroupDrag { key: g.key.clone(), start: POINT { x, y }, active: false, to: i, grab, at, side: Side::Clock });
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_LBUTTONDBLCLK => {
                if let Some(Part::TrayIcon(i)) = self.hit(x_of(lp), y_of(lp)) {
                    self.tray_mouse(i, WM_LBUTTONDBLCLK);
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if crate::traydrag::on_up(cursor_pos()) {
                    self.pressed = None;
                    invalidate(hwnd);
                    return Some(0);
                }
                if let Some(d) = self.gdrag.take() {
                    if d.active {
                        unsafe { ReleaseCapture() };
                        self.pressed = None;
                        let shown: Vec<(String, bool)> = self.groups.iter().map(|g| (g.key.clone(), g.pin.is_some())).collect();
                        commit_order(&shown);
                        invalidate(hwnd);
                        return Some(0);
                    }
                }
                if let Some(d) = self.idrag.take().filter(|d| d.active) {
                    unsafe { ReleaseCapture() };
                    self.pressed = None;
                    let shown: Vec<String> = self.icons(is_vertical(edge())).into_iter().map(|i| i.2).collect();
                    // a plugin that has a setting for the side keeps it itself
                    let own = self.panels.iter().find(|p| p.before.is_some() && plugin_icon(p) == d.key).map(|p| p.key.clone());
                    if let Some(k) = own.as_ref().filter(|_| d.side != Side::Start) {
                        crate::plugins::panels::set_before(k, d.side == Side::Before);
                    }
                    config::update(|c| {
                        c.tb_icons = keep_order(&shown, &c.tb_icons);
                        c.tb_before.retain(|k| *k != d.key);
                        c.tb_left.retain(|k| *k != d.key);
                        match d.side {
                            Side::Start => c.tb_left.push(d.key.clone()),
                            Side::Before if own.is_none() => c.tb_before.push(d.key.clone()),
                            _ => {}
                        }
                    });
                    invalidate(hwnd);
                    return Some(0);
                }
                let p = self.hit(x_of(lp), y_of(lp));
                let pressed = self.pressed.take();
                if let Some(p) = p.filter(|_| p == pressed) {
                    match (p, self.strip_place(p, x_of(lp), y_of(lp))) {
                        (Part::Plugin(i), Some(place)) => crate::plugins::panels::event(&self.panels[i].key, &place, "click", crate::json::Json::Null),
                        _ => self.click(p, wp & MK_SHIFT != 0),
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_MBUTTONUP => {
                if let Some(Part::Group(i)) = self.hit(x_of(lp), y_of(lp)) {
                    if let Some(l) = self.groups.get(i).and_then(|g| g.launch.clone()) {
                        launch(&l);
                    }
                }
                Some(0)
            }
            WM_RBUTTONUP => {
                let p = self.hit(x_of(lp), y_of(lp));
                self.right_click(p);
                Some(0)
            }
            WM_MOUSEWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                let p = cursor_pos();
                let mut cp = p;
                unsafe { ScreenToClient(hwnd, &mut cp) };
                if let Some(def) = match self.hit(cp.x, cp.y) {
                    Some(Part::Plugin(i)) => self.panels.get(i),
                    _ => None,
                } {
                    crate::plugins::panels::event(&def.key, "", "wheel", (d as f64 / 120.0).into());
                    return Some(0);
                }
                if self.hit(cp.x, cp.y) == Some(Part::Volume) {
                    with(|s| {
                        if let Some((v, _)) = s.volume.get() {
                            s.volume.set_level(((v * 50.0).round() + (d / 120) as f32) / 50.0);
                            s.vol = s.volume.get();
                        }
                    });
                    self.show_tip(Part::Volume);
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_TIMER => {
                match wp {
                    T_CLOCK => {
                        if self.primary {
                            crate::live::tick();
                        }
                        let cfg = config::get().clock_seconds;
                        let now = local_time();
                        let t = fmt_clock_st(&now, cfg);
                        if t != self.clock_text.0 {
                            invalidate(hwnd);
                        }
                    }
                    T_STATUS => {
                        let changed = with(|s| {
                            s.volume.tick();
                            let (n, v, b) = (s.network.status(), s.volume.get(), sysinfo::battery());
                            let c = n != s.net || v != s.vol || b != s.battery;
                            s.net = n;
                            s.vol = v;
                            s.battery = b;
                            c | s.tray.prune()
                        })
                        .unwrap_or(false);
                        if changed | crate::inputlang::refresh(false) | crate::inputlang::follow() {
                            repaint_all();
                        }
                    }
                    T_SYNC => {
                        if sync_tasks() {
                            repaint_all();
                        }
                        for h in with(|s| s.bars.clone()).unwrap_or_default() {
                            unsafe { PostMessageW(h, WM_APP + 60, 0, 0) };
                        }
                    }
                    T_AUTOHIDE => self.autohide_tick(),
                    T_PREVIEW => {
                        // (still on its way: look again)
                        if preview::heading() {
                            return Some(0);
                        }
                        unsafe { KillTimer(hwnd, T_PREVIEW) };
                        if let Some(Part::Group(i)) = self.hover {
                            self.open_preview(i);
                        }
                    }
                    T_WORKAREA => {
                        unsafe { KillTimer(hwnd, T_WORKAREA) };
                        apply_work_areas();
                    }
                    _ => {}
                }
                Some(0)
            }
            // --shell-test only: drop tray icon `wp` (index into the icons)
            // at (lp >> 16 = hidden flyout, lp & 0xffff = position), the way a
            // mouse drag would; lp = -1 shows that icon being dragged with no
            // drop target, lp = -2 cancels.
            m if m == WM_APP + 63 && app::test_mode() && lp == -3 => {
                self.layout_now();
                if self.parts.iter().any(|(_, p)| *p == Part::Chevron) {
                    self.click(Part::Chevron, false);
                }
                Some(0)
            }
            m if m == WM_APP + 63 && app::test_mode() => {
                let key = with(|s| s.tray.icons.get(wp).map(|t| (t.key.clone(), t.icon))).flatten();
                if let Some((key, icon)) = key {
                    match lp {
                        -1 => crate::traydrag::test_begin(hwnd, &key, icon),
                        -2 => crate::traydrag::cancel(),
                        _ => crate::traydrag::test_target(Some(((lp >> 16) & 1 == 1, (lp & 0xffff) as usize))),
                    }
                }
                Some(0)
            }
            m if m == WM_APP + 64 && app::test_mode() => {
                let key = with(|s| s.tray.icons.get(wp).map(|t| t.key.clone())).flatten();
                if let Some(key) = key {
                    crate::traydrag::cancel();
                    crate::traydrag::drop_icon(&key, (lp >> 16) & 1 == 1, (lp & 0xffff) as usize);
                }
                Some(0)
            }
            // --shell-test only: open Quick Settings at the network icon
            // (it stays open without focus; drive it with quick::WM_QS_TEST).
            m if m == WM_APP + 65 && app::test_mode() => {
                self.layout_now();
                crate::quick::test_open(self.anchor(Part::Net));
                Some(0)
            }
            m if m == WM_APP + 60 => {
                self.check_fullscreen();
                Some(0)
            }
            // --shell-test only: open the previews of button `lp` (lets tests
            // exercise previews with window messages instead of a real mouse).
            m if m == WM_APP + 61 && app::test_mode() => {
                self.layout_now();
                self.open_preview(lp as usize);
                Some(0)
            }
            WM_COPYDATA => {
                let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
                Some(self.on_copydata(cds))
            }
            WM_SHELL_CMD => {
                shell::command(wp, self.monitor);
                Some(0)
            }
            WM_SYSCOMMAND if wp & 0xFFF0 == SC_TASKLIST => {
                toggle_start_dedup(self.monitor);
                Some(0)
            }
            notify::WM_APP_NOTIFY => {
                let n = unsafe { take_box::<Notification>(lp) };
                flyouts::notify(*n);
                Some(0)
            }
            crate::live::WM_APP_LIVE => {
                if wp == 1 {
                    crate::live::layout();
                } else {
                    let n = unsafe { take_box::<crate::live::News>(lp) };
                    crate::live::incoming(*n);
                }
                Some(0)
            }
            crate::wpn::WM_APP_WPN => {
                let n = unsafe { take_box::<crate::wpn::News>(lp) };
                flyouts::windows_news(*n);
                Some(0)
            }
            WM_ICON_READY => {
                invalidate(hwnd);
                Some(0)
            }
            app::WM_APP_CONFIG => {
                crate::cliphist::config_changed();
                refresh_pins(&config::shared());
                if self.primary {
                    if crate::standin::switched() {
                        icons_changed();
                    }
                    shell::reconcile_bars();
                }
                self.place();
                self.autohide_timer();
                if self.primary {
                    crate::live::config_changed();
                }
                unsafe { SetTimer(hwnd, T_WORKAREA, 200, std::ptr::null()) };
                Some(0)
            }
            m if m == crate::plugins::WM_APP_PLUGINS => {
                if wp & crate::plugins::what::PANELS != 0 {
                    invalidate(hwnd);
                    if self.primary {
                        crate::plugpanel::restore();
                    }
                    // (what its tip says may have changed, by the wheel over it)
                    if let Some(p @ Part::Plugin(i)) = self.hover {
                        let was = self.panels.get(i).map(|d| d.tip.clone());
                        self.panels = crate::plugins::panels::on_taskbar(&self.display);
                        // (a drawing changes often, and its tip seldom)
                        if self.panels.get(i).is_some_and(|d| Some(&d.tip) != was.as_ref()) {
                            self.show_tip(p);
                        }
                    }
                }
                Some(0)
            }
            app::WM_APP_THEME => {
                invalidate(hwnd);
                Some(0)
            }
            WM_SETTINGCHANGE => {
                let s = if lp != 0 { unsafe { from_ptr(lp as *const u16) } } else { String::new() };
                if s == "intl" {
                    // Region settings changed: the clock's format with them
                    invalidate(hwnd);
                }
                if self.primary {
                    if s == "Environment" {
                        // an installer changed PATH: what is started from here gets it
                        refresh_environment();
                    }
                    if s == "ImmersiveColorSet" {
                        crate::settings::apply_theme();
                    }
                    if wp as u32 == SPI_SETWORKAREA {
                        // Somebody else changed it (e.g. explorer remnants): reassert.
                        unsafe { SetTimer(hwnd, T_WORKAREA, 500, std::ptr::null()) };
                    }
                }
                None
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                if self.primary {
                    shell::reconcile_bars();
                }
                self.place();
                if self.primary {
                    crate::live::layout();
                }
                unsafe { SetTimer(hwnd, T_WORKAREA, 300, std::ptr::null()) };
                if msg == WM_DPICHANGED {
                    return Some(0);
                }
                None
            }
            WM_MOUSEACTIVATE => Some(MA_NOACTIVATE),
            WM_WINDOWPOSCHANGING => {
                // coming to the front, by us or because it was clicked: not over what stays above it
                let pos = unsafe { &mut *(lp as *mut WINDOWPOS) };
                if pos.flags & SWP_NOZORDER == 0 && matches!(pos.hwndInsertAfter, HWND_TOP | HWND_TOPMOST) && is_topmost(hwnd) {
                    if let Some(h) = lowest_above() {
                        pos.hwndInsertAfter = h;
                    }
                }
                None
            }
            WM_QUERYENDSESSION => Some(1),
            WM_ENDSESSION => Some(0),
            WM_CLOSE => Some(0), // Alt+F4 on the taskbar does nothing.
            WM_DESTROY => {
                crate::reader::forget(hwnd);
                app::unregister(hwnd);
                with(|s| s.bars.retain(|&b| b != hwnd));
                if self.primary {
                    unsafe { DeregisterShellHookWindow(hwnd) };
                    crate::taskband::stop(hwnd);
                }
                Some(0)
            }
            _ => None,
        }
    }
}

struct Stub;
impl Wnd for Stub {
    fn handle(&mut self, _h: HWND, _m: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> {
        None
    }
}

/// Reserve screen space for every taskbar (unless auto-hidden).
pub fn apply_work_areas() {
    if app::test_mode() {
        return;
    }
    let cfg = config::shared();
    let bars = with(|s| s.bars.clone()).unwrap_or_default();
    for m in monitors() {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        unsafe { GetMonitorInfoW(m, &mut mi) };
        let has_bar = bars.iter().any(|&b| unsafe { MonitorFromWindow(b, MONITOR_DEFAULTTONEAREST) } == m);
        let mut wa = mi.rcMonitor;
        if has_bar && !cfg.tb_autohide {
            let t = thickness_px(&cfg, monitor_dpi(m));
            match edge_of(&cfg) {
                config::EDGE_TOP => wa.top += t,
                config::EDGE_LEFT => wa.left += t,
                config::EDGE_RIGHT => wa.right -= t,
                _ => wa.bottom -= t,
            }
        }
        if wa != mi.rcWork {
            unsafe { SystemParametersInfoW(SPI_SETWORKAREA, 0, &mut wa as *mut RECT as *mut c_void, SPIF_SENDCHANGE) };
        }
    }
}

unsafe extern "system" fn mon_enum(m: HMONITOR, _dc: HDC, _r: *mut RECT, lp: LPARAM) -> BOOL {
    (*(lp as *mut Vec<HMONITOR>)).push(m);
    1
}
pub fn monitors() -> Vec<HMONITOR> {
    let mut v: Vec<HMONITOR> = Vec::new();
    unsafe { EnumDisplayMonitors(0, std::ptr::null(), mon_enum, &mut v as *mut _ as isize) };
    v
}
pub fn primary_monitor() -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

/// Create a taskbar on a monitor.
pub fn create_bar(m: HMONITOR, primary: bool) -> HWND {
    let class = if app::test_mode() { "BS_TestTrayWnd" } else if primary { CLASS_PRIMARY } else { CLASS_SECONDARY };
    let tb = Taskbar {
        hwnd: 0,
        primary,
        monitor: m,
        display: vec![],
        mon_rect: RECT::default(),
        dpi: monitor_dpi(m),
        fonts: Fonts::new(monitor_dpi(m)),
        bb: Default::default(),
        parts: vec![],
        panels: vec![],
        strips: false,
        strip_hot: String::new(),
        groups: vec![],
        hover: None,
        key_part: None,
        key_tray: false,
        key_previous: 0,
        pressed: None,
        clock_text: Default::default(),
        hidden: false,
        fs_state: None,
        hide_at: None,
        overflow: vec![],
        notify_stub: 0,
        gdrag: None,
        idrag: None,
        sides: Default::default(),
        tray_len: 0,
        icon_ends: (0, 0),
        glide: Glide::default(),
    };
    let h = create_window(tb, class, "", WS_POPUP | WS_CLIPCHILDREN, WS_EX_TOOLWINDOW | WS_EX_TOPMOST, 0, 0, 0, 0, 0);
    if primary {
        app::SHELL_HWND.store(h, std::sync::atomic::Ordering::SeqCst);
    }
    h
}

pub fn monitor_of_bar(h: HWND) -> HMONITOR {
    unsafe { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) }
}

/// Initialise shared state and register classes. Call once on the shell thread.
pub fn init() {
    init_shared();
    register_class::<Taskbar>(CLASS_PRIMARY, CS_DBLCLKS, IDC_ARROW);
    register_class::<Taskbar>(CLASS_SECONDARY, CS_DBLCLKS, IDC_ARROW);
    register_class::<Taskbar>("BS_TestTrayWnd", CS_DBLCLKS, IDC_ARROW);
    refresh_pins(&config::shared());
    with(|s| {
        s.net = s.network.status();
        s.vol = s.volume.get();
        s.battery = sysinfo::battery();
    });
    sync_tasks();
}

/// Win+1..9: activate (or launch) the nth button of the primary taskbar.
pub fn activate_nth(n: usize) {
    let cfg = config::shared();
    let groups = groups_for(primary_monitor(), true, cfg.tb_all_monitors, cfg.tb_apps_on);
    let Some(g) = groups.get(n) else { return };
    if g.windows.is_empty() {
        if let Some(l) = &g.launch {
            launch(l);
        }
        return;
    }
    let active = with(|s| s.active).unwrap_or(0);
    // Repeated presses cycle through the group's windows.
    let next = match g.windows.iter().position(|&h| h == active) {
        Some(i) => g.windows[(i + 1) % g.windows.len()],
        None => g.windows[0],
    };
    if next == active && unsafe { IsIconic(next) } == 0 {
        minimize_window(next);
    } else {
        activate_window(next);
    }
}

/// Shift opens another instance; Alt opens the jump list; Ctrl brings back a running window.
pub fn number_shortcut(n: usize, kind: u8) {
    let cfg = config::shared();
    let groups = groups_for(primary_monitor(), true, cfg.tb_all_monitors, cfg.tb_apps_on);
    let Some(g) = groups.get(n) else { return };
    match kind {
        0 => { if let Some(l) = &g.launch { launch(l); } }
        1 => { unsafe { PostMessageW(primary(), WM_NUMBER_MENU, n, 0) }; }
        _ => { if let Some(&h) = g.windows.last() { activate_window(h); } }
    }
}

/// Re-resolve pin names and icons (after the app list finished loading).
pub fn reload_pins() {
    with(|s| s.pins_gen.clear());
    refresh_pins(&config::shared());
    crate::applink::repair_pins();
    repaint_all();
}
