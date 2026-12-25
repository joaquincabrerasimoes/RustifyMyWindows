//! The guardian: a second, tiny process that watches the shell from outside, so nobody is left
//! without a desktop. When the shell crashes in any way or hangs, it starts a new one; after
//! several crashes in a row it starts Windows Explorer instead and says so. The shell starts it
//! first thing and keeps it running. A shell that ends normally (exit code 0: sign-out, Exit,
//! another version taking over) or that the user ended (code 1: End task in any task manager,
//! taskkill) is left alone.
use crate::plugins::safe;
use crate::sys::*;
use crate::util::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
extern "system" {
    fn GetExitCodeProcess(p: HANDLE, code: *mut u32) -> BOOL;
    fn CreateMutexW(sa: *const core::ffi::c_void, owned: BOOL, name: *const u16) -> HANDLE;
}

/// The taskbar doesn't answer for this long: the shell is stuck for good.
const HUNG: Duration = Duration::from_secs(40);
const HUNG_EXIT: u32 = 0x4855_4E47;

/// Only one shell at a time: Windows may start one (AutoRestartShell) while the guardian does.
/// False when another one is running and stays.
pub fn claim_shell(wait_ms: u32) -> bool {
    unsafe {
        let m = CreateMutexW(std::ptr::null(), 0, wz("Local\\RustyExplorerShell").as_ptr());
        // kept until the process ends; an abandoned one (0x80, its owner crashed) is ours
        m == 0 || matches!(WaitForSingleObject(m, wait_ms), 0 | 0x80)
    }
}

static LEAVING: AtomicBool = AtomicBool::new(false);

/// In the shell: start the guardian, and start it again if something ends it.
pub fn start() {
    let _ = std::thread::Builder::new().name("guard".into()).spawn(|| {
        for _ in 0..5 {
            let mut c = std::process::Command::new(exe_path());
            c.args(["--guard", &std::process::id().to_string()]);
            match c.spawn() {
                Ok(mut p) => {
                    let _ = p.wait();
                }
                Err(e) => warn!("the guardian could not be started: {e}"),
            }
            if LEAVING.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
/// The shell is ending normally.
pub fn leaving() {
    LEAVING.store(true, Ordering::SeqCst);
}

fn session_ending() -> bool {
    unsafe { GetSystemMetrics(0x2000 /*SM_SHUTTINGDOWN*/) != 0 }
}
/// The shell's taskbar, while it doesn't answer.
fn stuck(pid: u32) -> bool {
    let h = unsafe { FindWindowW(wz("Shell_TrayWnd").as_ptr(), std::ptr::null()) };
    h != 0 && window_pid(h) == pid && unsafe { IsHungAppWindow(h) } != 0
}

/// `--guard <pid>`: watch that shell until it ends.
pub fn run(pid: u32) {
    let p = unsafe { OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if p == 0 {
        return;
    }
    let mut since: Option<Instant> = None;
    let mut last = Instant::now();
    while unsafe { WaitForSingleObject(p, 5000) } == 258 /*WAIT_TIMEOUT*/ {
        // the PC slept, or was busy: start counting again
        let paused = last.elapsed() > Duration::from_secs(15);
        last = Instant::now();
        if paused || !stuck(pid) {
            since = None;
        } else if since.get_or_insert_with(Instant::now).elapsed() > HUNG && !session_ending() {
            error!("the shell has not answered for {} s: ending it", HUNG.as_secs());
            unsafe { TerminateProcess(p, HUNG_EXIT) };
        }
    }
    let mut code = 0u32;
    unsafe {
        GetExitCodeProcess(p, &mut code);
        CloseHandle(p);
    }
    if code == 0 || session_ending() {
        return;
    }
    if code == 1 {
        info!("the shell was ended by the user: not starting it again");
        return;
    }
    let crashes = safe::shell_ended(code);
    warn!("the shell ended with 0x{code:X}; {crashes} in a row");
    // a sign-out ends processes in any order: give it time to show
    std::thread::sleep(Duration::from_millis(500));
    if session_ending() {
        return;
    }
    if crashes < safe::STREAK_GIVE_UP {
        match std::process::Command::new(exe_path()).args(["--session", "--after-crash"]).spawn() {
            Ok(_) => return,
            Err(e) => error!("the shell could not be started again: {e}"),
        }
    }
    safe::gave_up();
    crate::shell::restore_explorer();
    let text = "Rusty Explorer stopped working several times in a row, so Windows Explorer was started instead.\n\nTry Rusty Explorer again now?\n\nThe logs are in %LOCALAPPDATA%\\RustyExplorer\\logs.";
    if message_box(0, text, "Rusty Explorer", MB_YESNO | MB_ICONWARNING) == IDYES {
        let _ = std::process::Command::new(exe_path()).arg("--replace").spawn();
    }
}
