//! The host Windows' own apps need. Settings, the Store, Calculator and the other packaged apps
//! are started in their container by Windows, but the start is finished by a part of Windows that
//! explorer.exe brings up; without it they fail with 0x80040900. Windows 11 has that part on its
//! own as ShellAppRuntime.exe, so the shell starts it, before its own windows: started later, the
//! apps stay on their splash screen. Windows 10 doesn't have it.
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> BOOL;
}

const HOST: &str = "ShellAppRuntime.exe";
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
    owner().filter(|o| o.2.eq_ignore_ascii_case(HOST)).map(|o| (o.0, o.1))
}

/// Its process, when it has the shell window.
pub fn pid() -> Option<u32> {
    host().map(|h| h.1)
}

/// Can packaged apps start: the host is running, or explorer.exe is.
pub fn ready() -> bool {
    owner().is_some_and(|o| o.2.eq_ignore_ascii_case(HOST) || o.2.eq_ignore_ascii_case("explorer.exe"))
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

/// Start the host and wait for it, at most 5 seconds.
pub fn start() {
    if ready() {
        hide_desktop();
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

fn launch_host(exe: &str) {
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
            let mut restarts = 0;
            loop {
                std::thread::sleep(if t0.elapsed() < Duration::from_secs(20) { Duration::from_millis(500) } else { Duration::from_secs(10) });
                if STOPPED.load(Ordering::SeqCst) {
                    return;
                }
                hide_desktop();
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
    let Some((_, pid)) = host() else { return };
    unsafe {
        let p = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        if p != 0 {
            TerminateProcess(p, 0);
            WaitForSingleObject(p, 3000);
            CloseHandle(p);
        }
    }
}
