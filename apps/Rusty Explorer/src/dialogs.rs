//! Generic modal forms built from native child controls (EDIT, BUTTON,
//! COMBOBOX) on a themed window. Used for rename, new folder, map network drive,
//! add FTP server, run, settings and more.
use crate::gfx::{self, sc};
use crate::sys::*;
use crate::util::*;
use std::cell::RefCell;
use std::rc::Rc;

pub enum Field {
    Text { label: String, value: String, password: bool, autocomplete: bool },
    Check { label: String, value: bool },
    /// A path or command, with the ones used before in a list; the first of them is filled in.
    History { label: String, before: Vec<String> },
    Choice { label: String, options: Vec<String>, selected: usize },
    /// A path with a button to look for it.
    Folder { label: String, value: String },
    Note(String),
    /// What the first field gives as it is typed.
    Preview(Box<dyn Fn(&str) -> String>),
}
impl Field {
    pub fn text(label: &str, value: &str) -> Field {
        Field::Text { label: crate::i18n::drawn(label).into(), value: value.into(), password: false, autocomplete: false }
    }
    pub fn path(label: &str, value: &str) -> Field {
        Field::Text { label: crate::i18n::drawn(label).into(), value: value.into(), password: false, autocomplete: true }
    }
    pub fn password(label: &str, value: &str) -> Field {
        Field::Text { label: crate::i18n::drawn(label).into(), value: value.into(), password: true, autocomplete: false }
    }
    pub fn check(label: &str, value: bool) -> Field {
        Field::Check { label: crate::i18n::drawn(label).into(), value }
    }
    pub fn choice(label: &str, options: Vec<String>, selected: usize) -> Field {
        Field::Choice { label: crate::i18n::drawn(label).into(), options, selected }
    }
}

#[derive(Clone, Debug)]
pub enum Value {
    Text(String),
    Bool(bool),
    Index(usize),
    None,
}
impl Value {
    pub fn text(&self) -> String {
        if let Value::Text(s) = self {
            s.clone()
        } else {
            String::new()
        }
    }
    pub fn bool(&self) -> bool {
        matches!(self, Value::Bool(true))
    }
    pub fn index(&self) -> usize {
        if let Value::Index(i) = self {
            *i
        } else {
            0
        }
    }
}

type Shared = Rc<RefCell<Option<Option<Vec<Value>>>>>;

struct Form {
    fields: Vec<Field>,
    intro: String,
    ok_label: String,
    controls: Vec<HWND>,
    font: HFONT,
    dpi: u32,
    result: Shared,
    brush_bg: HBRUSH,
    brush_input: HBRUSH,
}

const ID_FIELD0: usize = 100;
/// The Browse buttons of the folder fields.
const ID_BROWSE0: usize = 1000;

fn layout_height(fields: &[Field], intro_h: i32, dpi: u32) -> i32 {
    let mut h = sc(16, dpi) + intro_h;
    for f in fields {
        h += match f {
            Field::Text { .. } | Field::History { .. } | Field::Choice { .. } | Field::Folder { .. } => sc(20 + 30 + 8, dpi),
            Field::Check { .. } | Field::Preview(_) => sc(30, dpi),
            Field::Note(s) => sc(18 * (1 + s.len() as i32 / 60) + 8, dpi),
        };
    }
    h + sc(56, dpi)
}

