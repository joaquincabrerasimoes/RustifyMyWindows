//! The window with the password and the QR code of a Wi-Fi network.
use super::qr::{wifi_text, Qr};
use super::*;
use crate::gfx::{self, sc};

const ID_COPY: usize = 10;

struct Share {
    ssid: String,
    key: Option<String>,
    qr: Option<Qr>,
    fonts: gfx::Fonts,
    bb: gfx::BackBuf,
}
/// Height under the code: name, password, buttons.
const TEXT_H: i32 = 128;
const WIDTH: i32 = 380;

impl Share {
    fn draw(&self, dc: HDC, r: RECT) {
        let (t, dpi) = (gfx::theme(), self.fonts.dpi);
        gfx::fill(dc, &r, t.surface);
        let m = sc(16, dpi);
        let side = r.right - 2 * m;
        let b = gfx::rcw(m, m, side, side);
        match &self.qr {
            Some(q) => {
                // dark on white in both themes, with the empty border cameras need
                gfx::fill(dc, &b, 0x00FF_FFFF);
                let n = q.size as i32;
                let cell = (side / (n + 8)).max(1);
                let at = (side - n * cell) / 2;
                for y in 0..n {
                    for x in (0..n).filter(|&x| q.dark(x as usize, y as usize)) {
                        gfx::fill(dc, &gfx::rcw(m + at + x * cell, m + at + y * cell, cell, cell), 0);
                    }
                }
            }
            None => gfx::label(dc, tr!("This network is too long for a QR code."), &b, t.dim, self.fonts.ui),
        }
        let y = m + side + sc(10, dpi);
        gfx::label(dc, &self.ssid, &gfx::rcw(m, y, side, sc(22, dpi)), t.text, self.fonts.title);
        let line = self.key.as_ref().map_or(tr!("This network has no password").to_string(), |k| tf!("Password: {0}", k));
        gfx::label(dc, &line, &gfx::rcw(m, y + sc(24, dpi), side, sc(20, dpi)), t.text, self.fonts.ui);
        gfx::label(dc, tr!("Scan it with the camera of a phone to join"), &gfx::rcw(m, y + sc(46, dpi), side, sc(18, dpi)), t.dim, self.fonts.small);
    }
}
impl Wnd for Share {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                let dpi = self.fonts.dpi;
                let c = client_rect(hwnd);
                let (m, w, h) = (sc(16, dpi), sc(120, dpi), sc(30, dpi));
                let mk = |text: &str, style: u32, x: i32, id: usize| unsafe {
                    let b = CreateWindowExW(0, wz("BUTTON").as_ptr(), wz(text).as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | style, x, c.bottom - m - h, w, h, hwnd, id as isize, hinst(), std::ptr::null_mut());
                    SendMessageW(b, WM_SETFONT, self.fonts.ui as usize, 1);
                    if gfx::theme().dark {
                        SetWindowTheme(b, wz("DarkMode_Explorer").as_ptr(), std::ptr::null());
                    }
                    b
                };
                if self.key.is_some() {
                    mk(tr!("Copy password"), BS_PUSHBUTTON, c.right - m - 2 * w - sc(8, dpi), ID_COPY);
                }
                let close = mk(tr!("Close"), BS_DEFPUSHBUTTON, c.right - m - w, IDCANCEL);
                unsafe { SetFocus(close) };
                Some(0)
            }
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, r| self.draw(dc, r));
                self.bb = bb;
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_COMMAND => {
                match loword(wp) as usize {
                    ID_COPY => {
                        if let Some(k) = &self.key {
                            set_clipboard_text(hwnd, k);
                        }
                    }
                    IDOK | IDCANCEL => unsafe {
                        DestroyWindow(hwnd);
                    },
                    _ => {}
                }
                Some(0)
            }
            _ => None,
        }
    }
}

/// Show a network until the window closes. `key`: None for a network without a password.
pub fn show(owner: HWND, ssid: &str, key: Option<&str>, hidden: bool) {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Share>("RE_WifiShare", 0, IDC_ARROW));
    if owner == 0 {
        // the administrator's run of this exe has no theme yet
        crate::settings::apply_theme_quiet();
    }
    let dpi = if owner != 0 { dpi_of(owner) } else { unsafe { GetDpiForSystem() } };
    let s = Share { ssid: ssid.into(), key: key.map(Into::into), qr: Qr::new(&wifi_text(ssid, key, hidden)), fonts: gfx::Fonts::new(dpi), bb: Default::default() };
    let (style, ex) = (WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN, WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT | if on_top(owner) { WS_EX_TOPMOST } else { 0 });
    let mut r = gfx::rc(0, 0, sc(WIDTH, dpi), sc(WIDTH + TEXT_H, dpi));
    unsafe {
        type Adjust = unsafe extern "system" fn(*mut RECT, u32, BOOL, u32, u32) -> BOOL;
        if let Some(p) = dynproc("user32.dll", b"AdjustWindowRectExForDpi\0") {
            std::mem::transmute::<_, Adjust>(p)(&mut r, style, 0, ex, dpi);
        }
    }
    let (w, h) = (gfx::width(&r), gfx::height(&r));
    let wa = if owner != 0 { monitor_info_of(owner) } else { monitor_info_at(cursor_pos()) }.rcWork;
    let hwnd = create_window(s, "RE_WifiShare", tr!("Share this network"), style, ex, (wa.left + wa.right - w) / 2, ((wa.top + wa.bottom - h) / 2).max(wa.top), w, h, owner);
    if hwnd == 0 {
        return;
    }
    set_dark_titlebar(hwnd, gfx::theme().dark);
    unsafe {
        if owner != 0 {
            EnableWindow(owner, 0);
        }
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while IsWindow(hwnd) != 0 {
            if GetMessageW(&mut msg, 0, 0, 0) <= 0 {
                PostQuitMessage(msg.wParam as i32);
                break;
            }
            if IsDialogMessageW(hwnd, &mut msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if owner != 0 {
            EnableWindow(owner, 1);
            SetForegroundWindow(owner);
        }
    }
}
