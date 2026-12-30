//! The button of the Control Panel (`configure` in plugin.ini): a menu that adds, changes and removes the widgets, for
//! who doesn't want the icon on the taskbar. The button may be in another process, whose copy of the plugin has no
//! widgets: it only tells the copy of the taskbar, which shows the menu.
#![allow(non_snake_case)]
use crate::json::Json;
use crate::panel::Opt;
use crate::reg::wz;
use std::ffi::c_void;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

#[repr(C)]
struct POINT {
    x: i32,
    y: i32,
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateEventW(security: *const c_void, manual: i32, on: i32, name: *const u16) -> isize;
    fn OpenEventW(access: u32, inherit: i32, name: *const u16) -> isize;
    fn SetEvent(h: isize) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn WaitForSingleObject(h: isize, ms: u32) -> u32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn AllowSetForegroundWindow(process: u32) -> i32;
    fn SetForegroundWindow(h: isize) -> i32;
    fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, inst: isize, data: *const c_void) -> isize;
    fn DestroyWindow(h: isize) -> i32;
    fn CreatePopupMenu() -> isize;
    fn AppendMenuW(m: isize, flags: u32, id: usize, text: *const u16) -> i32;
    fn DestroyMenu(m: isize) -> i32;
    fn TrackPopupMenuEx(m: isize, flags: u32, x: i32, y: i32, h: isize, area: *const c_void) -> i32;
    fn GetCursorPos(p: *mut POINT) -> i32;
}
const EVENT_MODIFY_STATE: u32 = 2;
const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const MF_CHECKED: u32 = 8;
const MF_POPUP: u32 = 0x10;
const MF_SEPARATOR: u32 = 0x800;
const TPM_RIGHTBUTTON: u32 = 2;
const TPM_NONOTIFY: u32 = 0x80;
const TPM_RETURNCMD: u32 = 0x100;

const EVENT: &str = "Local\\RustyWidgets.Configure";

/// `asked`: the button was clicked; false when nobody is there any more.
pub fn listen(asked: impl Fn() -> bool + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let h = CreateEventW(null(), 0, 0, wz(EVENT).as_ptr());
        while h != 0 && WaitForSingleObject(h, u32::MAX) == 0 && asked() {}
    });
}
/// Ask the copy of the taskbar for the menu. False: there is none.
pub fn ask() -> bool {
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, wz(EVENT).as_ptr());
        if h == 0 {
            return false;
        }
        AllowSetForegroundWindow(u32::MAX);
        let ok = SetEvent(h) != 0;
        CloseHandle(h);
        ok
    }
}

pub struct Entry {
    /// Its id; empty: of none.
    pub widget: String,
    pub option: Opt,
}
/// `chosen` gets the widget and the id of the option.
type Chosen = Vec<(String, String)>;

/// At the cursor, on a thread of its own: a menu waits for the answer.
pub fn show(entries: Vec<Entry>, chosen: impl FnOnce(String, String) + Send + 'static) {
    static OPEN: AtomicBool = AtomicBool::new(false);
    if OPEN.swap(true, SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        let answer = unsafe { track(&entries) };
        OPEN.store(false, SeqCst);
        if let Some((widget, option)) = answer {
            chosen(widget, option);
        }
    });
}
unsafe fn track(entries: &[Entry]) -> Option<(String, String)> {
    // a menu needs a window in the front, or a click somewhere else doesn't close it
    let h = CreateWindowExW(WS_EX_TOOLWINDOW, wz("STATIC").as_ptr(), wz("").as_ptr(), WS_POPUP, 0, 0, 0, 0, 0, 0, 0, null());
    if h == 0 {
        return None;
    }
    let menu = CreatePopupMenu();
    let mut ids = vec![];
    for e in entries {
        append(menu, &e.option.0, &e.widget, &mut ids);
    }
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    SetForegroundWindow(h);
    let n = TrackPopupMenuEx(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, h, null());
    // (its submenus too)
    DestroyMenu(menu);
    DestroyWindow(h);
    usize::try_from(n - 1).ok().filter(|n| *n < ids.len()).map(|n| ids.swap_remove(n))
}
/// The number of an entry is its place in `ids`, from 1.
unsafe fn append(menu: isize, o: &Json, widget: &str, ids: &mut Chosen) {
    let label = o.str("label").unwrap_or("");
    let text = wz(&label.replace('&', "&&"));
    if o.get("items").is_some() {
        let sub = CreatePopupMenu();
        for i in o.at("items").arr() {
            append(sub, i, widget, ids);
        }
        AppendMenuW(menu, MF_POPUP, sub as usize, text.as_ptr());
    } else if label.is_empty() {
        AppendMenuW(menu, MF_SEPARATOR, 0, null());
    } else {
        ids.push((widget.to_string(), o.str("id").unwrap_or("").to_string()));
        AppendMenuW(menu, if o.bool("on") { MF_CHECKED } else { 0 }, ids.len(), text.as_ptr());
    }
}
