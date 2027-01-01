//! The host Windows' own apps need. Settings, the Store, Calculator and the other packaged apps
//! are started in their container by Windows, but the start is finished by a part of Windows that
//! explorer.exe brings up; without it they fail with 0x80040900. Windows 11 has that part on its
//! own as ShellAppRuntime.exe, so the shell starts it, before its own windows: started later, the
//! apps stay on their splash screen. Windows 10 doesn't have it.
//!
//! There is a second one, of our own and optional: Rusty Shell (`apps/Rusty Shell`, experimental), which does this,
//! Alt+Tab, Win+Tab, the virtual desktops and Win+V. While it is installed and `own_shell` is on, it is the one that
//! is started; if it can't start, or ends three times, Microsoft's takes its place until the next sign-in.
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> BOOL;
}

const HOST: &str = "ShellAppRuntime.exe";
const OURS: &str = "rusty-shell.exe";
/// The host is ours (`ours`), kept here because the keyboard hook asks.
static IS_OURS: AtomicBool = AtomicBool::new(false);
/// Ours couldn't do it: Microsoft's until this process ends.
static GAVE_UP: AtomicBool = AtomicBool::new(false);
/// Going back to explorer.exe: don't start it again.
static STOPPED: AtomicBool = AtomicBool::new(false);

/// Process and program that own the session's shell window.
fn owner() -> Option<(HWND, u32, String)> {
    let h = unsafe { GetShellWindow() };
    if h == 0 {
        return None;
    }
    let pid = window_pid(h);
    Some((h, pid, file_name(&process_path(pid)?).to_string()))
}
fn host() -> Option<(HWND, u32)> {
    owner().filter(|o| o.2.eq_ignore_ascii_case(HOST) || is_ours(&o.2)).map(|o| (o.0, o.1))
}
/// (after an update the one that runs is called `rusty-shell.exe.old`)
fn is_ours(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with(OURS)
}

/// Rusty Shell, when it is installed: beside our folder, or in it.
pub fn installed() -> Option<String> {
    let exe = exe_path();
    let folder = std::path::Path::new(&exe).parent()?;
    [folder.parent()?.join("Rusty Shell").join(OURS), folder.join(OURS)].into_iter().find(|p| p.is_file()).map(|p| p.display().to_string())
}
/// Is Rusty Shell doing the work now? It has desktops, with keys that are otherwise ours.
pub fn ours() -> bool {
    IS_OURS.load(Ordering::SeqCst)
}
/// The one that should run.
fn wanted() -> Option<String> {
    installed().filter(|_| crate::config::get().own_shell && !GAVE_UP.load(Ordering::SeqCst))
}

/// Its process, when it has the shell window.
pub fn pid() -> Option<u32> {
    host().map(|h| h.1)
}

/// Can packaged apps start: the host is running, or explorer.exe is.
pub fn ready() -> bool {
    owner().is_some_and(|o| o.2.eq_ignore_ascii_case(HOST) || is_ours(&o.2) || o.2.eq_ignore_ascii_case("explorer.exe"))
}

/// The host runs the sign-in programs too unless these (Explorer's own) marks say it's done, and
/// it ignores the ones turned off in Task Manager. `shell::run_startup` runs them.
fn mark_startup_done() {
    let mut session = 0u32;
    unsafe {
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) == 0 {
            return;
        }
        for mark in ["RunStuffHasBeenRun", "StartupHasBeenRun"] {
            let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{session}\{mark}");
            let mut k: HKEY = 0;
            // REG_OPTION_VOLATILE: gone with the session
            if RegCreateKeyExW(HKEY_CURRENT_USER, wz(&path).as_ptr(), 0, std::ptr::null(), 1, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) == 0 {
                RegCloseKey(k);
            }
        }
    }
}

/// Is this the first time the shell starts since the user signed in? Windows starts it again by itself when it ends (End task,
/// both of our processes gone), and the sign-in programs must not run twice. If it can't be told, yes.
pub fn first_start() -> bool {
    let (mut session, mut made, mut k) = (0u32, 1u32, 0 as HKEY);
    unsafe {
        if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) == 0 {
            return true;
        }
        let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{session}\RustyExplorerHasStarted");
        // REG_OPTION_VOLATILE: gone with the session
        if RegCreateKeyExW(HKEY_CURRENT_USER, wz(&path).as_ptr(), 0, std::ptr::null(), 1, KEY_WRITE, std::ptr::null_mut(), &mut k, &mut made) != 0 {
            return true;
        }
        RegCloseKey(k);
    }
    made == 1 // REG_CREATED_NEW_KEY
}

/// Start the host and wait for it, at most 5 seconds.
pub fn start() {
    let want = wanted();
    if let Some((_, pid)) = host() {
        let now = process_path(pid).unwrap_or_default();
        let right = match &want {
            Some(exe) => now.eq_ignore_ascii_case(exe),
            None => !is_ours(file_name(&now)),
        };
        // an app that is open belongs to the one that runs: then the change waits for the next sign-in
        if !right && !apps_open() {
            info!("changing the app host");
            end_host();
        }
    }
    if ready() {
        IS_OURS.store(owner().is_some_and(|o| is_ours(&o.2)), Ordering::SeqCst);
        hide_desktop();
        watch();
        return;
    }
    if want.is_some_and(|exe| launch_ours(&exe)) {
        watch();
        return;
    }
    let exe = expand_env(r"%SystemRoot%\System32\ShellAppRuntime.exe");
    if !path_exists(&exe) {
        warn!("{exe} doesn't exist: Settings and Store apps can't start");
        return;
    }
    launch_host(&exe);
    watch();
}

