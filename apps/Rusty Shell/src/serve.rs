//! `rusty-shell serve`: everything Rusty Explorer needs behind it, in one process, in the place of Microsoft's
//! `ShellAppRuntime.exe`. Rusty Explorer starts it (`apphost.rs`), keeps the taskbar, Start, the desktop and its own
//! shortcuts, and goes back to Microsoft's program when this one can't start or keeps ending.
//!
//! One window here is the shell window of the session, and the right to change other programs' windows that comes with
//! it is asked for once (`key`); each part runs on a thread of its own. The apps part is the one that can't be
//! missing: without it this process ends. What goes wrong is written to the standard error, which Rusty Explorer
//! keeps in its folder of logs: numbers only, no names of apps, windows or files.

use std::ffi::c_void;
use std::mem::{size_of, transmute_copy, zeroed};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const WM_TIMER: u32 = 0x0113;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_TASKLIST: usize = 0xf130;
/// How long it waits for a taskbar (a Rusty Explorer that is starting again, after an update) before it ends by itself.
const ALONE: Duration = Duration::from_secs(90);

static RUNNING: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
static KEY: AtomicU64 = AtomicU64::new(0);
static STOP: AtomicU32 = AtomicU32::new(0);
static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Do the parts run together in here? Then the shell window and the rights are this module's.
pub fn together() -> bool { RUNNING.load(Ordering::Acquire) }
pub fn stopping() -> bool { STOPPING.load(Ordering::Acquire) }
/// The right to change other programs' windows; each thread turns it on for itself.
pub fn key() -> u64 { KEY.load(Ordering::Acquire) }
/// As long as the session: the parts were written with an end.
pub fn no_end() -> Instant { Instant::now() + Duration::from_secs(10 * 365 * 24 * 3600) }

