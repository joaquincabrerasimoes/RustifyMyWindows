//! The notification of updates: a small window of ours above the clock, as one of Windows can't have
//! buttons without an app identity. It never takes the focus, and goes away by itself.

use crate::ffi::*;
use crate::ui::{fill, measure, measure_wrapped, round_rect, system_dark, text, Fonts, Theme, DARK, LIGHT};
use std::cell::RefCell;

const CLASS: &str = "RustifyMyWindowsNote";
/// Seconds it stays, counted while the mouse isn't on it.
const STAYS: u32 = 20;

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Open,
    Dismiss,
    Never,
}

struct Note {
    title: String,
    body: String,
    open: fn(),
    never: fn(),
    dpi: i32,
    dark: bool,
    fonts: Fonts,
    hover: Option<Hit>,
    inside: bool,
    left: u32,
    hits: Vec<(RECT, Hit)>,
}
thread_local!(static NOTE: RefCell<Option<(HWND, Note)>> = const { RefCell::new(None) });

pub fn is_open() -> bool {
    NOTE.with(|n| n.borrow().is_some())
}

/// Not now: a game or a presentation has the screen, or do not disturb is on in Rusty Explorer.
pub fn quiet() -> bool {
    let mut s = 0;
    if unsafe { SHQueryUserNotificationState(&mut s) } == 0 && matches!(s, 3 | 4) {
        return true;
    }
    let ini = format!(r"{}\RustyExplorer\config.ini", std::env::var("APPDATA").unwrap_or_default());
    crate::ops::rusty_shell_running() && std::fs::read_to_string(ini).unwrap_or_default().lines().any(|l| l.split_once('=').is_some_and(|(k, v)| k.trim() == "dnd" && v.trim() == "1"))
}

/// `open`: the main button; `never`: the small one that turns these off.
pub fn show(title: &str, body: &str, open: fn(), never: fn()) {
    close();
    unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wz(CLASS);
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
            lpszClassName: cls.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc); // (fails the second time: it is there)
        let mut area = RECT::default();
        SystemParametersInfoW(0x30 /*SPI_GETWORKAREA*/, 0, &mut area as *mut RECT as *mut _, 0);
        // WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP. Made in its corner, so that it has
        // the DPI of its display
        let hwnd = CreateWindowExW(0x0800_0088, cls.as_ptr(), wz(title).as_ptr(), 0x8000_0000, area.right - 8, area.bottom - 8, 1, 1, 0, 0, inst, std::ptr::null_mut());
        if hwnd == 0 {
            return;
        }
        let dpi = GetDpiForWindow(hwnd).max(96);
        let note = Note { title: title.into(), body: body.into(), open, never, dpi: dpi as i32, dark: system_dark(), fonts: Fonts::new(dpi), hover: None, inside: false, left: STAYS, hits: vec![] };
        let s = |v: i32| v * dpi as i32 / 96;
        let w = s(364);
        let dc = CreateCompatibleDC(0);
        let h = s(48) + measure_wrapped(dc, body, note.fonts.body, w - s(32)) + s(92);
        DeleteDC(dc);
        NOTE.with(|n| *n.borrow_mut() = Some((hwnd, note)));
        let round = 2u32;
        DwmSetWindowAttribute(hwnd, 33 /*DWMWA_WINDOW_CORNER_PREFERENCE*/, &round as *const u32 as *const _, 4);
        SetWindowPos(hwnd, -1, area.right - w - s(12), area.bottom - h - s(12), w, h, SWP_NOACTIVATE);
        SetTimer(hwnd, 1, 1000, std::ptr::null());
        ShowWindow(hwnd, 4 /*SW_SHOWNOACTIVATE*/);
    }
}

pub fn close() {
    // taken out first: Windows calls back while the window is destroyed
    if let Some((h, n)) = NOTE.with(|n| n.borrow_mut().take()) {
        n.fonts.delete();
        unsafe { DestroyWindow(h) };
    }
}