impl Form {
    unsafe fn build(&mut self, hwnd: HWND) {
        let dpi = self.dpi;
        let t = gfx::theme();
        let cw = client_rect(hwnd).right;
        let m = sc(16, dpi);
        let mut y = m;
        let mk = |class: &str, text: &str, style: u32, ex: u32, x: i32, y: i32, w: i32, h: i32, id: usize, font: HFONT| -> HWND {
            let hc = CreateWindowExW(ex, wz(class).as_ptr(), wz(text).as_ptr(), WS_CHILD | WS_VISIBLE | style, x, y, w, h, hwnd, id as isize, hinst(), std::ptr::null_mut());
            SendMessageW(hc, WM_SETFONT, font as usize, 1);
            if t.dark {
                let theme = if class == "BUTTON" { "DarkMode_Explorer" } else { "DarkMode_CFD" };
                SetWindowTheme(hc, wz(theme).as_ptr(), std::ptr::null());
            }
            hc
        };
        if !self.intro.is_empty() {
            let ih = self.intro_height();
            mk("STATIC", &self.intro, SS_LEFT, 0, m, y, cw - 2 * m, ih, 0, self.font);
            y += ih + sc(8, dpi);
        }
        let mut first_input: HWND = 0;
        let mut controls: Vec<HWND> = Vec::new();
        for (i, f) in self.fields.iter().enumerate() {
            let id = ID_FIELD0 + i;
            match f {
                Field::Text { label, value, password, autocomplete } => {
                    mk("STATIC", label, SS_LEFT, 0, m, y, cw - 2 * m, sc(20, dpi), 0, self.font);
                    y += sc(20, dpi);
                    let style = WS_TABSTOP | ES_AUTOHSCROLL | if *password { ES_PASSWORD } else { 0 };
                    let e = mk("EDIT", value, style, WS_EX_CLIENTEDGE, m, y, cw - 2 * m, sc(28, dpi), id, self.font);
                    gfx::center_edit(e);
                    if *autocomplete {
                        SHAutoComplete(e, SHACF_FILESYSTEM | SHACF_URLALL);
                    }
                    if first_input == 0 {
                        first_input = e;
                    }
                    controls.push(e);
                    y += sc(30 + 8, dpi);
                }
                Field::Folder { label, value } => {
                    mk("STATIC", label, SS_LEFT, 0, m, y, cw - 2 * m, sc(20, dpi), 0, self.font);
                    y += sc(20, dpi);
                    let bw = sc(90, dpi);
                    let e = mk("EDIT", value, WS_TABSTOP | ES_AUTOHSCROLL, WS_EX_CLIENTEDGE, m, y, cw - 2 * m - bw - sc(8, dpi), sc(28, dpi), id, self.font);
                    gfx::center_edit(e);
                    SHAutoComplete(e, SHACF_FILESYSTEM);
                    mk("BUTTON", tr!("Browse…"), WS_TABSTOP | BS_PUSHBUTTON, 0, cw - m - bw, y, bw, sc(28, dpi), ID_BROWSE0 + i, self.font);
                    if first_input == 0 {
                        first_input = e;
                    }
                    controls.push(e);
                    y += sc(30 + 8, dpi);
                }
                Field::History { label, before } => {
                    mk("STATIC", label, SS_LEFT, 0, m, y, cw - 2 * m, sc(20, dpi), 0, self.font);
                    y += sc(20, dpi);
                    let c = mk("COMBOBOX", "", WS_TABSTOP | CBS_DROPDOWN | CBS_AUTOHSCROLL | WS_VSCROLL, 0, m, y, cw - 2 * m, sc(300, dpi), id, self.font);
                    for o in before {
                        SendMessageW(c, CB_ADDSTRING, 0, wz(o).as_ptr() as isize);
                    }
                    if !before.is_empty() {
                        SendMessageW(c, CB_SETCURSEL, 0, 0);
                    }
                    let e = FindWindowExW(c, 0, wz("EDIT").as_ptr(), std::ptr::null());
                    if e != 0 {
                        SHAutoComplete(e, SHACF_FILESYSTEM | SHACF_URLALL);
                    }
                    if first_input == 0 {
                        first_input = c;
                    }
                    controls.push(c);
                    y += sc(30 + 8, dpi);
                }
                Field::Choice { label, options, selected } => {
                    mk("STATIC", label, SS_LEFT, 0, m, y, cw - 2 * m, sc(20, dpi), 0, self.font);
                    y += sc(20, dpi);
                    let c = mk("COMBOBOX", "", WS_TABSTOP | CBS_DROPDOWNLIST | WS_VSCROLL, 0, m, y, cw - 2 * m, sc(300, dpi), id, self.font);
                    for o in options {
                        SendMessageW(c, CB_ADDSTRING, 0, wz(o).as_ptr() as isize);
                    }
                    SendMessageW(c, CB_SETCURSEL, *selected, 0);
                    if first_input == 0 {
                        first_input = c;
                    }
                    controls.push(c);
                    y += sc(30 + 8, dpi);
                }
                Field::Check { label, value } => {
                    // Box without text + separate label: themed checkbox text
                    // ignores colour messages in dark mode.
                    let c = mk("BUTTON", "", WS_TABSTOP | BS_AUTOCHECKBOX, 0, m, y + sc(4, dpi), sc(20, dpi), sc(20, dpi), id, self.font);
                    SendMessageW(c, BM_SETCHECK, *value as usize, 0);
                    mk("STATIC", label, SS_LEFT | SS_CENTERIMAGE, 0, m + sc(26, dpi), y + sc(2, dpi), cw - 2 * m - sc(26, dpi), sc(24, dpi), 0, self.font);
                    controls.push(c);
                    y += sc(30, dpi);
                }
                Field::Preview(show) => {
                    let first = match self.fields.first() {
                        Some(Field::Text { value, .. }) => value.as_str(),
                        _ => "",
                    };
                    const SS_NOPREFIX: u32 = 0x80;
                    controls.push(mk("STATIC", &show(first), SS_LEFT | SS_NOPREFIX, 0, m, y, cw - 2 * m, sc(22, dpi), 0, self.font));
                    y += sc(30, dpi);
                }
                Field::Note(s) => {
                    let h = sc(18 * (1 + s.len() as i32 / 60), dpi);
                    mk("STATIC", s, SS_LEFT, 0, m, y, cw - 2 * m, h, 0, self.font);
                    controls.push(0);
                    y += h + sc(8, dpi);
                }
            }
        }
        self.controls = controls;
        let bw = sc(96, dpi);
        let bh = sc(30, dpi);
        let ch = client_rect(hwnd).bottom;
        mk("BUTTON", &self.ok_label, WS_TABSTOP | BS_DEFPUSHBUTTON, 0, cw - m - 2 * bw - sc(8, dpi), ch - m - bh, bw, bh, IDOK, self.font);
        mk("BUTTON", tr!("Cancel"), WS_TABSTOP | BS_PUSHBUTTON, 0, cw - m - bw, ch - m - bh, bw, bh, IDCANCEL, self.font);
        if first_input != 0 {
            SetFocus(first_input);
            if let Some(Field::Text { value, .. }) = self.fields.first() {
                // Select the name part (without extension) like Explorer does.
                let stem = split_ext(value).0.encode_utf16().count();
                let total = value.encode_utf16().count();
                let end = if stem > 0 && stem < total && !value.ends_with('\\') { stem } else { total };
                SendMessageW(first_input, EM_SETSEL, 0, end as isize);
            }
        }
    }
    fn intro_height(&self) -> i32 {
        if self.intro.is_empty() {
            return 0;
        }
        let lines = self.intro.lines().map(|l| 1 + l.len() as i32 / 62).sum::<i32>().max(1);
        sc(18 * lines, self.dpi)
    }
    unsafe fn collect(&self) -> Vec<Value> {
        self.fields
            .iter()
            .zip(&self.controls)
            .map(|(f, &c)| match f {
                Field::Text { .. } | Field::History { .. } | Field::Folder { .. } => Value::Text(get_text(c)),
                Field::Check { .. } => Value::Bool(SendMessageW(c, BM_GETCHECK, 0, 0) == 1),
                Field::Choice { .. } => Value::Index(SendMessageW(c, CB_GETCURSEL, 0, 0).max(0) as usize),
                Field::Note(_) | Field::Preview(_) => Value::None,
            })
            .collect()
    }
}

