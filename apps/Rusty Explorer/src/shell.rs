//! Shell mode: takes over from explorer.exe (or starts as the session shell),
//! creates the taskbars, desktop and hotkeys, launches startup programs, and
//! hands control back to explorer on exit.
use crate::app;
use crate::comeback::Start;
use crate::config;
use crate::desktop;
use crate::startmenu;
use crate::sys::*;
use crate::taskbar::{self, Cmd};
use crate::util::*;
use core::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

static WIN_DOWN: AtomicBool = AtomicBool::new(false);
static WIN_USED: AtomicBool = AtomicBool::new(false);
static PEEK_DOWN: AtomicBool = AtomicBool::new(false);
static HOOK_TID: AtomicU32 = AtomicU32::new(0);
/// Tick count of the last Win key release seen by the hook.
pub static LAST_WIN_UP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// ------------------------------------------------------------------ explorer handover

fn explorer_tray() -> Option<(HWND, u32)> {
    let h = unsafe { FindWindowW(wz("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
    if h == 0 {
        return None;
    }
    let pid = window_pid(h);
    if pid == unsafe { GetCurrentProcessId() } {
        return None;
    }
    Some((h, pid))
}

/// explorer.exe is running as the shell (its taskbar exists), for the log header.
pub fn explorer_running() -> bool {
    explorer_tray().is_some()
}

/// Ask the running explorer shell to exit (like Ctrl+Shift+right click > Exit Explorer).
fn stop_explorer() -> bool {
    let Some((tray, pid)) = explorer_tray() else { return true };
    unsafe {
        let proc_ = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        PostMessageW(tray, 0x5B4, 0, 0);
        let mut ok = true;
        if proc_ != 0 {
            if WaitForSingleObject(proc_, 6000) != 0 {
                warn!("explorer did not exit gracefully; terminating");
                TerminateProcess(proc_, 1);
                WaitForSingleObject(proc_, 3000);
            }
            CloseHandle(proc_);
        } else {
            // Wait for the tray window to disappear instead.
            for _ in 0..60 {
                if explorer_tray().is_none() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            ok = explorer_tray().is_none();
        }
        ok
    }
}

pub fn restore_explorer() {
    crate::apphost::stop();
    crate::snap::give_back_arranging();
    let exe = expand_env("%WINDIR%\\explorer.exe");
    shell_exec(0, &exe, "", None, None);
}

pub fn exit_to_explorer() {
    if !crate::dialogs::confirm(0, tr!("Exit Rusty Explorer"), tr!("Close the Rusty Explorer taskbar and desktop and start Windows Explorer?")) {
        return;
    }
    shutdown();
    restore_explorer();
    unsafe { PostQuitMessage(0) };
}

/// Its windows come back in the new one (comeback.rs).
pub fn restart() {
    QUITTING.store(true, Ordering::SeqCst);
    crate::comeback::remember_all();
    shutdown();
    let exe = exe_path();
    shell_exec(0, &exe, "--replace", None, None);
    unsafe { PostQuitMessage(0) };
}

static QUITTING: AtomicBool = AtomicBool::new(false);

/// Another Rusty Explorer started with `--replace` takes over: close down without asking.
pub fn quit_for_replace() {
    if QUITTING.swap(true, Ordering::SeqCst) {
        return;
    }
    info!("another Rusty Explorer is taking over");
    crate::comeback::remember_all();
    shutdown();
    unsafe { PostQuitMessage(0) };
}

/// For `--replace`: ask a running Rusty Explorer shell (perhaps an older version, after an
/// update) to exit and wait for it; one that doesn't answer is ended. Returns once it is gone.
pub fn stop_running_shell() {
    let ipc = unsafe { FindWindowW(wz(crate::notify::IPC_CLASS).as_ptr(), wz("Rusty Explorer Shell").as_ptr()) };
    if ipc == 0 {
        return;
    }
    let pid = window_pid(ipc);
    if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
        return;
    }
    unsafe {
        let proc_ = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        let payload = wz("");
        let cds = crate::notify::COPYDATA_STRUCT_NEW(crate::notify::COPYDATA_EXIT_SHELL, &payload);
        let mut r = 0usize;
        SendMessageTimeoutW(ipc, WM_COPYDATA, 0, &cds as *const COPYDATASTRUCT as isize, SMTO_ABORTIFHUNG, 3000, &mut r);
        if proc_ != 0 {
            if WaitForSingleObject(proc_, 8000) != 0 {
                // code 0: its guardian must not bring it back
                TerminateProcess(proc_, 0);
                WaitForSingleObject(proc_, 3000);
            }
            CloseHandle(proc_);
        } else {
            for _ in 0..80 {
                if FindWindowW(wz(crate::notify::IPC_CLASS).as_ptr(), wz("Rusty Explorer Shell").as_ptr()) == 0 {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}

fn shutdown() {
    crate::showfolder::stop();
    crate::cliphist::shutdown();
    let tid = HOOK_TID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
    }
    crate::ontop::stop();
    crate::shortcuts::recover_peek();
    crate::snap::give_back_arranging();
    desktop::close();
    // Give the screen back.
    for m in taskbar::monitors() {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        unsafe {
            GetMonitorInfoW(m, &mut mi);
            let mut r = mi.rcMonitor;
            SystemParametersInfoW(SPI_SETWORKAREA, 0, &mut r as *mut RECT as *mut c_void, SPIF_SENDCHANGE);
        }
    }
    for h in taskbar::with(|s| s.bars.clone()).unwrap_or_default() {
        unsafe { DestroyWindow(h) };
    }
}

// ------------------------------------------------------------------ run

/// `again`: after a crash, so the sign-in programs are running already.
pub fn run(session: bool, replace: bool, again: bool) {
    let test = app::test_mode();
    if test {
    } else if let Some((_, pid)) = explorer_tray() {
        let name = process_path(pid).map(|p| file_name(&p).to_ascii_lowercase()).unwrap_or_default();
        if !session && !replace {
            let what = if name == "explorer.exe" { tr!("Windows Explorer") } else { tr!("the current shell") };
            let r = message_box(
                0,
                &tf!("Rusty Explorer will replace {0} for this session: taskbar, Start, notification area, notifications and desktop.\n\nYou can switch back at any time from the taskbar's context menu (Exit Rusty Explorer).\n\nContinue?", what),
                "Rusty Explorer",
                MB_YESNO | MB_ICONQUESTION,
            );
            if r != IDYES {
                return;
            }
        }
        if !stop_explorer() {
            message_box(0, tr!("The current shell could not be closed."), "Rusty Explorer", MB_ICONERROR);
            return;
        }
    }
    app::IS_SHELL.store(true, Ordering::SeqCst);
    crate::cliphist::config_changed();
    if !test {
        unsafe {
        // Minimized windows are hidden instead of parked at the bottom-left.
        let mut mm = MINIMIZEDMETRICS { cbSize: std::mem::size_of::<MINIMIZEDMETRICS>() as u32, iWidth: 0, iHorzGap: 0, iVertGap: 0, iArrange: ARW_HIDE };
        SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, mm.cbSize, &mut mm as *mut _ as *mut c_void, 0);
        }
    }
    if !test {
        // keep the Open / Save As registration on this exe and its DLL version
        std::thread::spawn(crate::filedialog::refresh);
        // dialogs the DLL doesn't get (Office, GetOpenFileName apps): see dlgtake.rs
        crate::dlgtake::start();
        std::thread::spawn(crate::cpanel::keep_aliases_off);
    }
    if !test {
        crate::apphost::start();
    }
    if !test {
        crate::winimport::first_time();
        crate::winimport::network_once();
    }
    desktop::start();
    crate::shortcuts::recover_peek();
    crate::showfolder::start();
    taskbar::init();
    if !test { crate::osd::start(); }
    crate::slide::warm();
    crate::snap::init();
    crate::ontop::start();
    reconcile_bars();
    taskbar::apply_work_areas();
    crate::flyouts::restore_pinned();
    std::thread::spawn(startmenu::keep_apps);
    if !test {
        std::thread::spawn(hook_thread);
        crate::cpanel::start_dark_mode();
        crate::quiet::start();
        crate::wpn::start();
        announce();
    }
    // also when it isn't a sign-in (an update, a switch from Windows Explorer): the programs are running by then
    let first = test || crate::apphost::first_start();
    if session {
        let again = again || !first;
        if again {
            info!("startup: the sign-in items already ran in this session");
        }
        std::thread::spawn(move || {
            signal_ready();
            std::thread::sleep(std::time::Duration::from_millis(1200));
            if !desktop::wait_ready(std::time::Duration::from_secs(15)) {
                warn!("startup: the desktop isn't ready yet; starting the programs anyway");
            }
            if !again {
                run_startup();
            }
            if !test {
                crate::comeback::restore(if again { Start::Other } else { Start::SignIn });
            }
        });
    } else if !test {
        signal_ready();
        std::thread::spawn(move || {
            if replace {
                // on top of the desktop, and with their buttons on the taskbar
                desktop::wait_ready(std::time::Duration::from_secs(10));
            }
            crate::comeback::restore(if replace { Start::Restart } else { Start::Other });
        });
    }
    message_loop();
    if !test {
        shutdown();
    }
}

/// One taskbar per monitor (or just the primary one).
pub fn reconcile_bars() {
    let cfg = config::snapshot();
    let primary = taskbar::primary_monitor();
    let want: Vec<HMONITOR> = taskbar::monitors().into_iter().filter(|&m| m == primary || cfg.tb_all_monitors).collect();
    let bars = taskbar::with(|s| s.bars.clone()).unwrap_or_default();
    let mut have: Vec<(HWND, HMONITOR, bool)> = bars.iter().map(|&b| (b, taskbar::monitor_of_bar(b), b == app::shell_hwnd())).collect();
    // Primary bar must exist and live on the primary monitor.
    if !have.iter().any(|(_, _, p)| *p) {
        taskbar::create_bar(primary, true);
    } else if let Some(&(h, m, _)) = have.iter().find(|(_, _, p)| *p) {
        if m != primary {
            unsafe { PostMessageW(h, crate::app::WM_APP_CONFIG, 0, 0) };
        }
    }
    have.retain(|(_, _, p)| !*p);
    for (h, m, _) in &have {
        if !want.contains(m) || *m == primary {
            unsafe { DestroyWindow(*h) };
        }
    }
    for m in want {
        if m != primary && !have.iter().any(|(_, hm, _)| *hm == m) {
            taskbar::create_bar(m, false);
        }
    }
}

fn signal_ready() {
    for name in ["ShellDesktopSwitchEvent", "msgina: ShellReadyEvent", "Global\\msgina: ShellReadyEvent"] {
        unsafe {
            let e = OpenEventW(EVENT_MODIFY_STATE, 0, wz(name).as_ptr());
            if e != 0 {
                SetEvent(e);
                CloseHandle(e);
            }
        }
    }
}

// ------------------------------------------------------------------ startup programs

const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\";

fn approved(sub: &str, name: &str) -> bool {
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Some(b) = reg_get_binary(root, &format!("{APPROVED}{sub}"), name) {
            if !b.is_empty() && b[0] & 1 != 0 {
                return false;
            }
        }
    }
    true
}

/// One thing to start at sign-in.
pub enum StartupItem {
    /// A Run/RunOnce command line (already environment-expanded).
    Command { source: &'static str, name: String, cmd: String },
    /// A file in a Startup folder, opened through the shell.
    File { source: &'static str, path: String, dir: String },
}

/// Work out what Explorer would start at sign-in, honouring the
/// StartupApproved enable/disable flags. `consume` deletes RunOnce values.
pub fn startup_plan(consume: bool) -> Vec<StartupItem> {
    // Testing aid: only consider entries whose name starts with this prefix.
    let filter = std::env::var("BS_STARTUP_FILTER").ok().map(|f| f.to_lowercase());
    let keep = |name: &str| filter.as_ref().map_or(true, |f| name.to_lowercase().starts_with(f.as_str()));
    let run_key = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    let once_key = "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce";
    let mut v = Vec::new();
    // RunOnce first. Values are removed before running unless prefixed with '!'.
    for (root, source) in [(HKEY_LOCAL_MACHINE, "HKLM RunOnce"), (HKEY_CURRENT_USER, "HKCU RunOnce")] {
        for (name, cmd) in reg_values(root, once_key, false) {
            if !keep(&name) {
                continue;
            }
            if consume {
                reg_delete_value(root, once_key, &name);
            }
            v.push(StartupItem::Command { source, name, cmd: expand_env(&cmd) });
        }
    }
    let runs = [
        (HKEY_LOCAL_MACHINE, false, "Run", "HKLM Run"),
        (HKEY_LOCAL_MACHINE, true, "Run32", "HKLM Run (32-bit)"),
        (HKEY_CURRENT_USER, false, "Run", "HKCU Run"),
    ];
    for (root, wow, approved_key, source) in runs {
        for (name, cmd) in reg_values(root, run_key, wow) {
            if keep(&name) && approved(approved_key, &name) && !crate::settings::is_own_exe(&cmd) {
                v.push(StartupItem::Command { source, name, cmd: expand_env(&cmd) });
            }
        }
    }
    for (id, source) in [(&folders::STARTUP, tr!("Startup folder")), (&folders::COMMON_STARTUP, tr!("Common Startup folder"))] {
        let Some(dir) = known_folder(id) else { continue };
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.eq_ignore_ascii_case("desktop.ini") || !keep(&name) || !approved("StartupFolder", &name) {
                continue;
            }
            v.push(StartupItem::File { source, path: join_path(&dir, &name), dir: dir.clone() });
        }
    }
    v
}

/// Tell the programs that there is a new shell: they add their notification icons again, and the ones with live
/// wallpapers look for the desktop. Those may start before us (Wallpaper Engine has a service), when the desktop
/// doesn't answer yet or only the app host's is there, so they are told again once ours is ready.
fn announce() {
    let tell = || unsafe { PostMessageW(HWND_BROADCAST, taskbar::taskbar_created_msg(), 0, 0) };
    tell();
    let was_ready = desktop::wait_ready(std::time::Duration::ZERO);
    std::thread::spawn(move || {
        let t0 = std::time::Instant::now();
        if !desktop::wait_ready(std::time::Duration::from_secs(60)) {
            warn!("the desktop isn't ready after a minute");
            return;
        }
        if !was_ready {
            info!("the desktop was ready {:?} after the taskbar: telling the programs again", t0.elapsed());
            tell();
        }
        // one that looked before that may still finish in the wrong place
        for wait in [3, 7, 20] {
            std::thread::sleep(std::time::Duration::from_secs(wait));
            if crate::livewall::lost_in_host() {
                warn!("a live wallpaper is in the desktop of the app host, where it can't be seen: telling the programs again");
                tell();
            }
        }
    });
}

fn run_startup() {
    com_init();
    debug!("startup: running sign-in items");
    for item in startup_plan(true) {
        match item {
            StartupItem::Command { cmd, .. } => {
                run_command(0, &cmd);
            }
            StartupItem::File { path, dir, .. } => {
                shell_exec(0, &path, "", None, Some(&dir));
            }
        }
    }
}

/// `--startup-plan <file>`: write what would be started, without starting it.
pub fn write_startup_plan(out: &str) {
    let mut text = String::new();
    for item in startup_plan(false) {
        match item {
            StartupItem::Command { source, name, cmd } => text += &format!("{source}	{name}	{cmd}
"),
            StartupItem::File { source, path, .. } => text += &format!("{source}		{path}
"),
        }
    }
    let _ = std::fs::write(out, text);
}

// ------------------------------------------------------------------ hotkeys

/// Marks the keys `ll_keyboard` sends itself.
pub const OWN_INPUT: usize = 0xB5E11;
const KEYEVENTF_EXTENDEDKEY: u32 = 1;
const KEYEVENTF_KEYUP: u32 = 2;

/// Win+Space is choosing a keyboard layout until Win is let go.
static INPUT_CYCLE: AtomicBool = AtomicBool::new(false);

/// The key of one of our tools (hotkeys.rs) that is held down.
static TOOL_KEY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Alt+F4 with a packaged app in front: the app doesn't get it from Rusty Shell, so its frame is asked to close, as by its X.
unsafe fn close_packaged() -> bool {
    let h = GetAncestor(GetForegroundWindow(), GA_ROOT);
    h != 0 && class_name(h) == "ApplicationFrameWindow" && PostMessageW(h, WM_SYSCOMMAND, SC_CLOSE, 0) != 0
}

unsafe extern "system" fn ll_keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == 0 {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        if k.dwExtraInfo != OWN_INPUT {
            let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
            let up = wp as u32 == WM_KEYUP || wp as u32 == WM_SYSKEYUP;
            let vk = k.vkCode;
            if (down || up) && !crate::apphost::ours() && crate::switcher::key(vk, down, k.flags) {
                return 1;
            }
            if (down || up) && crate::emoji::key(vk, k.scanCode, down) {
                return 1;
            }
            if (down || up) && crate::officekeys::key(vk, down) {
                // all four keys of the Office key: Start and the menu of the window stay closed when they are let go
                WIN_USED.store(true, Ordering::SeqCst);
                keybd_event(0xE8, 0, 0, OWN_INPUT);
                keybd_event(0xE8, 0, KEYEVENTF_KEYUP, OWN_INPUT);
            }
            if up && TOOL_KEY.load(Ordering::SeqCst) == vk {
                TOOL_KEY.store(0, Ordering::SeqCst);
            }
            if vk == VK_LWIN as u32 || vk == VK_RWIN as u32 {
                if down {
                    if !WIN_DOWN.swap(true, Ordering::SeqCst) {
                        WIN_USED.store(false, Ordering::SeqCst);
                    }
                } else if up {
                    if PEEK_DOWN.swap(false, Ordering::SeqCst) { taskbar::post_cmd(Cmd::PeekEnd); }
                    // While a program run as administrator is in front, Windows keeps the keys from us: a
                    // release whose press we didn't see (Win+Tab from there) isn't the key alone.
                    let seen = WIN_DOWN.swap(false, Ordering::SeqCst);
                    LAST_WIN_UP.store(GetTickCount64(), Ordering::SeqCst);
                    if seen && !WIN_USED.load(Ordering::SeqCst) && GetAsyncKeyState(VK_CONTROL) >= 0 && GetAsyncKeyState(VK_MENU) >= 0 {
                        taskbar::post_cmd(Cmd::ToggleStart);
                    }
                    if INPUT_CYCLE.swap(false, Ordering::SeqCst) {
                        taskbar::post_cmd(Cmd::InputDone);
                    }
                    // Windows opens its own Start (which the app host brings along) when the key
                    // was pressed alone, and it doesn't see the keys taken below: show it another
                    // one, which means nothing, before the release.
                    keybd_event(0xE8, 0, 0, OWN_INPUT);
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, OWN_INPUT);
                    keybd_event(vk as u8, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP, OWN_INPUT);
                    return 1;
                }
            } else if vk == 0xBC && WIN_DOWN.load(Ordering::SeqCst) && (down || up) && GetAsyncKeyState(VK_CONTROL) >= 0 && GetAsyncKeyState(VK_MENU) >= 0 {
                WIN_USED.store(true, Ordering::SeqCst);
                if down && !PEEK_DOWN.swap(true, Ordering::SeqCst) { taskbar::post_cmd(Cmd::Peek); }
                if up && PEEK_DOWN.swap(false, Ordering::SeqCst) { taskbar::post_cmd(Cmd::PeekEnd); }
                return 1;
            } else if down && vk == 0x73 /*VK_F4*/ && GetAsyncKeyState(VK_MENU) < 0 && GetAsyncKeyState(VK_CONTROL) >= 0 && crate::apphost::ours() && (TOOL_KEY.load(Ordering::SeqCst) == vk || close_packaged()) {
                // (once, however long it is held, or the window behind would close too)
                TOOL_KEY.store(vk, Ordering::SeqCst);
                return 1;
            } else if down && WIN_DOWN.load(Ordering::SeqCst) {
                WIN_USED.store(true, Ordering::SeqCst);
                let shift = GetAsyncKeyState(VK_SHIFT) < 0;
                let alt = GetAsyncKeyState(VK_MENU) < 0;
                let ctrl = GetAsyncKeyState(VK_CONTROL) < 0;
                if (vk == b'B' as u32 && ctrl && shift && !alt) || (vk == b'L' as u32 && !ctrl && !shift && !alt) {
                    return CallNextHookEx(0, code, wp, lp);
                }
                if let Some(c) = crate::hotkeys::find(vk, ctrl, alt, shift) {
                    if alt {
                        // Alt pressed and let go with nothing between opens the menu of the window
                        keybd_event(0xE8, 0, 0, OWN_INPUT);
                        keybd_event(0xE8, 0, KEYEVENTF_KEYUP, OWN_INPUT);
                    }
                    // (once, however long it is held)
                    if TOOL_KEY.swap(vk, Ordering::SeqCst) != vk {
                        taskbar::post_cmd(c);
                    }
                    return 1;
                }
                if ctrl && alt && shift {
                    // the Office key and a letter; what isn't ours is for other programs
                    let Some(c) = crate::officekeys::find(vk) else { return CallNextHookEx(0, code, wp, lp) };
                    keybd_event(0xE8, 0, 0, OWN_INPUT);
                    keybd_event(0xE8, 0, KEYEVENTF_KEYUP, OWN_INPUT);
                    if TOOL_KEY.swap(vk, Ordering::SeqCst) != vk {
                        taskbar_post_raw(c);
                    }
                    return 1;
                }
                // Ctrl+Win with D, F4 or an arrow: the desktops of Rusty Shell
                if crate::apphost::ours() && GetAsyncKeyState(VK_CONTROL) < 0 && (matches!(vk as u8, b'D' | 0x73) || vk == VK_LEFT || vk == VK_RIGHT) {
                    return CallNextHookEx(0, code, wp, lp);
                }
                let cmd = match vk as u8 {
                    b'E' => Some(Cmd::Explorer),
                    b'R' => Some(Cmd::Run),
                    b'D' => Some(Cmd::ShowDesktop),
                    b'M' if !shift => Some(Cmd::MinimizeAll),
                    b'I' => Some(Cmd::Settings),
                    b'X' => Some(Cmd::QuickMenu),
                    b'S' if shift => Some(Cmd::ScreenClip),
                    b'S' | b'Q' => Some(Cmd::Search),
                    b'A' => Some(Cmd::QuickSettings),
                    b'N' => Some(Cmd::NotificationCenter),
                    b'Z' => Some(Cmd::SnapLayouts),
                    // Win+. and Win+;
                    0xBE | 0xBA => Some(Cmd::Emoji),
                    b'H' if shift => { crate::dictate::show_menu(); return 1; }
                    b'H' => Some(Cmd::Dictate),
                    0x09 if !crate::apphost::ours() && crate::switcher::enabled() => {
                        taskbar_post_raw(crate::switcher::WIN_TAB);
                        return 1;
                    }
                    b'V' if !shift && !crate::apphost::ours() && crate::cliphist::hook_enabled() => Some(Cmd::ClipHistory),
                    b'1'..=b'9' => {
                        if alt {
                            keybd_event(0xE8, 0, 0, OWN_INPUT);
                            keybd_event(0xE8, 0, KEYEVENTF_KEYUP, OWN_INPUT);
                        }
                        let base = if alt { Cmd::NumberMenu } else if GetAsyncKeyState(VK_CONTROL) < 0 { Cmd::NumberLast } else if shift { Cmd::NumberNew } else { Cmd::Activate1 };
                        taskbar_post_raw(base as usize + (vk as usize - b'1' as usize));
                        return 1;
                    }
                    _ => None,
                };
                let cmd = cmd.or(match vk {
                    0x20 => {
                        INPUT_CYCLE.store(true, Ordering::SeqCst);
                        Some(if shift { Cmd::PrevInput } else { Cmd::NextInput })
                    }
                    VK_LEFT if !shift => Some(Cmd::SnapLeft),
                    VK_RIGHT if !shift => Some(Cmd::SnapRight),
                    VK_UP if !shift => Some(Cmd::Maximize),
                    VK_DOWN if !shift => Some(Cmd::RestoreDown),
                    _ => None,
                });
                if let Some(c) = cmd.is_none().then(|| if alt || ctrl { None } else { crate::shortcuts::find(vk, shift) }).flatten() {
                    // (once, however long it is held; only the focus on the taskbar goes on)
                    if TOOL_KEY.swap(vk, Ordering::SeqCst) != vk || matches!(c, Cmd::FocusTasks | Cmd::FocusTray) {
                        taskbar::post_cmd(c);
                    }
                    return 1;
                }
                if let Some(c) = cmd {
                    taskbar::post_cmd(c);
                    return 1;
                }
            } else if down && vk == 0xB7 {
                // VK_LAUNCH_APP2: the keyboard's calculator key
                taskbar::post_cmd(Cmd::Calculator);
                return 1;
            } else if down && vk == VK_ESCAPE as u32 && crate::dictate::escape() {
                return 1;
            } else if down && vk == VK_ESCAPE as u32 && GetAsyncKeyState(VK_CONTROL) < 0 && GetAsyncKeyState(VK_SHIFT) < 0 {
                taskbar::post_cmd(Cmd::TaskMgr);
                return 1;
            } else if down && vk == VK_ESCAPE as u32 && GetAsyncKeyState(VK_CONTROL) < 0 && GetAsyncKeyState(VK_MENU) >= 0 {
                // Ctrl+Esc is the other way to open Start
                taskbar::post_cmd(Cmd::ToggleStart);
                return 1;
            }
        }
    }
    CallNextHookEx(0, code, wp, lp)
}

fn taskbar_post_raw(v: usize) {
    unsafe { PostMessageW(taskbar::primary(), taskbar::WM_SHELL_CMD, v, 0) };
}

fn hook_thread() {
    unsafe {
        HOOK_TID.store(GetCurrentThreadId(), Ordering::SeqCst);
        let h = SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard, hinst(), 0);
        if h == 0 {
            warn!("keyboard hook failed: {}", last_error());
            return;
        }
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(h);
    }
}

/// Execute a shell command on the taskbar thread.
pub fn command(c: usize, monitor: HMONITOR) {
    let fg = unsafe { GetForegroundWindow() };
    let mon = unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTOPRIMARY) };
    let _ = monitor;
    match c {
        x if x == Cmd::ToggleStart as usize => {
            // The hook saw this press, and kept it from Windows: it is never one that Windows told us too.
            startmenu::toggle_by_key(mon, false);
        }
        x if x == Cmd::Explorer as usize => crate::fm::open_window(crate::fm::start_loc(), None),
        x if x == Cmd::Run as usize => startmenu::run_dialog(),
        x if x == Cmd::ShowDesktop as usize => taskbar::toggle_show_desktop(),
        x if x == Cmd::MinimizeAll as usize => taskbar::minimize_all(),
        x if x == Cmd::Settings as usize => taskbar::launch("ms-settings:"),
        x if x == Cmd::ScreenClip as usize => crate::capture::start(),
        x if x == Cmd::Calculator as usize => taskbar::launch("calculator:"),
        x if x == Cmd::TaskMgr as usize => taskbar::launch("taskmgr.exe"),
        x if x == Cmd::Search as usize => startmenu::toggle_by_key(mon, true),
        x if x == Cmd::NotificationCenter as usize => {
            crate::flyouts::show_notifications(taskbar::end_anchor());
        }
        x if x == Cmd::QuickSettings as usize => crate::quick::toggle(taskbar::end_anchor(), crate::quick::Entry::Quick),
        x if x == Cmd::QuickMenu as usize => {
            let bar = taskbar::primary();
            let m = taskbar::quick_menu();
            let anchor = taskbar::start_anchor(taskbar::monitor_of_bar(bar));
            let id = taskbar::menu_at(bar, &m, &anchor);
            taskbar::run_quick(id);
        }
        x if x == Cmd::SnapLeft as usize || x == Cmd::SnapRight as usize || x == Cmd::Maximize as usize || x == Cmd::RestoreDown as usize => {
            use crate::snap::Arrow;
            let key = match x {
                y if y == Cmd::SnapLeft as usize => Arrow::Left,
                y if y == Cmd::SnapRight as usize => Arrow::Right,
                y if y == Cmd::Maximize as usize => Arrow::Up,
                _ => Arrow::Down,
            };
            crate::snap::arrow(fg, key);
        }
        x if x == Cmd::NextInput as usize => crate::flyouts::cycle_input(1),
        x if x == Cmd::PrevInput as usize => crate::flyouts::cycle_input(-1),
        x if x == Cmd::InputDone as usize => crate::flyouts::cycle_done(),
        x if x == Cmd::SnapLayouts as usize => crate::snap::show_picker(fg),
        x if x == Cmd::Palette as usize => crate::palette::toggle(mon),
        x if x == Cmd::PickColor as usize => crate::colorpick::start(),
        x if x == Cmd::OnTop as usize => crate::ontop::toggle(fg),
        x if x == Cmd::Calendar as usize => crate::flyouts::show_calendar(taskbar::clock_anchor()),
        x if x == Cmd::Emoji as usize => crate::emoji::toggle(mon),
        x if x == Cmd::Dictate as usize => crate::dictate::toggle(),
        x if x == Cmd::ClipHistory as usize => crate::cliphist::toggle(mon),
        x if (crate::switcher::NEXT..=crate::switcher::WIN_TAB).contains(&x) => crate::switcher::command(x),
        x if crate::shortcuts::run(x, fg, mon) => {}
        99 => taskbar::reload_pins(),
        x if (crate::officekeys::FIRST..crate::officekeys::FIRST + crate::officekeys::ALL.len()).contains(&x) => crate::officekeys::run(x - crate::officekeys::FIRST),
        x if x >= Cmd::Activate1 as usize && x < Cmd::Activate1 as usize + 9 => {
            taskbar::activate_nth(x - Cmd::Activate1 as usize);
        }
        _ => {}
    }
}

// ------------------------------------------------------------------ power

#[derive(Clone, Copy)]
pub enum Power {
    Lock,
    SignOut,
    Sleep,
    Hibernate,
    Restart,
    Shutdown,
}

fn enable_shutdown_privilege() {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) == 0 {
            return;
        }
        let mut tp: TOKEN_PRIVILEGES = zeroed();
        tp.PrivilegeCount = 1;
        LookupPrivilegeValueW(std::ptr::null(), wz("SeShutdownPrivilege").as_ptr(), &mut tp.Luid);
        tp.Attributes = SE_PRIVILEGE_ENABLED;
        AdjustTokenPrivileges(tok, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
        CloseHandle(tok);
    }
}

pub fn power(p: Power) {
    unsafe {
        match p {
            Power::Lock => {
                LockWorkStation();
            }
            Power::SignOut => {
                ExitWindowsEx(EWX_LOGOFF, 0);
            }
            Power::Sleep => {
                SetSuspendState(0, 0, 0);
            }
            Power::Hibernate => {
                SetSuspendState(1, 0, 0);
            }
            Power::Restart => {
                enable_shutdown_privilege();
                ExitWindowsEx(EWX_REBOOT, 0x80000000 | 0x4); // SHTDN_REASON_FLAG_PLANNED | minor other
            }
            Power::Shutdown => {
                enable_shutdown_privilege();
                ExitWindowsEx(EWX_POWEROFF | EWX_SHUTDOWN, 0x80000000);
            }
        }
    }
}

pub fn open_terminal(admin: bool) {
    let wt = expand_env("%LOCALAPPDATA%\\Microsoft\\WindowsApps\\wt.exe");
    let (exe, args) = if path_exists(&wt) { (wt, String::new()) } else { ("powershell.exe".to_string(), String::new()) };
    let home = known_folder(&folders::PROFILE);
    if admin {
        taskbar::launch_admin(&exe, &args, home);
    } else {
        shell_exec(0, &exe, &args, None, home.as_deref());
    }
}