/// Is there a window of a packaged app, also one that is put to sleep?
fn apps_open() -> bool {
    let (class, mut h) = (wz("ApplicationFrameWindow"), 0);
    for _ in 0..500 {
        h = unsafe { FindWindowExW(0, h, class.as_ptr(), std::ptr::null()) };
        if h == 0 {
            return false;
        }
        if unsafe { IsWindowVisible(h) } != 0 {
            return true;
        }
    }
    false
}

/// Start Rusty Shell. False: it can't on this Windows, and won't be tried again.
fn launch_ours(exe: &str) -> bool {
    mark_startup_done();
    let t0 = Instant::now();
    let log = std::path::Path::new(&crate::logging::dir()).join("rusty-shell.log");
    if std::fs::metadata(&log).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&log);
    }
    let errors = std::fs::OpenOptions::new().create(true).append(true).open(&log).map_or_else(|_| std::process::Stdio::null(), Into::into);
    use std::process::Stdio;
    let mut child = match std::process::Command::new(exe).arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(errors).spawn() {
        Ok(c) => c,
        Err(e) => {
            warn!("{OURS} could not be started: {e}");
            GAVE_UP.store(true, Ordering::SeqCst);
            return false;
        }
    };
    let prop = wz("RustyShell.Ready");
    while t0.elapsed() < Duration::from_secs(12) {
        if owner().is_some_and(|o| o.1 == child.id() && unsafe { GetPropW(o.0, prop.as_ptr()) } != 0) {
            info!("{OURS} ready after {:?}", t0.elapsed());
            IS_OURS.store(true, Ordering::SeqCst);
            return true;
        }
        if let Ok(Some(code)) = child.try_wait() {
            warn!("{OURS} ended at its start ({code}): see rusty-shell.log; using Microsoft's");
            GAVE_UP.store(true, Ordering::SeqCst);
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    warn!("{OURS} didn't get ready in time; using Microsoft's");
    let _ = child.kill();
    let _ = child.wait();
    GAVE_UP.store(true, Ordering::SeqCst);
    false
}

fn launch_host(exe: &str) {
    IS_OURS.store(false, Ordering::SeqCst);
    mark_startup_done();
    let t0 = Instant::now();
    if let Err(e) = std::process::Command::new(exe).spawn() {
        warn!("{HOST} could not be started: {e}");
        return;
    }
    while host().is_none() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(30));
    }
    match host() {
        Some(_) => info!("{HOST} ready after {:?}", t0.elapsed()),
        None => warn!("{HOST} didn't get ready in time"),
    }
    hide_desktop();
}

/// Its desktop window only paints a solid colour over the screen. Hidden, it still does its job.
fn hide_desktop() {
    if let Some((h, _)) = host() {
        if unsafe { IsWindowVisible(h) } != 0 {
            unsafe { ShowWindowAsync(h, SW_HIDE) };
        }
    }
}

/// Keep it hidden, and start it again if it ends.
fn watch() {
    std::thread::Builder::new()
        .name("app-host".into())
        .spawn(|| {
            let exe = expand_env(r"%SystemRoot%\System32\ShellAppRuntime.exe");
            let t0 = Instant::now();
            let (mut restarts, mut ends, mut told) = (0, 0, false);
            loop {
                let often = t0.elapsed() < Duration::from_secs(20);
                // (ours is looked at more often: it is the one that may crash)
                std::thread::sleep(Duration::from_millis(if often { 500 } else if ours() { 2_000 } else { 10_000 }));
                if STOPPED.load(Ordering::SeqCst) {
                    return;
                }
                if GAVE_UP.load(Ordering::SeqCst) && !told && crate::app::shell_hwnd() != 0 {
                    told = true;
                    let text = tr!("Rusty Shell, which is experimental, couldn't go on. Microsoft's own takes its place until you sign in again.");
                    crate::notify::send_warning(tr!("Rusty Shell"), text, "Rusty Explorer", crate::notify::Action::None);
                }
                hide_desktop();
                if owner().is_none() && ours() {
                    // what it had hidden comes back first: a helper of its own does that, as the shell for a moment
                    std::thread::sleep(Duration::from_millis(700));
                    if owner().is_some() {
                        continue;
                    }
                    ends += 1;
                    warn!("{OURS} ended ({ends})");
                    if ends >= 3 {
                        GAVE_UP.store(true, Ordering::SeqCst);
                    }
                    if wanted().is_some_and(|exe| launch_ours(&exe)) {
                        continue;
                    }
                    IS_OURS.store(false, Ordering::SeqCst);
                }
                if owner().is_none() && restarts < 5 {
                    restarts += 1;
                    warn!("{HOST} ended; starting it again");
                    launch_host(&exe);
                }
            }
        })
        .ok();
}

/// Before starting explorer.exe: it only becomes the shell when nobody has the shell window.
pub fn stop() {
    STOPPED.store(true, Ordering::SeqCst);
    end_host();
}
fn end_host() {
    let Some((h, pid)) = host() else { return };
    unsafe {
        if owner().is_some_and(|o| is_ours(&o.2)) {
            // it shows what it has hidden before it ends
            PostMessageW(h, RegisterWindowMessageW(wz("RustyShell.Stop").as_ptr()), 0, 0);
            let t0 = Instant::now();
            while host().is_some() && t0.elapsed() < Duration::from_secs(4) {
                std::thread::sleep(Duration::from_millis(30));
            }
            if host().is_none() {
                return;
            }
        }
        let p = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        if p != 0 {
            TerminateProcess(p, 0);
            WaitForSingleObject(p, 3000);
            CloseHandle(p);
        }
    }
}