impl Wnd for Form {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        unsafe {
            match msg {
                WM_CREATE => {
                    self.build(hwnd);
                    Some(0)
                }
                0x0400 /* DM_GETDEFID */ => Some(((0x534B << 16) | IDOK) as isize),
                WM_COMMAND => {
                    let id = loword(wp) as usize;
                    if id == IDOK {
                        *self.result.borrow_mut() = Some(Some(self.collect()));
                        DestroyWindow(hwnd);
                    } else if id == IDCANCEL {
                        *self.result.borrow_mut() = Some(None);
                        DestroyWindow(hwnd);
                    } else if id >= ID_BROWSE0 {
                        let edit = self.controls.get(id - ID_BROWSE0).copied().unwrap_or(0);
                        if let Some(f) = crate::cpanel::pick_folder(hwnd) {
                            set_text(edit, &f);
                        }
                    } else if id == ID_FIELD0 && hiword(wp) == EN_CHANGE {
                        // (it also comes while the fields are being made)
                        for (f, &c) in self.fields.iter().zip(&self.controls) {
                            if let Field::Preview(show) = f {
                                set_text(c, &show(&get_text(self.controls[0])));
                            }
                        }
                    }
                    Some(0)
                }
                WM_CLOSE => {
                    *self.result.borrow_mut() = Some(None);
                    DestroyWindow(hwnd);
                    Some(0)
                }
                WM_DESTROY => {
                    if self.result.borrow().is_none() {
                        *self.result.borrow_mut() = Some(None);
                    }
                    Some(0)
                }
                WM_ERASEBKGND => {
                    let t = gfx::theme();
                    gfx::fill(wp as HDC, &client_rect(hwnd), t.surface);
                    Some(1)
                }
                WM_CTLCOLORSTATIC | WM_CTLCOLORBTN | WM_CTLCOLORDLG => {
                    let t = gfx::theme();
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.surface);
                    Some(self.brush_bg)
                }
                WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                    let t = gfx::theme();
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                    Some(self.brush_input)
                }
                _ => {
                    let _ = lp;
                    None
                }
            }
        }
    }
}
impl Drop for Form {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.font);
            DeleteObject(self.brush_bg);
            DeleteObject(self.brush_input);
        }
    }
}