#[repr(C)]
struct WndClass {
    style: u32, proc: Option<unsafe extern "system" fn(isize, u32, usize, isize) -> isize>, class_extra: i32,
    window_extra: i32, instance: isize, icon: isize, cursor: isize, background: isize, menu: *const u16, name: *const u16,
}
#[repr(C)]
struct Msg { hwnd: isize, message: u32, wp: usize, lp: isize, time: u32, x: i32, y: i32, private: u32 }

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> isize;
    fn SetShellWindow(hwnd: isize) -> i32;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
        parent: isize, menu: isize, instance: isize, param: *const c_void) -> isize;
    fn DestroyWindow(hwnd: isize) -> i32;
    fn DefWindowProcW(hwnd: isize, message: u32, wp: usize, lp: isize) -> isize;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn FindWindowW(class: *const u16, title: *const u16) -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn AllowSetForegroundWindow(pid: u32) -> i32;
    fn PostMessageW(hwnd: isize, message: u32, wp: usize, lp: isize) -> i32;
    fn PostQuitMessage(code: i32);
    fn GetMessageW(msg: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn SetTimer(hwnd: isize, id: usize, ms: u32, f: *const c_void) -> usize;
    fn SetPropW(hwnd: isize, name: *const u16, value: isize) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, kind: u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

fn user32<T: Copy>(name: *const u8) -> Result<T, String> {
    let module = unsafe { GetModuleHandleW(wide("user32.dll").as_ptr()) };
    let address = unsafe { GetProcAddress(module, name) };
    if address.is_null() || size_of::<T>() != size_of::<*const c_void>() { return Err("a function of user32 is missing".into()); }
    Ok(unsafe { transmute_copy(&address) })
}

/// Start is Rusty Explorer's: its taskbar opens it, and knows when it was asked twice.
pub fn open_start() {
    unsafe {
        let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if bar == 0 { return; }
        // it may take the keyboard, also from an administrator's window
        let mut pid = 0;
        GetWindowThreadProcessId(bar, &mut pid);
        AllowSetForegroundWindow(pid);
        PostMessageW(bar, WM_SYSCOMMAND, SC_TASKLIST, 0);
    }
}
fn launcher(request: crate::services::LauncherRequest) -> i32 {
    use crate::services::LauncherRequest::*;
    if matches!(request, Show { .. } | Press { .. }) { open_start(); }
    0
}

unsafe extern "system" fn proc(hwnd: isize, message: u32, wp: usize, lp: isize) -> isize {
    if message == WM_SYSCOMMAND && wp & 0xfff0 == SC_TASKLIST { open_start(); return 0; }
    if message != 0 && message == STOP.load(Ordering::Relaxed) { PostQuitMessage(0); return 0; }
    DefWindowProcW(hwnd, message, wp, lp)
}

/// The name of the message that asks a running one to end (sent by Rusty Explorer before it gives way to explorer.exe).
const STOP_NAME: &str = "RustyShell.Stop";
/// The property of the shell window that says that apps can start.
const READY_NAME: &str = "RustyShell.Ready";

fn part(name: &'static str, run: impl FnOnce() -> Result<(), String> + Send + 'static) -> Result<std::thread::JoinHandle<()>, String> {
    std::thread::Builder::new().name(name.into()).spawn(move || {
        if let Err(error) = run() { eprintln!("{name}: {error}"); }
    }).map_err(|error| format!("{name}: {error}"))
}

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() { return Err("rusty-shell serve".into()); }
    if !crate::input::os_build().is_some_and(crate::known_build) { return Err("this build of Windows was not reviewed".into()); }
    if unsafe { GetShellWindow() } != 0 { return Err("another program is the shell of this session".into()); }
    let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
    if hr < 0 { return Err(format!("CoInitializeEx: {hr:#010x}")); }
    crate::broker::com_security()?; // once in a process, before anything else of COM
    let class = wide("RustyShellHost");
    let instance = unsafe { GetModuleHandleW(null()) };
    let wc = WndClass { style: 0, proc: Some(proc), class_extra: 0, window_extra: 0, instance, icon: 0, cursor: 0,
        background: 0, menu: null(), name: class.as_ptr() };
    STOP.store(unsafe { RegisterWindowMessageW(wide(STOP_NAME).as_ptr()) }, Ordering::Relaxed);
    if unsafe { RegisterClassW(&wc) } == 0 { return Err("RegisterClassW failed".into()); }
    let hwnd = unsafe { CreateWindowExW(0x80, class.as_ptr(), null(), 0x8000_0000, 0, 0, 1, 1, 0, 0, instance, null()) };
    if hwnd == 0 { return Err("CreateWindowExW failed".into()); }
    if unsafe { SetShellWindow(hwnd) } == 0 || unsafe { GetShellWindow() } != hwnd { return Err("SetShellWindow refused".into()); }
    WINDOW.store(hwnd, Ordering::Release);
    RUNNING.store(true, Ordering::Release);
    // Windows only takes the window that arranges others from the thread that got the key: the one of the windows part
    // asks for it, and goes on once apps can start
    let (got, has_key) = mpsc::channel();
    let (go, may_go) = mpsc::channel::<()>();
    let mut parts = vec![part("windows", move || {
        type Acquire = unsafe extern "system" fn(*mut u64) -> i32;
        let acquire: Acquire = user32(2509usize as *const u8)?;
        let mut key = 0;
        if unsafe { acquire(&mut key) } == 0 || key == 0 { return Err("the rights of the shell were refused".into()); }
        KEY.store(key, Ordering::Release);
        let _ = got.send(());
        if may_go.recv().is_err() { return Ok(()); }
        crate::winman::host()
    })?];
    if has_key.recv_timeout(Duration::from_secs(4)).is_err() {
        std::thread::sleep(Duration::from_millis(50)); // (its error is being written)
        return Err("no rights of the shell".into());
    }
    crate::services::set_launcher_handler(launcher);

    // the broker first: what an app asks for while it starts is answered here
    parts.push(part("broker", crate::broker::host)?);
    let (ready, is_ready) = mpsc::channel();
    parts.push(part("apps", move || {
        let result = crate::apps::host(ready);
        // without this part the process is no use: Rusty Explorer sees it end, and starts it again or Microsoft's
        if !stopping() { unsafe { PostMessageW(WINDOW.load(Ordering::Acquire), STOP.load(Ordering::Relaxed), 0, 0) }; }
        result
    })?);
    if is_ready.recv_timeout(Duration::from_secs(8)).is_err() {
        std::thread::sleep(Duration::from_millis(50)); // (its error is being written)
        return Err("the part of the apps didn't start".into());
    }
    unsafe { SetPropW(hwnd, wide(READY_NAME).as_ptr(), 1) };
    let _ = go.send(());
    parts.push(part("input", crate::input::host)?);
    eprintln!("rusty-shell {} ready", env!("CARGO_PKG_VERSION"));

    unsafe { SetTimer(hwnd, 1, 10_000, null()) };
    let bar = wide("Shell_TrayWnd");
    let mut seen = Instant::now();
    loop {
        let mut msg: Msg = unsafe { zeroed() };
        if unsafe { GetMessageW(&mut msg, 0, 0, 0) } <= 0 { break; }
        if msg.message == WM_TIMER {
            if unsafe { FindWindowW(bar.as_ptr(), null()) } != 0 { seen = Instant::now(); }
            else if seen.elapsed() > ALONE { eprintln!("no taskbar: ending"); break; }
        }
        unsafe { DispatchMessageW(&msg) };
    }
    STOPPING.store(true, Ordering::Release);
    // windows of other desktops come back, the frames of the apps are let go of
    let until = Instant::now() + Duration::from_secs(3);
    crate::winman::wake();
    crate::input::wake();
    while parts.iter().any(|part| !part.is_finished()) && Instant::now() < until { std::thread::sleep(Duration::from_millis(20)); }
    unsafe { DestroyWindow(hwnd) };
    Ok(())
}
