//! Windows 11 style title bar for the file manager: the window has no system
//! caption, the tab strip is the title bar and the minimize / maximize / close
//! buttons are drawn by us. Resizing keeps the standard frame (only the top
//! caption is removed from the non-client area) and the buttons report the real
//! hit test codes, so Snap Layouts appear on the maximize button.
use crate::gfx::{self, sc, Theme};
use crate::sys::*;
use crate::util::*;

pub const WM_NCCALCSIZE: u32 = 0x0083;
pub const WM_NCMOUSEMOVE: u32 = 0x00A0;
pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
pub const WM_NCLBUTTONUP: u32 = 0x00A2;
pub const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
pub const WM_NCMOUSELEAVE: u32 = 0x02A2;
pub const HTCLIENT: isize = 1;
pub const HTCAPTION: isize = 2;
pub const HTMINBUTTON: isize = 8;
pub const HTMAXBUTTON: isize = 9;
pub const HTTOP: isize = 12;
pub const HTTOPLEFT: isize = 13;
pub const HTTOPRIGHT: isize = 14;
pub const HTCLOSE: isize = 20;
const SC_MINIMIZE: usize = 0xF020;
const SC_MAXIMIZE: usize = 0xF030;
const SC_RESTORE: usize = 0xF120;
const SM_CYFRAME: i32 = 33;
const SM_CXPADDEDBORDER: i32 = 92;
const TME_NONCLIENT: u32 = 0x10;

#[link(name = "user32")]
extern "system" {
    fn GetSystemMetricsForDpi(i: i32, dpi: u32) -> i32;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    None,
    Min,
    Max,
    Close,
}
impl Btn {
    pub fn from_ht(ht: usize) -> Btn {
        match ht as isize {
            HTMINBUTTON => Btn::Min,
            HTMAXBUTTON => Btn::Max,
            HTCLOSE => Btn::Close,
            _ => Btn::None,
        }
    }
    pub fn ht(self) -> isize {
        match self {
            Btn::Min => HTMINBUTTON,
            Btn::Max => HTMAXBUTTON,
            Btn::Close => HTCLOSE,
            Btn::None => HTCLIENT,
        }
    }
}

pub struct Caption {
    pub hover: Btn,
    pub press: Btn,
    pub active: bool,
    rects: [RECT; 3],
    font: HFONT,
    dpi: u32,
}
impl Caption {
    pub fn new() -> Caption {
        Caption { hover: Btn::None, press: Btn::None, active: true, rects: [RECT::default(); 3], font: 0, dpi: 0 }
    }
    /// Width taken by the three buttons.
    pub fn width(dpi: u32) -> i32 {
        3 * sc(46, dpi)
    }
    /// Place the buttons at the right end of the title row.
    pub fn layout(&mut self, row: &RECT, dpi: u32) {
        if self.dpi != dpi || self.font == 0 {
            if self.font != 0 {
                unsafe { DeleteObject(self.font) };
            }
            self.font = gfx::mkfont(sc(10, dpi), 400, gfx::icon_face());
            self.dpi = dpi;
        }
        let bw = sc(46, dpi);
        for i in 0..3 {
            let r = row.right - (3 - i as i32) * bw;
            self.rects[i] = gfx::rc(r, row.top, r + bw, row.bottom);
        }
    }
    pub fn area(&self) -> RECT {
        gfx::rc(self.rects[0].left, self.rects[0].top, self.rects[2].right, self.rects[2].bottom)
    }
    pub fn hit(&self, x: i32, y: i32) -> Btn {
        for (i, b) in [Btn::Min, Btn::Max, Btn::Close].into_iter().enumerate() {
            if gfx::hit(&self.rects[i], x, y) {
                return b;
            }
        }
        Btn::None
    }
    pub fn draw(&self, dc: HDC, t: &Theme, maximized: bool) {
        let fg = if self.active { t.text } else { gfx::blend(t.dim, t.sidebar, 0.75) };
        let red = gfx::rgb(196, 43, 28);
        for (i, b) in [Btn::Min, Btn::Max, Btn::Close].into_iter().enumerate() {
            let r = self.rects[i];
            let hot = self.hover == b;
            let pressed = hot && self.press == b;
            let mut col = fg;
            if b == Btn::Close && hot {
                gfx::fill(dc, &r, if pressed { gfx::blend(red, t.sidebar, 0.85) } else { red });
                col = gfx::rgb(255, 255, 255);
            } else if pressed {
                gfx::fill(dc, &r, t.press);
            } else if hot {
                gfx::fill(dc, &r, t.hover);
            }
            let ch = match b {
                Btn::Min => '\u{E921}',
                Btn::Max if maximized => '\u{E923}',
                Btn::Max => '\u{E922}',
                _ => '\u{E8BB}',
            };
            gfx::glyph(dc, self.font, ch, &r, col);
        }
    }
    /// Run the action of a clicked button.
    pub fn act(b: Btn, hwnd: HWND) {
        let cmd = match b {
            Btn::Min => SC_MINIMIZE,
            Btn::Max if unsafe { IsZoomed(hwnd) } != 0 => SC_RESTORE,
            Btn::Max => SC_MAXIMIZE,
            Btn::Close => SC_CLOSE,
            Btn::None => return,
        };
        unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, cmd, 0) };
    }
    /// Ask for WM_NCMOUSELEAVE.
    pub fn track(hwnd: HWND) {
        unsafe {
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
        }
    }
}
impl Drop for Caption {
    fn drop(&mut self) {
        if self.font != 0 {
            unsafe { DeleteObject(self.font) };
        }
    }
}

/// WM_NCCALCSIZE for the custom title bar: keep the standard left, right and
/// bottom frame and remove only the caption. A maximized window hangs its frame
/// off the screen, so the client top is pushed down by the frame thickness.
pub unsafe fn calc_size(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let r = lp as *mut RECT; // NCCALCSIZE_PARAMS.rgrc[0] or the RECT itself
    let top = (*r).top;
    DefWindowProcW(hwnd, WM_NCCALCSIZE, wp, lp);
    (*r).top = top;
    if IsZoomed(hwnd) != 0 {
        let dpi = dpi_of(hwnd);
        (*r).top += GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
    }
    0
}

/// Height of the band at the top of the client area that resizes the window.
pub fn resize_band(dpi: u32) -> i32 {
    sc(4, dpi).max(2)
}

/// Re-run WM_NCCALCSIZE after switching between the two title bar styles.
pub fn frame_changed(hwnd: HWND) {
    unsafe { SetWindowPos(hwnd, 0, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}
