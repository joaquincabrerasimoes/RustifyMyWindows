//! A lightweight custom tooltip (one per thread).
use crate::gfx::{self, sc, Fonts};
use crate::sys::*;
use crate::util::*;
use std::cell::Cell;

thread_local! {
    static TIP: Cell<HWND> = const { Cell::new(0) };
}

struct Tip {
    text: String,
    fonts: Fonts,
    bb: gfx::BackBuf,
}
impl Wnd for Tip {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_PAINT => {
                let t = gfx::theme();
                let text = self.text.clone();
                let font = self.fonts.ui;
                let dpi = self.fonts.dpi;
                gfx::paint(hwnd, &mut self.bb, |dc, r| {
                    gfx::fill(dc, &r, t.flyout);
                    gfx::frame(dc, &r, t.border);
                    let tr = gfx::inflate(&r, -sc(8, dpi), -sc(5, dpi));
                    gfx::text(dc, &text, &tr, t.text, font, DT_LEFT | DT_WORDBREAK);
                });
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_NCHITTEST => Some(-1), // HTTRANSPARENT
            _ => None,
        }
    }
}

fn ensure() -> HWND {
    let h = TIP.with(|t| t.get());
    if h != 0 && unsafe { IsWindow(h) } != 0 {
        return h;
    }
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Tip>("BS_Tip", CS_DROPSHADOW, IDC_ARROW));
    let dpi = unsafe { GetDpiForSystem() };
    let h = create_window(
        Tip { text: String::new(), fonts: Fonts::new(dpi), bb: Default::default() },
        "BS_Tip",
        "",
        WS_POPUP,
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        0,
        0,
        10,
        10,
        0,
    );
    TIP.with(|t| t.set(h));
    h
}

/// Show `text` near screen point (x, y). If `above`, the tip sits above y.
pub fn show(text: &str, x: i32, y: i32, above: bool) {
    show_impl(text, |tw, th, dpi| {
        let px = x - tw / 2;
        let py = if above { y - th - sc(6, dpi) } else { y + sc(18, dpi) };
        (px, py, POINT { x, y })
    });
}

/// Show `text` next to `anchor` (screen rect of a taskbar button) on the side
/// facing the screen, given the taskbar edge (0 bottom, 1 top, 2 left, 3 right).
pub fn show_beside(text: &str, anchor: &RECT, edge: u8) {
    let a = *anchor;
    show_impl(text, |tw, th, dpi| {
        let gap = sc(8, dpi);
        let (cx, cy) = ((a.left + a.right) / 2, (a.top + a.bottom) / 2);
        let (px, py) = match edge {
            1 => (cx - tw / 2, a.bottom + gap),
            2 => (a.right + gap, cy - th / 2),
            3 => (a.left - tw - gap, cy - th / 2),
            _ => (cx - tw / 2, a.top - th - gap),
        };
        (px, py, POINT { x: cx, y: cy })
    });
}

fn show_impl(text: &str, place: impl FnOnce(i32, i32, u32) -> (i32, i32, POINT)) {
    if text.is_empty() {
        hide();
        return;
    }
    let h = ensure();
    unsafe {
        let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Tip;
        if p.is_null() {
            return;
        }
        let tip = &mut *p;
        let text = crate::i18n::drawn(text);
        tip.text = text.to_string();
        let dpi = tip.fonts.dpi;
        let maxw = sc(420, dpi);
        let dc = GetDC(0);
        SelectObject(dc, tip.fonts.ui);
        let ws = w(text);
        let mut r = RECT { left: 0, top: 0, right: maxw, bottom: 0 };
        DrawTextW(dc, ws.as_ptr(), ws.len() as i32, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        ReleaseDC(0, dc);
        let tw = r.right + sc(16, dpi) + 2;
        let th = r.bottom + sc(10, dpi) + 2;
        let (mut px, mut py, at) = place(tw, th, dpi);
        let mi = monitor_info_at(at);
        px = px.clamp(mi.rcMonitor.left + 2, mi.rcMonitor.right - tw - 2);
        py = py.clamp(mi.rcMonitor.top + 2, mi.rcMonitor.bottom - th - 2);
        SetWindowPos(h, HWND_TOPMOST, px, py, tw, th, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        InvalidateRect(h, std::ptr::null(), 0);
    }
}
pub fn hide() {
    let h = TIP.with(|t| t.get());
    if h != 0 {
        unsafe { ShowWindow(h, SW_HIDE) };
    }
}