impl Note {
    fn paint(&mut self, dc: HDC, w: i32, h: i32) {
        let t: &Theme = if self.dark { &DARK } else { &LIGHT };
        let dpi = self.dpi;
        let s = |v: i32| v * dpi / 96;
        self.hits.clear();
        fill(dc, &RECT::new(0, 0, w, h), t.border);
        fill(dc, &RECT::new(1, 1, w - 1, h - 1), t.card);
        let i = s(20);
        unsafe { DrawIconEx(dc, s(16), s(15), LoadIconW(GetModuleHandleW(std::ptr::null()), 1), i, i, 0, 0, 3) };
        text(dc, &RECT::new(s(46), s(12), w - s(16), s(38)), &self.title, self.fonts.head, t.text, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
        text(dc, &RECT::new(s(16), s(46), w - s(16), h - s(90)), &self.body, self.fonts.body, t.muted, DT_WORDBREAK);
        let (top, half) = (h - s(78), (w - s(40)) / 2);
        for (x, label, hit) in [(s(16), tr!("See the updates"), Hit::Open), (s(24) + half, tr!("Dismiss"), Hit::Dismiss)] {
            let r = RECT::new(x, top, x + half, top + s(32));
            let on = self.hover == Some(hit);
            let (back, line, fore) = match hit {
                Hit::Open if on => (t.accent_hover, t.accent_hover, t.on_accent),
                Hit::Open => (t.accent, t.accent, t.on_accent),
                _ => (if on { t.card_hover } else { t.bg }, t.border, t.text),
            };
            round_rect(dc, &r, s(6), back, line);
            text(dc, &r, label, self.fonts.body, fore, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
            self.hits.push((r, hit));
        }
        // small and apart on purpose: it isn't to be hit by accident
        let label = tr!("Never show this again");
        let (tw, th) = measure(dc, label, self.fonts.small);
        let r = RECT::new(w - s(16) - tw, h - s(14) - th, w - s(16), h - s(14));
        text(dc, &r, label, self.fonts.small, if self.hover == Some(Hit::Never) { t.text } else { t.muted }, DT_SINGLELINE);
        self.hits.push((r, Hit::Never));
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
    let hit = |n: &Note| n.hits.iter().find(|(r, _)| r.contains(x, y)).map(|h| h.1);
    match msg {
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc = RECT::default();
            GetClientRect(hwnd, &mut rc);
            let (w, h) = (rc.right.max(1), rc.bottom.max(1));
            let mem = CreateCompatibleDC(dc);
            let bmp = CreateCompatibleBitmap(dc, w, h);
            let old = SelectObject(mem, bmp);
            NOTE.with(|n| {
                if let Some((_, n)) = n.borrow_mut().as_mut() {
                    n.paint(mem, w, h);
                }
            });
            BitBlt(dc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
            SelectObject(mem, old);
            DeleteObject(bmp);
            DeleteDC(mem);
            EndPaint(hwnd, &ps);
        }
        WM_ERASEBKGND => return 1,
        0x21 /*WM_MOUSEACTIVATE*/ => return 3, // MA_NOACTIVATE
        WM_MOUSEMOVE | WM_MOUSELEAVE => {
            let changed = NOTE.with(|n| {
                let mut n = n.borrow_mut();
                let Some((_, n)) = n.as_mut() else { return false };
                n.inside = msg == WM_MOUSEMOVE;
                let now = if n.inside { hit(n) } else { None };
                std::mem::replace(&mut n.hover, now) != now
            });
            if changed {
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            if msg == WM_MOUSEMOVE {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut t);
            }
        }
        WM_SETCURSOR => {
            let hand = NOTE.with(|n| n.borrow().as_ref().is_some_and(|(_, n)| n.hover.is_some()));
            SetCursor(LoadCursorW(0, if hand { IDC_HAND } else { IDC_ARROW }));
            return 1;
        }
        WM_LBUTTONUP => {
            let chosen = NOTE.with(|n| n.borrow().as_ref().and_then(|(_, n)| hit(n).map(|h| (h, n.open, n.never))));
            if let Some((h, open, never)) = chosen {
                close();
                match h {
                    Hit::Open => open(),
                    Hit::Never => never(),
                    Hit::Dismiss => {}
                }
            }
        }
        0x113 /*WM_TIMER*/ => {
            let over = NOTE.with(|n| {
                n.borrow_mut().as_mut().is_some_and(|(_, n)| {
                    if !n.inside {
                        n.left = n.left.saturating_sub(1);
                    }
                    n.left == 0
                })
            });
            if over {
                close();
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}
