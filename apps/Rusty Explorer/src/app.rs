//! Process wide state: registered top level windows, app messages and flags.
use crate::sys::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
use std::sync::Mutex;

/// Configuration changed: windows should re-read config and repaint.
pub const WM_APP_CONFIG: u32 = WM_APP + 900;
/// A location changed (lparam: Box<String> location key). Windows showing it refresh.
pub const WM_APP_LOC_CHANGED: u32 = WM_APP + 901;
/// Drives or network connections changed.
pub const WM_APP_DRIVES: u32 = WM_APP + 902;
/// Theme changed.
pub const WM_APP_THEME: u32 = WM_APP + 903;
/// Sent to a process's IPC window: config.ini was changed by another process.
pub const WM_APP_CONFIG_RELOAD: u32 = WM_APP + 904;

pub static IS_SHELL: AtomicBool = AtomicBool::new(false);
/// Test mode: run the shell UI next to explorer without taking over the session.
pub static TEST_MODE: AtomicBool = AtomicBool::new(false);
/// The primary taskbar window (notifications are routed through it).
pub static SHELL_HWND: AtomicIsize = AtomicIsize::new(0);
/// The hidden IPC window of this process.
pub static IPC_HWND: AtomicIsize = AtomicIsize::new(0);

/// Sent to this process's IPC window: something for the main thread (`Ask`, in `wp`).
pub const WM_APP_ASK: u32 = WM_APP + 905;
/// What only the main thread may do: its windows outlive the one the click came from.
#[derive(Clone, Copy)]
pub enum Ask {
    Plugins = 1,
    Restart = 2,
}
pub fn ask_main(a: Ask) {
    unsafe { PostMessageW(IPC_HWND.load(Ordering::SeqCst), WM_APP_ASK, a as usize, 0) };
}
/// Open file manager windows in this process.
pub static FM_WINDOWS: AtomicUsize = AtomicUsize::new(0);

static WINDOWS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

pub fn register(h: HWND) {
    WINDOWS.lock().unwrap().push(h);
}
pub fn unregister(h: HWND) {
    WINDOWS.lock().unwrap().retain(|&x| x != h);
}
pub fn windows() -> Vec<HWND> {
    WINDOWS.lock().unwrap().clone()
}
pub fn broadcast(msg: u32, wp: usize, lp: isize) {
    for h in windows() {
        unsafe { PostMessageW(h, msg, wp, lp) };
    }
}
/// Tell every window that the contents of a location changed.
pub fn location_changed(key: &str) {
    for h in windows() {
        crate::util::post_box(h, WM_APP_LOC_CHANGED, 0, key.to_string());
    }
}
pub fn is_shell() -> bool {
    IS_SHELL.load(Ordering::Relaxed)
}
pub fn test_mode() -> bool {
    TEST_MODE.load(Ordering::Relaxed)
}
pub fn shell_hwnd() -> HWND {
    SHELL_HWND.load(Ordering::Relaxed)
}