/// Show a modal form. Returns None if cancelled.
pub fn form(owner: HWND, title: &str, intro: &str, fields: Vec<Field>, ok: &str) -> Option<Vec<Value>> {
    show_form(owner, title, intro, fields, ok, false)
}
/// The same in the bottom left corner of the screen, where Windows has Run.
pub fn form_in_corner(title: &str, intro: &str, fields: Vec<Field>, ok: &str) -> Option<Vec<Value>> {
    show_form(0, title, intro, fields, ok, true)
}
fn show_form(owner: HWND, title: &str, intro: &str, fields: Vec<Field>, ok: &str, corner: bool) -> Option<Vec<Value>> {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Form>("BS_Form", 0, IDC_ARROW));
    let dpi = if owner != 0 { dpi_of(owner) } else { unsafe { GetDpiForSystem() } };
    let t = gfx::theme();
    let result: Shared = Rc::new(RefCell::new(None));
    let mut f = Form {
        fields,
        intro: crate::i18n::drawn(intro).into(),
        ok_label: crate::i18n::drawn(ok).into(),
        controls: vec![],
        font: gfx::mkfont(sc(12, dpi), 400, "Segoe UI"),
        dpi,
        result: result.clone(),
        brush_bg: unsafe { CreateSolidBrush(t.surface) },
        brush_input: unsafe { CreateSolidBrush(t.input) },
    };
    let w = sc(470, dpi);
    let ih = f.intro_height() + if f.intro.is_empty() { 0 } else { sc(8, dpi) };
    let ch = layout_height(&f.fields, ih, dpi);
    // Outer size from client size.
    let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
    let ex = WS_EX_DLGMODALFRAME | WS_EX_CONTROLPARENT | if on_top(owner) { WS_EX_TOPMOST } else { 0 };
    let mut r = RECT { left: 0, top: 0, right: w, bottom: ch };
    unsafe {
        type AdjFn = unsafe extern "system" fn(*mut RECT, u32, BOOL, u32, u32) -> BOOL;
        if let Some(p) = dynproc("user32.dll", b"AdjustWindowRectExForDpi\0") {
            let adj: AdjFn = std::mem::transmute(p);
            adj(&mut r, style, 0, ex, dpi);
        }
    }
    let (ww, wh) = (r.right - r.left, r.bottom - r.top);
    let mi = if owner != 0 { monitor_info_of(owner) } else { monitor_info_at(cursor_pos()) };
    let wa = mi.rcWork;
    let (x, y) = if corner {
        let gap = sc(12, dpi);
        (wa.left + gap, wa.bottom - wh - gap)
    } else if owner != 0 {
        let orc = window_rect(owner);
        ((orc.left + orc.right - ww) / 2, (orc.top + orc.bottom - wh) / 2)
    } else {
        ((wa.left + wa.right - ww) / 2, (wa.top + wa.bottom - wh) / 2)
    };
    let x = x.clamp(wa.left, (wa.right - ww).max(wa.left));
    let y = y.clamp(wa.top, (wa.bottom - wh).max(wa.top));
    // Keep fields alive in the state; create.
    f.controls.clear();
    let hwnd = create_window(f, "BS_Form", crate::i18n::drawn(title), style, ex, x, y, ww, wh, owner);
    if hwnd == 0 {
        return None;
    }
    set_dark_titlebar(hwnd, t.dark);
    unsafe {
        if owner != 0 {
            EnableWindow(owner, 0);
        }
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        let mut msg: MSG = zeroed();
        while result.borrow().is_none() {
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
    let r = result.borrow_mut().take().flatten();
    r
}

/// Ask for a single line of text.
pub fn prompt(owner: HWND, title: &str, label: &str, initial: &str) -> Option<String> {
    form(owner, title, "", vec![Field::text(label, initial)], "OK").map(|v| v[0].text())
}
pub fn confirm(owner: HWND, title: &str, text: &str) -> bool {
    message_box(owner, text, title, MB_YESNO | MB_ICONQUESTION) == IDYES
}
pub fn error(owner: HWND, text: &str) {
    message_box(owner, text, "Rusty Explorer", MB_OK | MB_ICONERROR);
}
pub fn info(owner: HWND, text: &str) {
    message_box(owner, text, "Rusty Explorer", MB_OK | MB_ICONINFORMATION);
}
