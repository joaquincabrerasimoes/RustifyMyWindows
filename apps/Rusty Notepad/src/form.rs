//! Small windows with Windows' own controls, light or dark: questions, Find, Replace, Go To. Sizes are at
//! 96 DPI.

use crate::gui::{wz, Theme, DARK, HANDLE, HDC, HGDIOBJ, HWND, LPARAM, LRESULT, RECT, WM_CLOSE, WM_ERASEBKGND, WPARAM};
use crate::win::*;
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use std::rc::Rc;

pub const OK: i32 = 1;
pub const CANCEL: i32 = 2;
const CLASS: &str = "RustyNotepadDialog";

type OnCommand = Box<dyn Fn(&Form, i32, u32)>;

pub struct Form {
    pub hwnd: HWND,
    dpi: i32,
    theme: Theme,
    font: HGDIOBJ,
    back: HGDIOBJ,
    field: HGDIOBJ,
    /// A check box and the text beside it (a dark check box can't draw its own).
    pairs: RefCell<Vec<(HWND, HWND)>>,
    focus: Cell<HWND>,
    /// What closed it; 0 while it's open.
    pub result: Cell<i32>,
    on: OnCommand,
}

impl Form {
    /// `on`: a control (its id, the notification) did something; Cancel closes it without asking.
    pub fn new(owner: HWND, title: &str, w: i32, h: i32, theme: Theme, on: OnCommand) -> Rc<Form> {
        unsafe {
            let inst = GetModuleHandleW(null());
            let cls = wz(CLASS);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: proc,
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: inst,
                hIcon: 0,
                hCursor: LoadCursorW(0, 32512),
                hbrBackground: 0,
                lpszMenuName: null(),
                lpszClassName: cls.as_ptr(),
                hIconSm: 0,
            };
            RegisterClassExW(&wc); // fails, harmless, from the second time on
            let dpi = if owner != 0 { GetDpiForWindow(owner) } else { GetDpiForSystem() }.max(96) as i32;
            // WS_POPUP | WS_CAPTION | WS_SYSMENU, WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT
            let (style, ex) = (0x80C8_0000, 0x0001_0001);
            let mut r = RECT::new(0, 0, w * dpi / 96, h * dpi / 96);
            AdjustWindowRectExForDpi(&mut r, style, 0, ex, dpi as u32);
            let mut o = RECT::default();
            GetWindowRect(owner, &mut o);
            let (x, y) = if owner != 0 && IsIconic(owner) == 0 { (o.left + (o.w() - r.w()) / 2, o.top + (o.h() - r.h()) / 3) } else { (200, 200) };
            let hwnd = CreateWindowExW(ex, cls.as_ptr(), wz(title).as_ptr(), style, x.max(0), y.max(0), r.w(), r.h(), owner, 0, inst, null_mut());
            let mut f: LOGFONTW = std::mem::zeroed();
            f.lfHeight = -(12 * dpi / 96);
            f.lfWeight = 400;
            f.lfQuality = 5;
            for (to, c) in f.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
                *to = c;
            }
            let form = Rc::new(Form {
                hwnd,
                dpi,
                theme,
                font: CreateFontIndirectW(&f),
                back: CreateSolidBrush(theme.bg),
                field: CreateSolidBrush(theme.card),
                pairs: RefCell::new(vec![]),
                focus: Cell::new(0),
                result: Cell::new(0),
                on,
            });
            // the window has a share of its own until it is gone
            SetWindowLongPtrW(hwnd, -21, Rc::into_raw(form.clone()) as isize);
            crate::gui::title_theme(hwnd, &theme);
            form
        }
    }
    fn dark(&self) -> bool {
        self.theme.bg == DARK.bg
    }
    fn sc(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }
    fn child(&self, class: &str, text: &str, style: u32, ex: u32, r: (i32, i32, i32, i32), id: i32) -> HWND {
        unsafe {
            // WS_CHILD | WS_VISIBLE
            let h = CreateWindowExW(ex, wz(class).as_ptr(), wz(text).as_ptr(), 0x5000_0000 | style, self.sc(r.0), self.sc(r.1), self.sc(r.2), self.sc(r.3), self.hwnd, id as HANDLE, GetModuleHandleW(null()), null_mut());
            SendMessageW(h, WM_SETFONT, self.font as usize, 0);
            h
        }
    }
    pub fn label(&self, text: &str, r: (i32, i32, i32, i32)) {
        self.child("STATIC", text, 0, 0, r, -1);
    }
    /// `number`: digits only.
    pub fn edit(&self, id: i32, text: &str, number: bool, r: (i32, i32, i32, i32)) -> HWND {
        // WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL, ES_NUMBER
        let h = self.child("EDIT", text, 0x0081_0080 | if number { 0x2000 } else { 0 }, 0, r, id);
        dark_control(h, self.dark(), "DarkMode_CFD");
        h
    }
    pub fn button(&self, id: i32, text: &str, main: bool, r: (i32, i32, i32, i32)) {
        let h = self.child("BUTTON", text, 0x0001_0000 | main as u32, 0, r, id);
        dark_control(h, self.dark(), "DarkMode_Explorer");
    }
    /// A check box, or with `radio` a round one; `first`: of a group.
    pub fn check(&self, id: i32, text: &str, on: bool, radio: bool, first: bool, r: (i32, i32, i32, i32)) {
        // the text goes first: its Alt letter moves to the control after it. SS_NOTIFY | SS_CENTERIMAGE
        let t = self.child("STATIC", text, 0x300, 0, (r.0 + 18, r.1, r.2 - 18, r.3), id + 1000);
        // BS_AUTORADIOBUTTON or BS_AUTOCHECKBOX, WS_GROUP
        let h = self.child("BUTTON", "", if radio { 9 } else { 3 } | if first { 0x0002_0000 } else { 0 } | if !radio || on { 0x0001_0000 } else { 0 }, 0, (r.0, r.1, 16, r.3), id);
        dark_control(h, self.dark(), "DarkMode_Explorer");
        send(h, 0xF1, on as usize, 0); // BM_SETCHECK
        self.pairs.borrow_mut().push((h, t));
    }
    pub fn item(&self, id: i32) -> HWND {
        unsafe { GetDlgItem(self.hwnd, id) }
    }
    pub fn checked(&self, id: i32) -> bool {
        send(self.item(id), 0xF0, 0, 0) == 1
    }
    pub fn field(&self, id: i32) -> Vec<u16> {
        window_text(self.item(id))
    }
    pub fn enable(&self, id: i32, on: bool) {
        unsafe { EnableWindow(self.item(id), on as i32) };
    }
    pub fn show(&self, focus: i32) {
        let h = self.item(focus);
        self.focus.set(h);
        // all of it selected, to type over
        send(h, EM_SETSEL, 0, -1);
        unsafe {
            ShowWindow(self.hwnd, 5);
            SetFocus(h);
        }
    }
    pub fn close(&self, result: i32) {
        self.result.set(result);
        // the owner first, or another program's window comes to the front
        unsafe {
            let owner = GetWindow(self.hwnd, 4);
            if owner != 0 {
                EnableWindow(owner, 1);
            }
            DestroyWindow(self.hwnd);
        }
    }
    /// Wait until it's closed; the owner takes no input meanwhile.
    pub fn wait(&self) -> i32 {
        unsafe {
            let owner = GetWindow(self.hwnd, 4); // GW_OWNER
            if owner != 0 {
                EnableWindow(owner, 0);
            }
            let mut m: MSG = std::mem::zeroed();
            while self.result.get() == 0 {
                match GetMessageW(&mut m, 0, 0, 0) {
                    n if n > 0 => {}
                    _ => {
                        // the program ends: the outer loop has to see it too
                        PostQuitMessage(m.wParam as i32);
                        self.close(CANCEL);
                        break;
                    }
                }
                if IsDialogMessageW(self.hwnd, &m) == 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
        self.result.get()
    }
}
use crate::gui::DestroyWindow;

impl Drop for Form {
    fn drop(&mut self) {
        for o in [self.font, self.back, self.field] {
            unsafe { DeleteObject(o) };
        }
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let p = GetWindowLongPtrW(h, -21) as *const Form;
    if p.is_null() {
        return DefWindowProcW(h, m, wp, lp);
    }
    if m == WM_NCDESTROY {
        SetWindowLongPtrW(h, -21, 0);
        drop(Rc::from_raw(p));
        return DefWindowProcW(h, m, wp, lp);
    }
    // it may be closed while it handles this
    Rc::increment_strong_count(p);
    let f = Rc::from_raw(p);
    match m {
        WM_ERASEBKGND => {
            crate::gui::fill(wp as HDC, &client_rect(h), f.theme.bg);
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLOREDIT => {
            let edit = m == WM_CTLCOLOREDIT;
            SetTextColor(wp as HDC, f.theme.text);
            SetBkColor(wp as HDC, if edit { f.theme.card } else { f.theme.bg });
            return if edit { f.field } else { f.back };
        }
        // DM_GETDEFID: what Enter presses, the button with the focus or the main one
        0x0400 => {
            let with = GetFocus();
            // WM_GETDLGCODE says whether it is a push button
            let id = [CANCEL, 10, 11, 12, 13, 14, 15, 16, 17].into_iter().find(|&i| f.item(i) != 0 && f.item(i) == with && send(with, 0x87, 0, 0) & 0x30 != 0).unwrap_or(OK);
            return (0x534B << 16) | id as isize;
        }
        WM_ACTIVATE => {
            if wp & 0xFFFF == 0 {
                let now = GetFocus();
                if IsChild(h, now) != 0 {
                    f.focus.set(now);
                }
            } else if f.focus.get() != 0 {
                SetFocus(f.focus.get());
            }
            return 0;
        }
        WM_CLOSE => {
            f.close(CANCEL);
            return 0;
        }
        WM_COMMAND => {
            let (id, code) = ((wp & 0xFFFF) as i32, (wp >> 16) as u32);
            // a click on the text of a check box
            let pair = f.pairs.borrow().iter().find(|p| p.1 == lp && lp != 0).copied();
            if let Some((check, _)) = pair {
                SetFocus(check);
                send(check, 0xF5, 0, 0); // BM_CLICK
            } else if id == CANCEL {
                f.close(CANCEL);
            } else {
                (f.on)(&f, id, code);
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

/// Ask or tell something. `buttons`: the first is the main one, and the last is what Esc means. The number of
/// the one chosen.
pub fn ask(owner: HWND, theme: Theme, text: &str, buttons: &[&str]) -> usize {
    let (dpi, w) = (unsafe { if owner != 0 { GetDpiForWindow(owner) } else { GetDpiForSystem() } }.max(96) as i32, 400);
    let mut r = RECT::new(0, 0, (w - 32) * dpi / 96, 0);
    unsafe {
        let dc = GetDC(0);
        let mut f: LOGFONTW = std::mem::zeroed();
        f.lfHeight = -(12 * dpi / 96);
        for (to, c) in f.lfFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
            *to = c;
        }
        let font = CreateFontIndirectW(&f);
        let old = SelectObject(dc, font);
        // DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL
        DrawTextW(dc, wz(text).as_ptr(), -1, &mut r, 0x400 | 0x10 | 0x800 | 0x2000);
        SelectObject(dc, old);
        DeleteObject(font);
        ReleaseDC(0, dc);
    }
    let th = r.h() * 96 / dpi + 4;
    let form = Form::new(owner, crate::ui::NAME, w, th + 76, theme, Box::new(|f, id, _| {
        if id == OK || id >= 10 {
            f.close(id);
        }
    }));
    // SS_EDITCONTROL breaks long names where the measuring did
    form.child("STATIC", text, 0x80 | 0x2000, 0, (16, 18, w - 32, th), -1);
    let id = |i: usize| if i == 0 { OK } else if i + 1 == buttons.len() { CANCEL } else { 9 + i as i32 };
    for (i, b) in buttons.iter().enumerate() {
        let x = w - 16 - (buttons.len() - i) as i32 * 104 + 8;
        form.button(id(i), b, i == 0, (x, th + 36, 96, 26));
    }
    unsafe { MessageBeep(0x30) };
    form.show(OK);
    let r = form.wait();
    if buttons.len() == 1 {
        return 0;
    }
    (0..buttons.len()).find(|&i| id(i) == r).unwrap_or(buttons.len() - 1)
}
