//! `--watch`: runs from sign-in and looks at GitHub every few hours. When something installed has an
//! update it says so once, and an icon stays near the clock until it is installed. A click opens the
//! Updates page of Rusty Explorer's Control Panel, or this program's window without Rusty Explorer.
//! With automatic updates on it has the service install them (`service.rs`) and tells afterwards.
//! It doesn't run when there is nothing for it to do (`wanted`).

use crate::ffi::*;
use crate::{index, note, ops, service, state, update};
use std::cell::{Cell, RefCell};
use std::os::windows::process::CommandExt;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};

const CLASS: &str = "RustifyMyWindowsUpdates";
const WM_TRAY: u32 = WM_APP + 1;
/// The look at GitHub ended.
const WM_CHECKED: u32 = WM_APP + 2;
/// An automatic update ended: a boxed list of what is new, empty when it failed.
const WM_INSTALLED: u32 = WM_APP + 3;
/// The settings changed.
const WM_SETTINGS: u32 = WM_APP + 4;
/// Seconds between two looks, and after one that failed.
const EVERY: u64 = 6 * 3600;
const AGAIN: u64 = 30 * 60;

/// "TaskbarCreated": the taskbar started again and forgot the icon.
static TASKBAR: AtomicU32 = AtomicU32::new(0);
/// Unix time of the next look; `u64::MAX` while one runs.
static NEXT: AtomicU64 = AtomicU64::new(0);
/// The icon was hidden until the next sign-in.
static HIDDEN: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// The service is updating.
    static INSTALLING: Cell<bool> = const { Cell::new(false) };
    /// What was installed and not told yet.
    static NEWS: RefCell<Option<String>> = const { RefCell::new(None) };
    static WINDOW: Cell<HWND> = const { Cell::new(0) };
    /// An update was installed, maybe of this program too.
    static UPDATED: Cell<bool> = const { Cell::new(false) };
    /// It was: the new one takes over.
    static AGAIN_NEW: Cell<bool> = const { Cell::new(false) };
}

/// Looking is on, and something is done with what is found.
fn wanted() -> bool {
    update::setting("check") && (update::setting("notify") || service::on())
}

/// Also run after a setting changed: tells the one that runs, or ends it.
pub fn run() {
    let class = wz(CLASS);
    unsafe {
        let there = FindWindowW(class.as_ptr(), std::ptr::null());
        if there != 0 || !wanted() {
            if there != 0 {
                PostMessageW(there, WM_SETTINGS, 0, 0);
            }
            return;
        }
        let inst = GetModuleHandleW(std::ptr::null());
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: proc_,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);
        TASKBAR.store(RegisterWindowMessageW(wz("TaskbarCreated").as_ptr()), SeqCst);
        // a top-level window, never shown: others don't get TaskbarCreated. WS_EX_TOOLWINDOW, WS_POPUP
        let hwnd = CreateWindowExW(0x80, class.as_ptr(), wz(state::PRODUCT).as_ptr(), 0x8000_0000, 0, 0, 0, 0, 0, 0, inst, std::ptr::null_mut());
        if hwnd == 0 {
            return;
        }
        WINDOW.set(hwnd);
        // the network and the taskbar need a moment after sign-in
        NEXT.store((index::checked() + EVERY).max(state::unix_now() + 20), SeqCst);
        SetTimer(hwnd, 1, 30_000, std::ptr::null());
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, 0, 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    if AGAIN_NEW.get() {
        start();
    }
}

