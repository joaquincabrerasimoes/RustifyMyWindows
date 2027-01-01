//! The window while the installer comes from GitHub, and what to do when it doesn't.

use crate::gui::*;
use std::path::{Path, PathBuf};

const WM_GOT: u32 = WM_APP + 1;
const TICK: usize = 1;
const PAGE: &str = "https://github.com/joaquincabrerasimoes/RustifyMyWindows/releases/latest";

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn AllowSetForegroundWindow(pid: u32) -> i32;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn ShellExecuteW(h: HWND, verb: PCWSTR, file: PCWSTR, args: PCWSTR, dir: PCWSTR, show: i32) -> isize;
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Again,
    /// The installer that is already on this PC.
    Installed,
    /// The page with the one that has everything inside.
    Page,
}

struct Ui {
    look: Look,
    hwnd: HWND,
    /// None: it is coming.
    failed: Option<String>,
    installed: Option<PathBuf>,
    /// Of the bar that moves, in steps of the timer.
    step: i32,
    hits: Vec<(RECT, Hit)>,
    hover: Option<Hit>,
    down: Option<Hit>,
}

impl Ui {
    fn start(&mut self) {
        self.failed = None;
        self.hover = None;
        let hwnd = self.hwnd;
        unsafe { SetTimer(hwnd, TICK, 30, std::ptr::null()) };
        std::thread::spawn(move || {
            let r = Box::into_raw(Box::new(crate::get::newest()));
            unsafe { PostMessageW(hwnd, WM_GOT, 0, r as isize) };
        });
        redraw(hwnd);
    }
    /// Its window takes the place of this one.
    fn open(&mut self, exe: &Path) {
        match std::process::Command::new(exe).spawn() {
            Ok(p) => unsafe {
                AllowSetForegroundWindow(p.id());
                DestroyWindow(self.hwnd);
            },
            Err(e) => self.fail(tf!("Could not start the installer: {0}", e)),
        }
    }
    fn fail(&mut self, why: String) {
        unsafe { KillTimer(self.hwnd, TICK) };
        self.installed = crate::get::installed();
        self.failed = Some(why);
        redraw(self.hwnd);
    }
    fn click(&mut self, h: Hit) {
        match h {
            Hit::Again => self.start(),
            Hit::Installed => {
                if let Some(p) = self.installed.clone() {
                    self.open(&p);
                }
            }
            Hit::Page => unsafe {
                ShellExecuteW(self.hwnd, wz("open").as_ptr(), wz(PAGE).as_ptr(), std::ptr::null(), std::ptr::null(), 1);
            },
        }
    }
}

impl App for Ui {
    fn look(&mut self) -> &mut Look {
        &mut self.look
    }
    fn min_size(&self) -> (i32, i32) {
        (520, 270)
    }
    fn created(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        self.start();
    }

    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        let t = self.look.t;
        let s = |v: i32| v * self.look.dpi / 96;
        fill(dc, &RECT::new(0, 0, w, h), t.bg);
        self.hits.clear();
        let (left, right) = (s(28), w - s(28));
        text(dc, &RECT::new(left, s(22), right, s(60)), "Rustify My Windows", self.look.font(26, 600), t.text, DT_SINGLELINE | DT_VCENTER);
        let Some(why) = &self.failed else {
            text(dc, &RECT::new(left, s(72), right, s(112)), tr!("Getting the newest installer from GitHub…"), self.look.font(14, 400), t.muted, DT_WORDBREAK);
            // a part that goes from one side to the other
            let (top, high) = (s(122), s(4));
            round_rect(dc, &RECT::new(left, top, right, top + high), high, t.press);
            let (all, part) = (right - left, (right - left) / 4);
            let x = left - part + (all + part) * (self.step % 60) / 60;
            round_rect(dc, &RECT::new(x.max(left), top, (x + part).clamp(left, right), top + high), high, t.accent);
            return;
        };
        let bottom = h - s(24);
        text(dc, &RECT::new(left, s(66), right, s(88)), tr!("It couldn't be downloaded. Is this PC connected to the internet?"), self.look.font(14, 400), t.text, DT_SINGLELINE | DT_END_ELLIPSIS);
        text(dc, &RECT::new(left, s(92), right, bottom - s(70)), why, self.look.font(12, 400), t.muted, DT_WORDBREAK);

        // the page is a link, the others are buttons
        let link = self.look.font(13, 400);
        let label = tr!("Download the one with everything inside");
        let r = RECT::new(left, bottom - s(64), left + text_width(dc, label, link), bottom - s(44));
        text(dc, &r, label, link, if self.hover == Some(Hit::Page) { t.accent_hover } else { t.accent }, DT_SINGLELINE | DT_VCENTER);
        self.hits.push((r, Hit::Page));
        let mut x = right;
        for (label, hit, main) in [(tr!("Try again"), Hit::Again, true), (tr!("Open the installed one"), Hit::Installed, false)] {
            if hit == Hit::Installed && self.installed.is_none() {
                continue;
            }
            let r = RECT::new(x - text_width(dc, label, link) - s(36), bottom - s(34), x, bottom);
            let hot = self.hover == Some(hit);
            let back = match (main, hot) {
                (true, true) => t.accent_hover,
                (true, false) => t.accent,
                (false, true) => t.hover,
                (false, false) => t.card,
            };
            round_rect(dc, &r, s(6), back);
            text(dc, &r, label, link, if main { t.on_accent } else { t.text }, CENTER);
            self.hits.push((r, hit));
            x = r.left - s(8);
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let at = |ui: &Ui| {
            let (x, y) = mouse(lp);
            ui.hits.iter().find(|h| h.0.contains(x, y)).map(|h| h.1)
        };
        match msg {
            WM_GOT => {
                let r = unsafe { Box::from_raw(lp as *mut Result<PathBuf, String>) };
                match *r {
                    Ok(exe) => self.open(&exe),
                    Err(e) => self.fail(e),
                }
            }
            WM_TIMER => {
                self.step += 1;
                redraw(hwnd);
            }
            WM_MOUSEMOVE => {
                let h = at(self);
                if h != self.hover {
                    self.hover = h;
                    redraw(hwnd);
                }
                track_leave(hwnd);
            }
            WM_MOUSELEAVE => {
                self.hover = None;
                redraw(hwnd);
            }
            WM_LBUTTONDOWN => {
                self.down = at(self);
                capture_mouse(hwnd, true);
            }
            WM_LBUTTONUP => {
                let down = self.down.take();
                capture_mouse(hwnd, false);
                if let Some(h) = at(self).filter(|h| Some(*h) == down) {
                    self.click(h);
                }
            }
            // Enter, Esc
            WM_KEYDOWN if wp == 0x0D && self.failed.is_some() => self.click(Hit::Again),
            WM_KEYDOWN if wp == 0x1B => unsafe {
                DestroyWindow(hwnd);
            },
            _ => return None,
        }
        Some(0)
    }
}

pub fn run() {
    let ui = Ui { look: Look::new(), hwnd: 0, failed: None, installed: None, step: 0, hits: vec![], hover: None, down: None };
    crate::gui::run("RustifyMyWindowsOnline", "Rustify My Windows", 560, 290, ui);
}
