//! Folder windows that come back at the next sign-in (Folder Options, `restore_windows`).
//!
//! Each window writes itself down, a file in `windows\` next to the settings, only when Windows
//! says that the session ends: windows the user closed, and those of a shell that crashed, never
//! leave one. The shell takes the files when it starts at a sign-in, and drops them at any other
//! start.
use super::*;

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

/// A window of the last session.
#[derive(Debug, PartialEq)]
pub(super) struct Place {
    tabs: Vec<Loc>,
    cur: usize,
    at: RECT,
    max: bool,
}

fn folder() -> String {
    join_path(&config::config_dir(), "windows")
}

impl Place {
    fn parse(text: &str) -> Option<Place> {
        let mut p = Place { tabs: vec![], cur: 0, at: RECT::default(), max: false };
        for l in text.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            match k {
                "at" => {
                    let n: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if let [l, t, r, b] = n[..] {
                        p.at = gfx::rc(l, t, r, b);
                    }
                }
                "max" => p.max = v == "1",
                "cur" => p.cur = v.parse().unwrap_or(0),
                "tab" => p.tabs.extend(Loc::parse(v)),
                _ => {}
            }
        }
        p.cur = p.cur.min(p.tabs.len().saturating_sub(1));
        (!p.tabs.is_empty()).then_some(p)
    }
    fn text(&self) -> String {
        let a = &self.at;
        let mut s = format!("at={},{},{},{}\nmax={}\ncur={}\n", a.left, a.top, a.right, a.bottom, self.max as u8, self.cur);
        for t in &self.tabs {
            s += &format!("tab={}\n", t.key());
        }
        s
    }
    /// Show the window where it was, without taking the focus.
    pub(super) fn show(&self, hwnd: HWND) {
        let cmd = if self.max { SW_MAXIMIZE } else { SW_SHOWNOACTIVATE };
        let a = &self.at;
        if a.right - a.left < 100 || a.bottom - a.top < 100 {
            unsafe { ShowWindow(hwnd, cmd) };
            return;
        }
        let none = POINT { x: -1, y: -1 };
        // (Windows brings it into view when its display is gone)
        let w = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, flags: 0, show_cmd: cmd as u32, min: none, max: none, normal: self.at };
        unsafe { SetWindowPlacement(hwnd, &w) };
    }
}

impl Explorer {
    /// The tabs of a window that comes back.
    pub(super) fn put_tabs(&mut self, p: &Place) {
        self.tabs = p.tabs.iter().enumerate().map(|(i, l)| Tab::new(i + 1, l.clone())).collect();
        self.next_tab = self.tabs.len() + 1;
        self.cur = p.cur;
        self.opt.restored = true;
    }
    fn saved_as(&self) -> String {
        join_path(&folder(), &format!("{}-{:x}.txt", std::process::id(), self.hwnd))
    }
    /// The session ends with this window open.
    pub(super) fn remember_window(&mut self) {
        if self.pick.is_some() || !self.cfg.restore_windows {
            return;
        }
        let mut w = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe { GetWindowPlacement(self.hwnd, &mut w as *mut WINDOWPLACEMENT as *mut core::ffi::c_void) };
        let tabs = self.tabs.iter().map(|t| if let Loc::Search(b, _) = &t.loc { (**b).clone() } else { t.loc.clone() }).collect();
        let max = w.show_cmd == SW_MAXIMIZE as u32 || (w.show_cmd == SW_SHOWMINIMIZED as u32 && w.flags & WPF_RESTORETOMAXIMIZED != 0);
        let p = Place { tabs, cur: self.cur, at: w.normal, max };
        let _ = std::fs::create_dir_all(folder());
        // here and now: the process is about to be ended
        self.opt.saved = std::fs::write(self.saved_as(), p.text()).is_ok();
    }
    /// The sign-out was cancelled after all, and now the user closes the window.
    pub(super) fn forget_window(&mut self) {
        if std::mem::take(&mut self.opt.saved) {
            let _ = std::fs::remove_file(self.saved_as());
        }
    }
}

/// The shell has started. After a sign-in, the folder windows open when the last session ended
/// come back. Reads the disk.
pub fn restore_windows(signed_in: bool) {
    let on = signed_in && config::get().restore_windows;
    let mut v = vec![];
    for e in std::fs::read_dir(folder()).into_iter().flatten().flatten() {
        let path = e.path();
        if on && v.len() < 40 {
            v.extend(std::fs::read_to_string(&path).ok().and_then(|t| Place::parse(&t)));
        }
        let _ = std::fs::remove_file(&path);
    }
    for p in v {
        let loc = p.tabs[p.cur].clone();
        start_window(loc, None, Some(p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_and_back() {
        let p = Place { tabs: vec![Loc::Local("C:\\Users".into()), Loc::ThisPc], cur: 1, at: gfx::rc(-10, 20, 900, 700), max: true };
        assert_eq!(Place::parse(&p.text()), Some(p));
        assert_eq!(Place::parse("at=1,2,3,4\n"), None);
    }
}