/// End the one that runs, so that its file can be replaced.
pub fn stop() {
    unsafe {
        let h = FindWindowW(wz(CLASS).as_ptr(), std::ptr::null());
        if h == 0 {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        let p = OpenProcess(0x0010_0000 /*SYNCHRONIZE*/, 0, pid);
        PostMessageW(h, WM_CLOSE, 0, 0);
        if p != 0 {
            WaitForSingleObject(p, 3000);
            CloseHandle(p);
        }
    }
}

/// Start the installed one. From an elevated process it would be elevated too: it starts at the next
/// sign-in then.
pub fn start() {
    if !is_elevated() && std::path::Path::new(&state::installer_copy()).is_file() {
        let _ = std::process::Command::new(state::installer_copy()).arg("--watch").spawn();
    }
}

fn look(hwnd: HWND) {
    NEXT.store(u64::MAX, SeqCst);
    std::thread::spawn(move || {
        let ok = update::check().is_ok();
        NEXT.store(state::unix_now() + if ok { EVERY } else { AGAIN }, SeqCst);
        unsafe { PostMessageW(hwnd, WM_CHECKED, 0, 0) };
    });
}

/// Have the service install what there is, and set it up for this user.
fn install(hwnd: HWND, found: Vec<update::Update>) {
    INSTALLING.set(true);
    let rp = update::setting("restore_point");
    std::thread::spawn(move || {
        // (why it failed is on the Updates page)
        let _ = service::update_now(rp);
        let st = state::State::load();
        let new: Vec<&update::Update> = found.iter().filter(|u| update::installed(&u.id, &st).is_some_and(|v| update::compare(&v, &u.to).is_ge())).collect();
        let install = new.iter().filter_map(|u| crate::catalog::find(&u.id)).map(|a| a.id).collect();
        ops::user_after(&ops::Plan { install, ..Default::default() }, &mut |_| {});
        let text = Box::into_raw(Box::new(list(&new)));
        unsafe { PostMessageW(hwnd, WM_INSTALLED, 0, text as isize) };
    });
}
fn list(of: &[&update::Update]) -> String {
    let mut s = of.iter().take(4).map(|u| format!("{} {}", u.name, u.to)).collect::<Vec<_>>().join("\n");
    if of.len() > 4 {
        s += &tf!("\nand {0} more", of.len() - 4);
    }
    s
}

/// The small button of the notification.
fn never() {
    update::set_setting("notify", false);
    unsafe { PostMessageW(WINDOW.get(), WM_SETTINGS, 0, 0) };
}

/// Whatever is due: end, look, or show.
fn step(hwnd: HWND) {
    let gone = !std::path::Path::new(&state::installer_copy()).is_file();
    if gone || (!wanted() && !INSTALLING.get()) {
        note::close();
        unsafe { DestroyWindow(hwnd) };
        return;
    }
    if UPDATED.get() && !INSTALLING.get() && !note::is_open() && NEWS.with(|n| n.borrow().is_none()) && state::newer_installer_installed().is_some() {
        AGAIN_NEW.set(true);
        unsafe { DestroyWindow(hwnd) };
        return;
    }
    if state::unix_now() >= NEXT.load(SeqCst) && !INSTALLING.get() {
        look(hwnd);
    }
    show(hwnd);
}

fn open_updates() {
    let explorer = crate::catalog::find("rusty-explorer").map(state::app_exe).filter(|e| std::path::Path::new(e).is_file());
    let _ = match explorer {
        Some(e) => std::process::Command::new(e).args(["--control-panel", "updates"]).creation_flags(0x0800_0000).spawn(),
        None => std::process::Command::new(state::installer_copy()).spawn(),
    };
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uCallbackMessage = WM_TRAY;
    d
}
fn put(to: &mut [u16], s: &str) {
    let n = to.len() - 1;
    for (t, c) in to[..n].iter_mut().zip(s.encode_utf16()) {
        *t = c;
    }
}

/// The icon and the notification, for what there is to update now.
fn show(hwnd: HWND) {
    thread_local!(static ADDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    let tell = update::setting("notify");
    if !tell {
        NEWS.with(|n| n.borrow_mut().take());
    } else if !note::is_open() && !note::quiet() {
        if let Some(text) = NEWS.with(|n| n.borrow_mut().take()) {
            note::show(tr!("Updates were installed"), &tf!("{0}\n\nWhat is open now changes to the new version when it is opened again, or restart it from the updates.", text), open_updates, never);
        }
    }
    let found = if tell && HIDDEN.load(SeqCst) == 0 && !INSTALLING.get() { update::pending() } else { vec![] };
    let mut d = data(hwnd);
    if found.is_empty() {
        if ADDED.replace(false) {
            unsafe { Shell_NotifyIconW(2 /*NIM_DELETE*/, &d) };
        }
        return;
    }
    let title = if found.len() == 1 { tr!("An update is available").to_string() } else { tf!("{0} updates are available", found.len()) };
    d.uFlags = 1 | 2 | 4 | 0x80; // message, icon, tip, shown by the taskbar
    d.hIcon = unsafe { LoadIconW(GetModuleHandleW(std::ptr::null()), 1) };
    put(&mut d.szTip, &tf!("Rustify My Windows\n{0}", title));
    unsafe {
        if !ADDED.get() || Shell_NotifyIconW(1 /*NIM_MODIFY*/, &d) == 0 {
            // (no taskbar yet: tried again with the next tick)
            if Shell_NotifyIconW(0 /*NIM_ADD*/, &d) == 0 {
                ADDED.set(false);
                return;
            }
            ADDED.set(true);
            d.uVersion = 4;
            Shell_NotifyIconW(4 /*NIM_SETVERSION*/, &d);
        }
    }
    // the notification comes once for each set of updates
    let key = found.iter().map(|u| format!("{} {}", u.id, u.to)).collect::<Vec<_>>().join(",");
    let file = format!(r"{}\told.txt", index::data_dir());
    if note::is_open() || std::fs::read_to_string(&file).is_ok_and(|t| t == key) || note::quiet() {
        return;
    }
    note::show(&title, &list(&found.iter().collect::<Vec<_>>()), open_updates, never);
    let _ = std::fs::write(&file, key);
}

fn menu(hwnd: HWND) {
    unsafe {
        let mut p: POINT = std::mem::zeroed();
        GetCursorPos(&mut p);
        let m = CreatePopupMenu();
        for (id, label) in [(1, tr!("See the updates")), (2, tr!("Check again")), (3, tr!("Hide until the next sign-in"))] {
            AppendMenuW(m, 0, id, wz(label).as_ptr());
        }
        // or the menu wouldn't close with a click elsewhere
        SetForegroundWindow(hwnd);
        let c = TrackPopupMenu(m, 0x100 | 2 /*TPM_RETURNCMD | TPM_RIGHTBUTTON*/, p.x, p.y, 0, hwnd, std::ptr::null());
        DestroyMenu(m);
        match c {
            1 => open_updates(),
            2 if NEXT.load(SeqCst) != u64::MAX => look(hwnd),
            3 => {
                HIDDEN.store(1, SeqCst);
                show(hwnd);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => match lp as u32 & 0xFFFF {
            // NIN_SELECT, NIN_KEYSELECT
            0x400 | 0x401 => open_updates(),
            0x7B /*WM_CONTEXTMENU*/ => menu(hwnd),
            _ => {}
        },
        0x113 /*WM_TIMER*/ => step(hwnd),
        WM_SETTINGS => {
            // automatic updates may have been turned on
            if service::on() && NEXT.load(SeqCst) != u64::MAX {
                NEXT.store(0, SeqCst);
            }
            step(hwnd);
        }
        WM_CHECKED => {
            // (turned off while it looked)
            if wanted() && service::on() && !INSTALLING.get() {
                let found = update::pending();
                if !found.is_empty() {
                    install(hwnd, found);
                }
            }
            step(hwnd);
        }
        WM_INSTALLED => {
            let text = *Box::from_raw(lp as *mut String);
            INSTALLING.set(false);
            UPDATED.set(true);
            if !text.is_empty() {
                NEWS.with(|n| *n.borrow_mut() = Some(text));
            }
            step(hwnd);
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
        }
        WM_DESTROY => {
            let d = data(hwnd);
            Shell_NotifyIconW(2, &d);
            PostQuitMessage(0);
        }
        _ if msg >= 0xC000 && msg == TASKBAR.load(SeqCst) => {
            // NIM_MODIFY fails now, so it is added again
            show(hwnd);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
