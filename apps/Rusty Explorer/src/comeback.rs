//! Windows that come back: folders, the Control Panel and the Calendar after Rusty Explorer
//! restarts (an update, its language), and folders at the next sign-in when `restore_windows`
//! is on (Folder Options).
//!
//! Each window writes itself down, a file in `windows\` next to the settings, when it is asked to
//! (`WM_REMEMBER`) or Windows says that the session ends: windows the user closed, and those of a
//! shell that crashed, never leave one. The next shell takes the files, or drops them.
use crate::sys::*;
use crate::util::*;
use crate::{app, config, gfx};
use core::ffi::c_void;
use std::time::{Duration, Instant};

/// Rusty Explorer is about to restart: write yourself down (wParam: how many windows are above).
pub const WM_REMEMBER: u32 = WM_APP + 906;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WINDOWPLACEMENT {
    length: u32,
    flags: u32,
    show_cmd: u32,
    min: POINT,
    max: POINT,
    normal: RECT,
}
const WPF_RESTORETOMAXIMIZED: u32 = 2;
#[link(name = "user32")]
extern "system" {
    fn SetWindowPlacement(h: HWND, p: *const WINDOWPLACEMENT) -> BOOL;
}

/// Where a window was.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub at: RECT,
    pub max: bool,
    pub min: bool,
    /// How many of ours were above it.
    pub depth: usize,
}
impl Frame {
    fn of(hwnd: HWND, depth: usize) -> Frame {
        let mut w = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe { GetWindowPlacement(hwnd, &mut w as *mut WINDOWPLACEMENT as *mut c_void) };
        let min = w.show_cmd == SW_SHOWMINIMIZED as u32;
        Frame { at: w.normal, max: w.show_cmd == SW_MAXIMIZE as u32 || (min && w.flags & WPF_RESTORETOMAXIMIZED != 0), min, depth }
    }
    pub fn parse(text: &str) -> Frame {
        let mut f = Frame::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "at" => {
                    let n: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if let [l, t, r, b] = n[..] {
                        f.at = gfx::rc(l, t, r, b);
                    }
                }
                "max" => f.max = v == "1",
                "min" => f.min = v == "1",
                "depth" => f.depth = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        f
    }
    pub fn text(&self) -> String {
        let a = &self.at;
        format!("at={},{},{},{}\nmax={}\nmin={}\ndepth={}\n", a.left, a.top, a.right, a.bottom, self.max as u8, self.min as u8, self.depth)
    }
    /// Show the window where it was, without taking the focus.
    pub fn show(&self, hwnd: HWND) {
        let cmd = if self.min {
            SW_SHOWMINNOACTIVE
        } else if self.max {
            SW_MAXIMIZE
        } else {
            SW_SHOWNOACTIVATE
        };
        let a = &self.at;
        if a.right - a.left < 100 || a.bottom - a.top < 100 {
            unsafe { ShowWindow(hwnd, cmd) };
            return;
        }
        let none = POINT { x: -1, y: -1 };
        let flags = if self.min && self.max { WPF_RESTORETOMAXIMIZED } else { 0 };
        // (Windows brings it into view when its display is gone)
        let w = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, flags, show_cmd: cmd as u32, min: none, max: none, normal: self.at };
        unsafe { SetWindowPlacement(hwnd, &w) };
    }
}

fn folder() -> String {
    join_path(&config::config_dir(), "windows")
}
fn file_of(hwnd: HWND) -> String {
    join_path(&folder(), &format!("{}-{:x}.txt", std::process::id(), hwnd))
}
/// Write a window down, here and now: the process is about to end. `what`: lines that say what it shows.
pub fn write(hwnd: HWND, depth: usize, what: &str) -> bool {
    let _ = std::fs::create_dir_all(folder());
    std::fs::write(file_of(hwnd), Frame::of(hwnd, depth).text() + what).is_ok()
}
/// The session goes on after all.
pub fn forget(hwnd: HWND) {
    let _ = std::fs::remove_file(file_of(hwnd));
}

/// Before Rusty Explorer restarts: every window writes itself down. One that doesn't answer is
/// left out, and all of them together get two seconds.
pub fn remember_all() {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        (*(l as *mut Vec<HWND>)).push(h);
        1
    }
    if app::test_mode() {
        return;
    }
    for e in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let _ = std::fs::remove_file(e.path());
    }
    // from front to back
    let mut all: Vec<HWND> = vec![];
    unsafe { EnumWindows(each, &mut all as *mut Vec<HWND> as isize) };
    let ours = app::windows();
    let list = all.into_iter().filter(|h| ours.contains(h) && [crate::fm::CLASS, crate::cpanel::CLASS, crate::calwin::CLASS].contains(&class_name(*h).as_str()));
    let t0 = Instant::now();
    for (depth, h) in list.enumerate() {
        if t0.elapsed() > Duration::from_millis(1500) {
            warn!("restart: some windows took too long and won't come back");
            break;
        }
        let mut r = 0usize;
        unsafe { SendMessageTimeoutW(h, WM_REMEMBER, depth, 0, SMTO_ABORTIFHUNG, 500, &mut r) };
    }
}

/// How the shell was started.
#[derive(Clone, Copy, PartialEq)]
pub enum Start {
    SignIn,
    /// It took the place of another one.
    Restart,
    Other,
}
/// The shell has started: open the windows that come back, and drop what was written. Reads the disk.
pub fn restore(start: Start) {
    let mut v: Vec<(Frame, String)> = vec![];
    for e in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let path = e.path();
        let on = match start {
            Start::SignIn => config::get().restore_windows,
            // (not those of a session that ended long ago)
            Start::Restart => e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |d| d < Duration::from_secs(120))),
            Start::Other => false,
        };
        if on && v.len() < 40 {
            v.extend(std::fs::read_to_string(&path).ok().map(|t| (Frame::parse(&t), t)));
        }
        let _ = std::fs::remove_file(&path);
    }
    // the one in front comes last
    v.sort_by_key(|x| std::cmp::Reverse(x.0.depth));
    for (i, (frame, text)) in v.into_iter().enumerate() {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(120));
        }
        let is = |k: &str| text.lines().find_map(|l| l.strip_prefix(k));
        if let Some(page) = is("page=") {
            crate::cpanel::come_back(page, frame);
        } else if is("calendar=").is_some() {
            crate::calwin::come_back(frame);
        } else {
            crate::fm::come_back(&text, frame);
        }
    }
}
