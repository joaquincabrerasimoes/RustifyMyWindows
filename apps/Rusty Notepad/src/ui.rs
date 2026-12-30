//! The window: menu, tabs (when they are on), Windows' own text control and the status bar.
//!
//! Everything here runs on one thread, and Windows calls back into it while it works (SendMessage), so the
//! state is in cells: never keep a borrow while sending a message.

use crate::find::Finder;
use crate::form::{ask, Form, CANCEL, OK};
use crate::gui::{self, fill, rgb, wz, Look, Theme, DARK, HANDLE, HDC, HGDIOBJ, HWND, LPARAM, LRESULT, RECT, WPARAM};
use crate::history::History;
use crate::print::{self, Job, Page, To};
use crate::text::{self, Enc, Eol};
use crate::win::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::rc::Rc;

pub const NAME: &str = "Rusty Notepad";
/// Folder of the settings; Rusty Explorer (cpanel/own.rs) writes `tabs` there too.
pub const DATA: &str = "RustyNotepad";
const CLASS: &str = "RustyNotepad";
const UNTITLED: &str = "Untitled";
/// WM_COPYDATA: open this file.
const OPEN_FILE: usize = 0x524E_5001;

mod cmd {
    pub const NEW: u16 = 100;
    pub const NEW_WINDOW: u16 = 101;
    pub const OPEN: u16 = 102;
    pub const SAVE: u16 = 103;
    pub const SAVE_AS: u16 = 104;
    pub const PAGE_SETUP: u16 = 105;
    pub const PRINT: u16 = 106;
    pub const EXIT: u16 = 107;
    pub const CLOSE_TAB: u16 = 108;
    pub const UNDO: u16 = 120;
    pub const REDO: u16 = 121;
    pub const CUT: u16 = 122;
    pub const COPY: u16 = 123;
    pub const PASTE: u16 = 124;
    pub const DELETE: u16 = 125;
    pub const SEARCH_WEB: u16 = 126;
    pub const FIND: u16 = 127;
    pub const FIND_NEXT: u16 = 128;
    pub const FIND_PREVIOUS: u16 = 129;
    pub const REPLACE: u16 = 130;
    pub const GO_TO: u16 = 131;
    pub const SELECT_ALL: u16 = 132;
    pub const TIME_DATE: u16 = 133;
    pub const WRAP: u16 = 140;
    pub const FONT: u16 = 141;
    pub const ZOOM_IN: u16 = 150;
    pub const ZOOM_OUT: u16 = 151;
    pub const ZOOM_RESET: u16 = 152;
    pub const STATUS: u16 = 153;
    pub const TABS: u16 = 154;
    pub const HELP: u16 = 160;
    pub const ABOUT: u16 = 161;
    pub const NEXT_TAB: u16 = 170;
    pub const PREVIOUS_TAB: u16 = 171;
}
const BAR: [&str; 5] = ["&File", "&Edit", "F&ormat", "&View", "&Help"];

struct Doc {
    edit: Cell<HWND>,
    path: RefCell<Option<PathBuf>>,
    enc: Cell<Enc>,
    eol: Cell<Eol>,
    hist: RefCell<History>,
    /// The file had something that isn't text: saving over it would damage it.
    lossy: Cell<bool>,
    /// Where the selection started before the message being handled.
    before: Cell<usize>,
    /// An undo is being put in the control.
    applying: Cell<bool>,
    /// Line and column in the status bar, and the selection they are of.
    place: Cell<(usize, usize)>,
    at: Cell<(usize, usize)>,
}
impl Doc {
    fn new(d: text::Decoded, path: Option<PathBuf>) -> Rc<Doc> {
        let eol = Eol::of(&d.text);
        Rc::new(Doc {
            edit: Cell::new(0),
            path: RefCell::new(path),
            enc: Cell::new(d.enc),
            eol: Cell::new(eol),
            hist: RefCell::new(History::new(d.text, true)),
            lossy: Cell::new(d.lossy),
            before: Cell::new(0),
            applying: Cell::new(false),
            place: Cell::new((0, 0)),
            at: Cell::new((0, 0)),
        })
    }
    fn empty() -> Rc<Doc> {
        Doc::new(text::Decoded { text: vec![], enc: Enc::Utf8, lossy: false }, None)
    }
    fn modified(&self) -> bool {
        self.hist.borrow().modified()
    }
    fn name(&self) -> String {
        self.path.borrow().as_ref().and_then(|p| p.file_name()).map_or(UNTITLED.into(), |n| n.to_string_lossy().into_owned())
    }
    /// Never used and still empty: a file can open in its place.
    fn unused(&self) -> bool {
        self.path.borrow().is_none() && !self.modified() && self.hist.borrow().text.is_empty()
    }
}

#[derive(Clone, PartialEq)]
struct Prefs {
    tabs: bool,
    wrap: bool,
    status: bool,
    face: String,
    /// Tenths of a point.
    points: i32,
    weight: i32,
    italic: bool,
    /// Left, top, right, bottom of the window when it isn't maximized, and whether it was.
    window: Option<[i32; 4]>,
    maximized: bool,
    case: bool,
    around: bool,
}
impl Default for Prefs {
    fn default() -> Prefs {
        Prefs { tabs: false, wrap: false, status: true, face: "Consolas".into(), points: 110, weight: 400, italic: false, window: None, maximized: false, case: false, around: false }
    }
}
fn load() -> (Prefs, Page) {
    let (mut p, mut page) = (Prefs::default(), Page::default());
    for (k, v) in gui::load_settings(DATA) {
        let on = v == "1";
        let four = || -> Option<[i32; 4]> { v.split(',').map(|n| n.trim().parse().ok()).collect::<Option<Vec<i32>>>()?.try_into().ok() };
        match k.as_str() {
            "tabs" => p.tabs = on,
            "wrap" => p.wrap = on,
            "status" => p.status = on,
            "font" if !v.is_empty() => p.face = v,
            "points" => p.points = v.parse().unwrap_or(110).clamp(10, 7200),
            "weight" => p.weight = v.parse().unwrap_or(400).clamp(100, 900),
            "italic" => p.italic = on,
            "window" => p.window = four(),
            "maximized" => p.maximized = on,
            "match_case" => p.case = on,
            "wrap_around" => p.around = on,
            "header" => page.header = v,
            "footer" => page.footer = v,
            "margins" => page.margins = four().unwrap_or(page.margins).map(|m| m.clamp(0, 50_000)),
            _ => {}
        }
    }
    (p, page)
}

#[derive(Clone, Copy, PartialEq)]
enum Hot {
    None,
    Tab(usize),
    Close(usize),
    Add,
}

struct App {
    hwnd: Cell<HWND>,
    /// The File menu and so on.
    menus: Cell<[HANDLE; 5]>,
    docs: RefCell<Vec<Rc<Doc>>>,
    cur: Cell<usize>,
    look: RefCell<Look>,
    prefs: RefCell<Prefs>,
    page: RefCell<Page>,
    font: Cell<HGDIOBJ>,
    back: Cell<HGDIOBJ>,
    zoom: Cell<i32>,
    /// The text control ends lines with LF and CR too (Windows 10 1809). Without it the text in it is CRLF,
    /// and is converted when saving.
    any_eol: Cell<bool>,
    find: Cell<HWND>,
    finding: RefCell<(Vec<u16>, Vec<u16>)>,
    down: Cell<bool>,
    hot: Cell<Hot>,
    pressed: Cell<Hot>,
    /// Files that other processes sent, still to be opened.
    waiting: RefCell<Vec<PathBuf>>,
    /// The class's own procedure of the text control.
    edit_proc: Cell<isize>,
    /// Never on the screen (`--screenshot`).
    hidden: bool,
}

thread_local! {
    static APP: OnceCell<&'static App> = const { OnceCell::new() };
}
/// None before the window is made.
fn app() -> Option<&'static App> {
    APP.with(|a| a.get().copied())
}

// ---- start -------------------------------------------------------------------------------------

pub fn run(args: Vec<OsString>) {
    // the old Notepad's switches: /p file, /pt file printer driver port, /a file, /w file
    let (mut enc, mut print, mut rest) = (None, None, &args[..]);
    if let Some(s) = args.first().map(|a| a.to_string_lossy().to_lowercase()) {
        match s.as_str() {
            "/a" => enc = Some(Enc::Ansi),
            "/w" => enc = Some(Enc::Utf16Le),
            "/p" => print = Some(To::Default),
            "/pt" => print = Some(To::Named(args.get(2).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default())),
            _ => {}
        }
        if enc.is_some() || print.is_some() {
            rest = &args[1..];
        }
        if matches!(print, Some(To::Named(_))) {
            rest = &rest[..rest.len().min(1)];
        }
    }
    let files = files_of(rest);
    let (prefs, page) = load();
    if let Some(to) = print {
        return print_file(files.first(), &prefs, page, to);
    }
    let tabs = prefs.tabs;
    if tabs && !files.is_empty() && enc.is_none() && files.iter().all(|f| f.exists()) && hand_over(&files) {
        return;
    }
    let a = make(prefs, page, false);
    let mut opened = false;
    for (i, f) in files.iter().enumerate() {
        if i > 0 && !tabs {
            new_window(Some(f));
        } else {
            opened |= a.open_arg(f, enc);
        }
    }
    if !files.is_empty() && !opened {
        return; // the user chose Cancel
    }
    a.show();
    a.log_stamp();
    a.pump();
}
/// One file, also when its name has spaces and no quotes; or several.
fn files_of(args: &[OsString]) -> Vec<PathBuf> {
    let full = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    if args.is_empty() {
        return vec![];
    }
    let joined = args.join(std::ffi::OsStr::new(" "));
    if args.len() == 1 || Path::new(&joined).exists() || !Path::new(&args[0]).exists() {
        return vec![full(Path::new(&joined))];
    }
    args.iter().map(|a| full(Path::new(a))).collect()
}
/// Give the files to a window that is already open, for its tabs. False: it needs a window of its own.
fn hand_over(files: &[PathBuf]) -> bool {
    use std::os::windows::ffi::OsStrExt;
    unsafe {
        let mut h = 0;
        loop {
            h = FindWindowExW(0, h, wz(CLASS).as_ptr(), null());
            // disabled: it is asking something
            if h == 0 {
                return false;
            }
            if IsWindowEnabled(h) != 0 {
                break;
            }
        }
        for f in files {
            let w: Vec<u16> = f.as_os_str().encode_wide().collect();
            let d = COPYDATASTRUCT { dwData: OPEN_FILE, cbData: w.len() as u32 * 2, lpData: w.as_ptr() as *const _ };
            let mut r = 0;
            // SMTO_ABORTIFHUNG. A window running as administrator doesn't take it
            if SendMessageTimeoutW(h, WM_COPYDATA, 0, &d as *const COPYDATASTRUCT as isize, 2, 10_000, &mut r) == 0 || r != 1 {
                return false;
            }
        }
        if IsIconic(h) != 0 {
            ShowWindow(h, 9);
        }
        SetForegroundWindow(h);
    }
    true
}
fn new_window(file: Option<&Path>) {
    if let Ok(exe) = std::env::current_exe() {
        let mut c = std::process::Command::new(exe);
        c.args(file);
        let _ = c.spawn();
    }
}
fn print_file(file: Option<&PathBuf>, prefs: &Prefs, mut page: Page, to: To) {
    let theme = gui::system_theme();
    let Some(f) = file else { return };
    let r = read(f, None).and_then(|d| {
        let name = f.file_name().unwrap_or_default().to_string_lossy();
        print::print(0, &mut page, &Job { name: &name, text: &d.text, selected: &[], font: logfont(prefs, 0), points: prefs.points }, to)
    });
    if let Err(e) = r {
        ask(0, theme, &e, &["OK"]);
    }
}
fn logfont(p: &Prefs, height: i32) -> LOGFONTW {
    let mut f: LOGFONTW = unsafe { std::mem::zeroed() };
    f.lfHeight = height;
    f.lfWeight = p.weight;
    f.lfItalic = p.italic as u8;
    f.lfCharSet = 1;
    f.lfQuality = 5;
    for (to, c) in f.lfFaceName[..31].iter_mut().zip(p.face.encode_utf16()) {
        *to = c;
    }
    f
}

fn make(prefs: Prefs, page: Page, hidden: bool) -> &'static App {
    load_controls();
    let look = Look::new();
    allow_dark(look.t.bg == DARK.bg);
    // lives as long as the process
    let a: &'static App = Box::leak(Box::new(App {
        hwnd: Cell::new(0),
        menus: Cell::new([0; 5]),
        docs: RefCell::new(vec![]),
        cur: Cell::new(0),
        look: RefCell::new(look),
        prefs: RefCell::new(prefs),
        page: RefCell::new(page),
        font: Cell::new(0),
        back: Cell::new(0),
        zoom: Cell::new(100),
        any_eol: Cell::new(true),
        find: Cell::new(0),
        finding: RefCell::new(Default::default()),
        down: Cell::new(true),
        hot: Cell::new(Hot::None),
        pressed: Cell::new(Hot::None),
        waiting: RefCell::new(vec![]),
        edit_proc: Cell::new(0),
        hidden,
    }));
    APP.with(|x| x.set(a).ok());
    unsafe {
        let inst = GetModuleHandleW(null());
        let cls = wz(CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 8, // CS_DBLCLKS
            lpfnWndProc: wndproc,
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
        RegisterClassExW(&wc);
        let dpi = a.look.borrow().dpi;
        let default = 0x8000_0000u32 as i32;
        // WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, WS_EX_ACCEPTFILES
        let h = CreateWindowExW(0x10, cls.as_ptr(), wz(NAME).as_ptr(), 0x02CF_0000, default, default, 900 * dpi / 96, 620 * dpi / 96, 0, a.menu(), inst, null_mut());
        a.hwnd.set(h);
        a.place_window(hidden);
        a.look.borrow_mut().set_dpi(GetDpiForWindow(h) as i32);
        gui::set_icons(h);
    }
    a.new_font();
    a.new_colors();
    a.add(Doc::empty());
    a
}

impl App {
    fn pump(&self) {
        // FVIRTKEY, FSHIFT, FCONTROL
        let (v, s, c) = (1u8, 4u8, 8u8);
        let k = |f: u8, key: u32, cmd: u16| ACCEL { fVirt: f, key: key as u16, cmd };
        let l = |f: u8, key: char, cmd: u16| k(v | f, key as u32, cmd);
        let keys = [
            l(c, 'N', cmd::NEW),
            l(c, 'T', cmd::NEW),
            l(c | s, 'N', cmd::NEW_WINDOW),
            l(c, 'O', cmd::OPEN),
            l(c, 'S', cmd::SAVE),
            l(c | s, 'S', cmd::SAVE_AS),
            l(c, 'P', cmd::PRINT),
            l(c, 'W', cmd::CLOSE_TAB),
            l(c, 'Z', cmd::UNDO),
            l(c, 'Y', cmd::REDO),
            l(c | s, 'Z', cmd::REDO),
            l(c, 'E', cmd::SEARCH_WEB),
            l(c, 'F', cmd::FIND),
            l(c, 'H', cmd::REPLACE),
            l(c, 'G', cmd::GO_TO),
            l(c, 'A', cmd::SELECT_ALL),
            k(v, 0x72, cmd::FIND_NEXT),
            k(v | s, 0x72, cmd::FIND_PREVIOUS),
            k(v, 0x74, cmd::TIME_DATE),
            k(v, 0x70, cmd::HELP),
            // + and - of the letters and of the numbers
            k(v | c, 0xBB, cmd::ZOOM_IN),
            k(v | c | s, 0xBB, cmd::ZOOM_IN),
            k(v | c, 0x6B, cmd::ZOOM_IN),
            k(v | c, 0xBD, cmd::ZOOM_OUT),
            k(v | c, 0x6D, cmd::ZOOM_OUT),
            k(v | c, 0x30, cmd::ZOOM_RESET),
            k(v | c, 0x60, cmd::ZOOM_RESET),
            k(v | c, 9, cmd::NEXT_TAB),
            k(v | c | s, 9, cmd::PREVIOUS_TAB),
        ];
        unsafe {
            let table = CreateAcceleratorTableW(keys.as_ptr(), keys.len() as i32);
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, 0, 0, 0) > 0 {
                let f = self.find_window();
                if f != 0 && IsDialogMessageW(f, &m) != 0 {
                    continue;
                }
                if (f != 0 && IsChild(f, m.hwnd) != 0) || TranslateAcceleratorW(self.hwnd.get(), table, &m) == 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
        }
    }
    fn menu(&self) -> HANDLE {
        let tabs = self.prefs.borrow().tabs;
        let mut file = vec![(cmd::NEW, "&New\tCtrl+N"), (cmd::NEW_WINDOW, "New &Window\tCtrl+Shift+N"), (cmd::OPEN, "&Open...\tCtrl+O"), (cmd::SAVE, "&Save\tCtrl+S"), (cmd::SAVE_AS, "Save &As...\tCtrl+Shift+S"), (0, ""), (cmd::PAGE_SETUP, tr!("Page Set&up...")), (cmd::PRINT, "&Print...\tCtrl+P"), (0, "")];
        if tabs {
            file[0].1 = tr!("&New Tab\tCtrl+N");
            file.push((cmd::CLOSE_TAB, tr!("&Close Tab\tCtrl+W")));
        }
        file.push((cmd::EXIT, "E&xit"));
        let edit = vec![
            (cmd::UNDO, "&Undo\tCtrl+Z"),
            (cmd::REDO, "Red&o\tCtrl+Y"),
            (0, ""),
            (cmd::CUT, "Cu&t\tCtrl+X"),
            (cmd::COPY, "&Copy\tCtrl+C"),
            (cmd::PASTE, "&Paste\tCtrl+V"),
            (cmd::DELETE, "De&lete\tDel"),
            (0, ""),
            (cmd::SEARCH_WEB, tr!("&Search with Bing...\tCtrl+E")),
            (cmd::FIND, "&Find...\tCtrl+F"),
            (cmd::FIND_NEXT, "Find &Next\tF3"),
            (cmd::FIND_PREVIOUS, tr!("Find Pre&vious\tShift+F3")),
            (cmd::REPLACE, "&Replace...\tCtrl+H"),
            (cmd::GO_TO, tr!("&Go To...\tCtrl+G")),
            (0, ""),
            (cmd::SELECT_ALL, "Select &All\tCtrl+A"),
            (cmd::TIME_DATE, "Time/&Date\tF5"),
        ];
        let format = vec![(cmd::WRAP, tr!("&Word Wrap")), (cmd::FONT, "&Font...")];
        let view = vec![(cmd::ZOOM_IN, "Zoom &In\tCtrl+Plus"), (cmd::ZOOM_OUT, "Zoom &Out\tCtrl+Minus"), (cmd::ZOOM_RESET, tr!("&Restore Default Zoom\tCtrl+0")), (0, ""), (cmd::STATUS, tr!("&Status Bar")), (cmd::TABS, "&Tabs")];
        let help = vec![(cmd::HELP, "View &Help\tF1"), (0, ""), (cmd::ABOUT, tr!("&About Rusty Notepad"))];
        unsafe {
            let bar = CreateMenu();
            let mut all = [0; 5];
            for (i, items) in [file, edit, format, view, help].iter().enumerate() {
                all[i] = CreatePopupMenu();
                for (id, s) in items {
                    // MF_SEPARATOR
                    AppendMenuW(all[i], if *id == 0 { 0x800 } else { 0 }, *id as usize, wz(s).as_ptr());
                }
                // MF_POPUP
                AppendMenuW(bar, 0x10, all[i] as usize, wz(BAR[i]).as_ptr());
            }
            self.menus.set(all);
            bar
        }
    }
    /// Where the last window was, a little further when another one is there now.
    fn place_window(&self, hidden: bool) {
        let h = self.hwnd.get();
        if hidden {
            unsafe { SetWindowPos(h, 0, -20_000, -20_000, 0, 0, 1 | 4 | 0x10) };
            return;
        }
        let Some(w) = self.prefs.borrow().window else { return };
        let mut r = RECT::new(w[0], w[1], w[2], w[3]);
        // still on a monitor (MONITOR_DEFAULTTONULL)?
        if r.w() < 200 || r.h() < 100 || unsafe { MonitorFromRect(&r, 0) } == 0 {
            return;
        }
        unsafe {
            let (cls, step) = (wz(CLASS), self.look.borrow().sc(26));
            let mut taken = vec![];
            let mut o = 0;
            loop {
                o = FindWindowExW(0, o, cls.as_ptr(), null());
                if o == 0 {
                    break;
                }
                if o != h {
                    taken.push(normal_place(o));
                }
            }
            while taken.iter().any(|t| (t.left, t.top) == (r.left, r.top)) {
                r = RECT::new(r.left + step, r.top + step, r.right + step, r.bottom + step);
            }
            let mut p: WINDOWPLACEMENT = std::mem::zeroed();
            p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
            p.rcNormalPosition = if MonitorFromRect(&r, 0) != 0 { r } else { RECT::new(w[0], w[1], w[2], w[3]) };
            SetWindowPlacement(h, &p); // showCmd 0: still hidden
        }
    }
    fn show(&self) {
        let max = self.prefs.borrow().maximized;
        unsafe { ShowWindow(self.hwnd.get(), if max { 3 } else { 5 }) };
        self.focus();
    }
    fn focus(&self) {
        if let Some(d) = self.doc() {
            unsafe { SetFocus(d.edit.get()) };
        }
    }

    // ---- state
    fn doc(&self) -> Option<Rc<Doc>> {
        self.docs.borrow().get(self.cur.get()).cloned()
    }
    fn by_edit(&self, h: HWND) -> Option<Rc<Doc>> {
        self.docs.borrow().iter().find(|d| d.edit.get() == h).cloned()
    }
    fn theme(&self) -> Theme {
        self.look.borrow().t
    }
    fn dark(&self) -> bool {
        self.theme().bg == DARK.bg
    }
    fn sc(&self, v: i32) -> i32 {
        self.look.borrow().sc(v)
    }
    /// The paper.
    fn paper(&self) -> u32 {
        if self.dark() { rgb(30, 30, 30) } else { rgb(255, 255, 255) }
    }
    /// The strip is there with tabs on, and while there are several.
    fn strip(&self) -> bool {
        self.prefs.borrow().tabs || self.docs.borrow().len() > 1
    }
    fn ask(&self, text: &str, buttons: &[&str]) -> usize {
        ask(self.hwnd.get(), self.theme(), text, buttons)
    }
    fn tell(&self, text: &str) {
        self.ask(text, &["OK"]);
    }

    fn new_font(&self) {
        let dpi = self.look.borrow().dpi;
        let f = {
            let p = self.prefs.borrow();
            let px = p.points as i64 * dpi as i64 * self.zoom.get() as i64 / 72_000;
            unsafe { CreateFontIndirectW(&logfont(&p, -(px.max(1) as i32))) }
        };
        let old = self.font.replace(f);
        for e in self.edits() {
            send(e, WM_SETFONT, f as usize, 1);
        }
        if old != 0 {
            unsafe { DeleteObject(old) };
        }
    }
    fn edits(&self) -> Vec<HWND> {
        self.docs.borrow().iter().map(|d| d.edit.get()).filter(|e| *e != 0).collect()
    }
    fn new_colors(&self) {
        let old = self.back.replace(unsafe { CreateSolidBrush(self.paper()) });
        if old != 0 {
            unsafe { DeleteObject(old) };
        }
        gui::title_theme(self.hwnd.get(), &self.theme());
        for e in self.edits() {
            dark_control(e, self.dark(), "DarkMode_Explorer");
        }
        unsafe {
            DrawMenuBar(self.hwnd.get());
            InvalidateRect(self.hwnd.get(), null(), 0);
        }
    }
    fn save_prefs(&self) {
        if self.hidden {
            return;
        }
        let p = self.prefs.borrow().clone();
        let page = self.page.borrow().clone();
        let b = |v: bool| (v as u8).to_string();
        let four = |v: [i32; 4]| v.map(|n| n.to_string()).join(",");
        // Rusty Explorer may have changed it since
        let tabs = gui::load_settings(DATA).into_iter().find(|k| k.0 == "tabs").map_or(b(p.tabs), |k| k.1);
        gui::save_settings(
            DATA,
            &[
                ("tabs", tabs),
                ("wrap", b(p.wrap)),
                ("status", b(p.status)),
                ("font", p.face),
                ("points", p.points.to_string()),
                ("weight", p.weight.to_string()),
                ("italic", b(p.italic)),
                ("window", p.window.map_or(String::new(), four)),
                ("maximized", b(p.maximized)),
                ("match_case", b(p.case)),
                ("wrap_around", b(p.around)),
                ("header", page.header),
                ("footer", page.footer),
                ("margins", four(page.margins)),
            ],
        );
    }

    // ---- documents
    /// A text control with the text of a document.
    fn make_edit(&self, d: &Doc) {
        let wrap = self.prefs.borrow().wrap;
        unsafe {
            // WS_CHILD | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_NOHIDESEL, and without wrapping WS_HSCROLL | ES_AUTOHSCROLL
            let style = 0x4020_0000 | 4 | 0x40 | 0x100 | if wrap { 0 } else { 0x0010_0080 };
            let e = CreateWindowExW(0x10, wz("EDIT").as_ptr(), null(), style, 0, 0, 10, 10, self.hwnd.get(), 15, GetModuleHandleW(null()), null_mut());
            d.edit.set(e);
            send(e, EM_SETLIMITTEXT, 0, 0);
            // ES_EX_ALLOWEOL_CR | ES_EX_ALLOWEOL_LF
            send(e, EM_SETEXTENDEDSTYLE, 3, 3);
            let any = send(e, EM_GETEXTENDEDSTYLE, 0, 0) & 3 == 3;
            self.any_eol.set(any);
            send(e, WM_SETFONT, self.font.get() as usize, 0);
            dark_control(e, self.dark(), "DarkMode_Explorer");
            let mut text = d.hist.borrow().text.clone();
            if any {
                // EC_ENDOFLINE_CRLF, CR, LF: what Enter types
                send(e, EM_SETENDOFLINE, d.eol.get() as usize + 1, 0);
            } else if text.contains(&10) || text.contains(&13) {
                let same = text::with_eol(&text, Eol::Crlf);
                if same != text {
                    // the history starts here: nothing was changed yet
                    let was = d.modified();
                    *d.hist.borrow_mut() = History::new(same.clone(), !was);
                    text = same;
                }
            }
            text.push(0);
            SetWindowTextW(e, text.as_ptr());
            self.edit_proc.set(SetWindowLongPtrW(e, -4, edit_proc as *const () as isize));
        }
        // what the control has is what counts
        let same = with_text(d.edit.get(), |t| *t == d.hist.borrow().text[..]);
        if !same {
            let now = with_text(d.edit.get(), |t| t.to_vec());
            d.hist.borrow_mut().reset(now);
            d.lossy.set(true);
        }
    }
    fn add(&self, d: Rc<Doc>) {
        self.make_edit(&d);
        self.docs.borrow_mut().push(d);
        let last = self.docs.borrow().len() - 1;
        self.go(last);
    }
    fn go(&self, i: usize) {
        let docs = self.docs.borrow().clone();
        if i >= docs.len() {
            return;
        }
        self.cur.set(i);
        self.layout();
        unsafe {
            ShowWindow(docs[i].edit.get(), 5);
            for (j, d) in docs.iter().enumerate() {
                if j != i {
                    ShowWindow(d.edit.get(), 0);
                }
            }
        }
        if self.find_window() == 0 {
            self.focus();
        }
        docs[i].at.set((usize::MAX, 0));
        self.caret(&docs[i]);
        self.title();
    }
    fn title(&self) {
        let Some(d) = self.doc() else { return };
        set_text(self.hwnd.get(), &format!("{}{} - {NAME}", if d.modified() { "*" } else { "" }, d.name()));
        self.repaint_bars();
    }
    fn layout(&self) {
        let r = client_rect(self.hwnd.get());
        let (top, bottom) = self.bars();
        if let Some(d) = self.doc() {
            unsafe { MoveWindow(d.edit.get(), 0, top, r.right, (r.bottom - top - bottom).max(0), 1) };
        }
        self.repaint_bars();
    }
    /// Heights of the tab strip and the status bar.
    fn bars(&self) -> (i32, i32) {
        (if self.strip() { self.sc(34) } else { 0 }, if self.prefs.borrow().status { self.sc(24) } else { 0 })
    }
    fn repaint_bars(&self) {
        let r = client_rect(self.hwnd.get());
        let (top, bottom) = self.bars();
        unsafe {
            for b in [RECT::new(0, 0, r.right, top), RECT::new(0, r.bottom - bottom, r.right, r.bottom)] {
                InvalidateRect(self.hwnd.get(), &b, 0);
            }
        }
    }
    /// The caret or the selection may have moved.
    fn caret(&self, d: &Doc) {
        let at = selection(d.edit.get());
        if d.at.replace(at) == at {
            return;
        }
        let place = d.hist.borrow_mut().place(at.0);
        if d.place.replace(place) != place {
            self.repaint_bars();
        }
    }
    /// The text of the control was changed.
    fn changed(&self, d: &Doc) {
        if d.applying.get() {
            return;
        }
        let was = d.modified();
        let caret = selection(d.edit.get()).1;
        with_text(d.edit.get(), |t| d.hist.borrow_mut().sync(t, d.before.get(), caret));
        d.before.set(caret);
        if d.modified() != was {
            self.title();
        }
        self.caret(d);
    }
    fn undo(&self, back: bool) {
        let Some(d) = self.doc() else { return };
        let was = d.modified();
        let step = if back { d.hist.borrow_mut().undo() } else { d.hist.borrow_mut().redo() };
        let Some(s) = step else { return };
        d.applying.set(true);
        let e = d.edit.get();
        send(e, EM_SETSEL, s.at, (s.at + s.old.len()) as isize);
        replace_selection(e, &s.new);
        d.applying.set(false);
        // never let the two drift apart
        let len = unsafe { GetWindowTextLengthW(e) } as usize;
        if len != d.hist.borrow().text.len() {
            let now = with_text(e, |t| t.to_vec());
            d.hist.borrow_mut().reset(now);
        }
        select(e, s.at, s.at + s.new.len());
        if s.new.len() <= 2 {
            select(e, s.at + s.new.len(), s.at + s.new.len());
        }
        d.at.set((usize::MAX, 0));
        self.caret(&d);
        if d.modified() != was {
            self.title();
        }
    }
    /// Close a tab, or with the last one the window. False: the user cancelled.
    fn close_tab(&self, i: usize) -> bool {
        if self.docs.borrow().len() < 2 {
            return self.close();
        }
        if !self.may_lose(i) {
            return false;
        }
        let d = self.docs.borrow_mut().remove(i);
        let cur = self.cur.get();
        let left = self.docs.borrow().len();
        let next = if cur > i { cur - 1 } else { cur };
        self.go(next.min(left - 1));
        unsafe { gui::DestroyWindow(d.edit.get()) };
        self.layout();
        true
    }
    fn close(&self) -> bool {
        for i in 0..self.docs.borrow().len() {
            if !self.may_lose(i) {
                return false;
            }
        }
        let h = self.hwnd.get();
        let w = normal_place(h);
        let max = unsafe { GetWindowLongPtrW(h, -16) } & 0x0100_0000 != 0;
        {
            let mut p = self.prefs.borrow_mut();
            p.window = Some([w.left, w.top, w.right, w.bottom]);
            p.maximized = max;
        }
        self.save_prefs();
        unsafe { gui::DestroyWindow(h) };
        true
    }
    /// Before a text goes away: ask to save it. True: go on.
    fn may_lose(&self, i: usize) -> bool {
        let Some(d) = self.docs.borrow().get(i).cloned() else { return true };
        // an empty text without a file is nothing to save
        if !d.modified() || (d.path.borrow().is_none() && d.hist.borrow().text.is_empty()) {
            return true;
        }
        if i != self.cur.get() {
            self.go(i);
        }
        let name = d.path.borrow().as_ref().map_or(UNTITLED.to_string(), |p| p.to_string_lossy().into_owned());
        match self.ask(&tf!("Do you want to save changes to {0}?", name), &["&Save", "Do&n't Save", tr!("Cancel")]) {
            0 => self.save(&d, false),
            1 => true,
            _ => false,
        }
    }

    // ---- files
    /// A file of the command line; false when the user cancelled.
    fn open_arg(&self, f: &Path, enc: Option<Enc>) -> bool {
        let mut f = f.to_path_buf();
        if !f.exists() {
            if f.extension().is_none() {
                let mut n = f.clone().into_os_string();
                n.push(".txt");
                f = n.into();
            }
            if !f.exists() {
                match self.ask(&tf!("Cannot find the {0} file.\n\nDo you want to create a new file?", f.to_string_lossy()), &["&Yes", "&No", tr!("Cancel")]) {
                    0 => {
                        if let Err(e) = std::fs::OpenOptions::new().write(true).create_new(true).open(&f) {
                            self.tell(&why(&f, &e));
                            return true;
                        }
                    }
                    1 => return true,
                    _ => return false,
                }
            }
        }
        self.open(&f, enc);
        true
    }
    fn open(&self, f: &Path, enc: Option<Enc>) {
        // it is open already
        let there = self.docs.borrow().iter().position(|d| d.path.borrow().as_ref().is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(f.as_os_str())));
        let tabs = self.prefs.borrow().tabs;
        if let (Some(i), true, None) = (there, tabs, enc) {
            return self.go(i);
        }
        unsafe { SetCursor(LoadCursorW(0, 32514)) };
        match read(f, enc) {
            Ok(t) => self.take(Doc::new(t, Some(f.to_path_buf()))),
            Err(e) => self.tell(&e),
        }
    }
    /// Show a document: in a tab of its own, or in the place of the one there is.
    fn take(&self, d: Rc<Doc>) {
        let (cur, free) = (self.cur.get(), self.doc().is_some_and(|d| d.unused()));
        if self.prefs.borrow().tabs && !free {
            return self.add(d);
        }
        self.make_edit(&d);
        let old = std::mem::replace(&mut self.docs.borrow_mut()[cur], d);
        self.go(cur);
        unsafe { gui::DestroyWindow(old.edit.get()) };
    }
    fn open_dialog(&self) {
        if !self.prefs.borrow().tabs && !self.may_lose(self.cur.get()) {
            return;
        }
        let list: Vec<&str> = ["Auto-Detect"].into_iter().chain(Enc::ALL.map(|e| e.name())).collect();
        let folder = self.doc().and_then(|d| d.path.borrow().as_ref().and_then(|p| p.parent().map(Path::to_path_buf)));
        match file_dialog(self.hwnd.get(), false, folder.as_deref(), "", &list, 0) {
            Ok(Some((f, e))) => self.open(&f, e.checked_sub(1).map(|i| Enc::ALL[i])),
            Ok(None) => {}
            Err(e) => self.tell(&e),
        }
    }
    /// False when it wasn't saved.
    fn save(&self, d: &Rc<Doc>, choose: bool) -> bool {
        let known = d.path.borrow().clone();
        let (path, enc) = match known.filter(|_| !choose) {
            Some(p) => (p, d.enc.get()),
            None => {
                let (folder, name) = d.path.borrow().as_ref().map_or((None, String::new()), |p| (p.parent().map(Path::to_path_buf), d.name()));
                let list = Enc::ALL.map(|e| e.name());
                match file_dialog(self.hwnd.get(), true, folder.as_deref(), &name, &list, d.enc.get() as usize) {
                    Ok(Some((f, e))) => (f, Enc::ALL[e]),
                    Ok(None) => return false,
                    Err(e) => {
                        self.tell(&e);
                        return false;
                    }
                }
            }
        };
        let same = d.path.borrow().as_ref() == Some(&path);
        if d.lossy.get() && same && self.ask(&tf!("{0} has data that isn't text, and Rusty Notepad can't keep it: saving would damage the file.\n\nSave it anyway?", d.name()), &[tr!("&Save anyway"), tr!("Cancel")]) != 0 {
            return false;
        }
        // from the control, so that what is on the screen is what is saved
        let mut t = with_text(d.edit.get(), |t| t.to_vec());
        if !self.any_eol.get() {
            t = text::with_eol(&t, d.eol.get());
        }
        let (bytes, lost) = text::encode(&t, enc);
        if lost && self.ask(&tf!("Some characters of this text don't exist in {0}, and will be lost. To keep them, choose a UTF-8 or UTF-16 encoding in Save As.\n\nSave it anyway?", enc.name()), &[tr!("&Save anyway"), tr!("Cancel")]) != 0 {
            return false;
        }
        if let Err(e) = write(&path, &bytes) {
            self.tell(&why(&path, &e));
            return false;
        }
        *d.path.borrow_mut() = Some(path);
        d.enc.set(enc);
        d.lossy.set(false);
        d.hist.borrow_mut().set_saved();
        self.title();
        true
    }
    /// A file that starts with .LOG gets the time at its end each time it is opened.
    fn log_stamp(&self) {
        let Some(d) = self.doc() else { return };
        let log = {
            let h = d.hist.borrow();
            let w: Vec<u16> = ".LOG".encode_utf16().collect();
            h.text.starts_with(&w) && h.text.get(4).is_none_or(|c| *c == 13 || *c == 10)
        };
        if log && d.path.borrow().is_some() {
            let end = d.hist.borrow().text.len();
            select(d.edit.get(), end, end);
            let eol = self.eol(&d);
            let (time, date, _) = now();
            let s: Vec<u16> = eol.iter().copied().chain(format!("{time} {date}").encode_utf16()).chain(eol.iter().copied()).collect();
            replace_selection(d.edit.get(), &s);
        }
    }
    fn eol(&self, d: &Doc) -> &'static [u16] {
        if self.any_eol.get() { d.eol.get().chars() } else { Eol::Crlf.chars() }
    }

    // ---- printing
    fn print(&self) {
        let Some(d) = self.doc() else { return };
        let (text, (a, b)) = (d.hist.borrow().text.clone(), selection(d.edit.get()));
        let (font, points) = {
            let p = self.prefs.borrow();
            (logfont(&p, 0), p.points)
        };
        let mut page = self.page.borrow().clone();
        let selected = text.get(a..b).unwrap_or_default();
        let r = print::print(self.hwnd.get(), &mut page, &Job { name: &d.name(), text: &text, selected, font, points }, To::Ask);
        *self.page.borrow_mut() = page;
        if let Err(e) = r {
            self.tell(&e);
        }
    }

    // ---- finding
    fn find_dialog(&'static self, replace: bool) {
        let open = self.find_window();
        if open != 0 {
            unsafe { gui::DestroyWindow(open) };
        }
        if let Some(d) = self.doc() {
            // the selected words, when they are in one line
            let (a, b) = selection(d.edit.get());
            let h = d.hist.borrow();
            if let Some(s) = h.text.get(a..b).filter(|s| !s.is_empty() && s.len() <= 256 && !s.contains(&13) && !s.contains(&10)) {
                self.finding.borrow_mut().0 = s.to_vec();
            }
        }
        const WHAT: i32 = 10;
        const WITH: i32 = 11;
        const ONE: i32 = 12;
        const EACH: i32 = 13;
        const CASE: i32 = 14;
        const AROUND: i32 = 15;
        const UP: i32 = 16;
        const DOWN: i32 = 17;
        let on = move |f: &Form, id: i32, code: u32| {
            if matches!(id, WHAT | WITH) {
                // EN_CHANGE
                if code == 0x300 {
                    let what = f.field(WHAT);
                    for b in [OK, ONE, EACH] {
                        f.enable(b, !what.is_empty());
                    }
                    let mut g = self.finding.borrow_mut();
                    g.0 = what;
                    if replace {
                        g.1 = f.field(WITH);
                    }
                }
                return;
            }
            if code != 0 {
                return;
            }
            {
                let mut p = self.prefs.borrow_mut();
                (p.case, p.around) = (f.checked(CASE), f.checked(AROUND));
            }
            self.down.set(replace || f.checked(DOWN));
            match id {
                OK => self.find_next(self.down.get(), f.hwnd),
                ONE => self.replace_one(f.hwnd),
                EACH => self.replace_all(f.hwnd),
                _ => {}
            }
        };
        let f = Form::new(self.hwnd.get(), if replace { tr!("Replace") } else { tr!("Find") }, 400, if replace { 156 } else { 116 }, self.theme(), Box::new(on));
        let g = self.finding.borrow().clone();
        let (what, with) = (String::from_utf16_lossy(&g.0), String::from_utf16_lossy(&g.1));
        let (case, around) = {
            let p = self.prefs.borrow();
            (p.case, p.around)
        };
        f.label(tr!("Fi&nd what:"), (12, 15, 84, 20));
        f.edit(WHAT, &what, false, (98, 12, 192, 23));
        if replace {
            f.label(tr!("Re&place with:"), (12, 43, 84, 20));
            f.edit(WITH, &with, false, (98, 40, 192, 23));
        }
        f.button(OK, tr!("&Find Next"), true, (302, 11, 86, 25));
        if replace {
            f.button(ONE, "&Replace", false, (302, 41, 86, 25));
            f.button(EACH, "Replace &All", false, (302, 71, 86, 25));
        }
        f.button(CANCEL, tr!("Cancel"), false, (302, if replace { 101 } else { 41 }, 86, 25));
        let y = if replace { 92 } else { 58 };
        f.check(CASE, "Match &case", case, false, true, (12, y, 130, 22));
        f.check(AROUND, tr!("&Wrap around"), around, false, false, (12, y + 24, 130, 22));
        if !replace {
            let down = self.down.get();
            f.check(UP, "&Up", !down, true, true, (160, y, 60, 22));
            f.check(DOWN, "&Down", down, true, false, (160, y + 24, 80, 22));
        }
        for b in [OK, ONE, EACH] {
            f.enable(b, !what.is_empty());
        }
        self.find.set(f.hwnd);
        f.show(WHAT);
    }
    /// The Find or Replace window, while it is open.
    fn find_window(&self) -> HWND {
        let f = self.find.get();
        if f != 0 && unsafe { IsWindow(f) } == 0 {
            self.find.set(0);
        }
        self.find.get()
    }
    fn finder(&self) -> Option<Finder> {
        let g = self.finding.borrow();
        (!g.0.is_empty()).then(|| Finder::new(&g.0, self.prefs.borrow().case))
    }
    /// `asked`: the window that wants to know.
    fn find_next(&'static self, down: bool, asked: HWND) {
        let Some(d) = self.doc() else { return };
        let Some(f) = self.finder() else { return self.find_dialog(false) };
        let (a, b) = selection(d.edit.get());
        let around = self.prefs.borrow().around;
        let found = {
            let h = d.hist.borrow();
            let t = &h.text;
            if down {
                f.next(t, b).or_else(|| around.then(|| f.next(t, 0)).flatten())
            } else {
                f.previous(t, a).or_else(|| around.then(|| f.previous(t, t.len())).flatten())
            }
        };
        match found {
            Some(i) => {
                select(d.edit.get(), i, i + f.len());
                self.caret(&d);
            }
            None => {
                let what = String::from_utf16_lossy(&self.finding.borrow().0);
                ask(asked, self.theme(), &tf!("Cannot find \"{0}\"", what), &["OK"]);
            }
        }
    }
    fn replace_one(&'static self, asked: HWND) {
        let (Some(d), Some(f)) = (self.doc(), self.finder()) else { return };
        let (a, b) = selection(d.edit.get());
        let is = b - a == f.len() && f.is_at(&d.hist.borrow().text, a);
        if is {
            let with = self.finding.borrow().1.clone();
            d.before.set(a);
            replace_selection(d.edit.get(), &with);
        }
        self.find_next(true, asked);
    }
    fn replace_all(&self, asked: HWND) {
        let (Some(d), Some(f)) = (self.doc(), self.finder()) else { return };
        let with = self.finding.borrow().1.clone();
        let r = f.replace_all(&d.hist.borrow().text, &with);
        let Some((a, b, new, _)) = r else {
            let what = String::from_utf16_lossy(&self.finding.borrow().0);
            ask(asked, self.theme(), &tf!("Cannot find \"{0}\"", what), &["OK"]);
            return;
        };
        let e = d.edit.get();
        // one change, so one undo
        send(e, EM_SETSEL, a, b as isize);
        d.before.set(a);
        replace_selection(e, &new);
        select(e, a, a);
        self.caret(&d);
    }
    fn go_to(&self) {
        let Some(d) = self.doc() else { return };
        let line = d.place.get().0 + 1;
        let answer = Rc::new(Cell::new(0usize));
        let out = answer.clone();
        let f = Form::new(self.hwnd.get(), tr!("Go To Line"), 260, 104, self.theme(), Box::new(move |f, id, _| {
            if id == OK {
                out.set(String::from_utf16_lossy(&f.field(10)).trim().parse().unwrap_or(usize::MAX));
                f.close(OK);
            }
        }));
        f.label(tr!("&Line number:"), (12, 12, 230, 20));
        f.edit(10, &line.to_string(), true, (12, 32, 236, 23));
        f.button(OK, tr!("Go To"), true, (68, 68, 86, 25));
        f.button(CANCEL, tr!("Cancel"), false, (162, 68, 86, 25));
        f.show(10);
        if f.wait() == OK {
            let at = text::nth_line(&d.hist.borrow().text, answer.get().max(1) - 1);
            match at {
                Some(i) => {
                    select(d.edit.get(), i, i);
                    self.caret(&d);
                }
                None => self.tell(tr!("The line number is beyond the total number of lines")),
            }
        }
        self.focus();
    }

    // ---- commands
    fn act(&'static self, id: u16) {
        let Some(d) = self.doc() else { return };
        let e = d.edit.get();
        let tabs = self.prefs.borrow().tabs;
        match id {
            cmd::NEW if tabs => self.add(Doc::empty()),
            cmd::NEW => {
                if self.may_lose(self.cur.get()) {
                    self.take(Doc::empty());
                }
            }
            cmd::NEW_WINDOW => new_window(None),
            cmd::OPEN => {
                self.open_dialog();
                self.log_stamp_if_new(&d);
            }
            cmd::SAVE => {
                self.save(&d, false);
            }
            cmd::SAVE_AS => {
                self.save(&d, true);
            }
            cmd::PAGE_SETUP => {
                let mut page = self.page.borrow().clone();
                print::setup(self.hwnd.get(), &mut page);
                *self.page.borrow_mut() = page;
            }
            cmd::PRINT => self.print(),
            cmd::EXIT => {
                self.close();
            }
            cmd::CLOSE_TAB => {
                self.close_tab(self.cur.get());
            }
            cmd::UNDO => self.undo(true),
            cmd::REDO => self.undo(false),
            cmd::CUT => {
                send(e, 0x300, 0, 0);
            }
            cmd::COPY => {
                send(e, 0x301, 0, 0);
            }
            cmd::PASTE => {
                send(e, WM_PASTE, 0, 0);
            }
            cmd::DELETE => {
                send(e, 0x303, 0, 0);
            }
            cmd::SEARCH_WEB => {
                let (a, b) = selection(e);
                let q = String::from_utf16_lossy(d.hist.borrow().text.get(a..b.min(a + 500)).unwrap_or_default());
                if !q.trim().is_empty() {
                    let q: String = q.trim().bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
                    open_url(self.hwnd.get(), &format!("https://www.bing.com/search?q={q}"));
                }
            }
            cmd::FIND => self.find_dialog(false),
            cmd::REPLACE => self.find_dialog(true),
            cmd::FIND_NEXT => self.find_next(true, self.hwnd.get()),
            cmd::FIND_PREVIOUS => self.find_next(false, self.hwnd.get()),
            cmd::GO_TO => self.go_to(),
            cmd::SELECT_ALL => {
                send(e, EM_SETSEL, 0, -1);
                self.caret(&d);
            }
            cmd::TIME_DATE => {
                let (time, date, _) = now();
                d.before.set(selection(e).0);
                replace_selection(e, &format!("{time} {date}").encode_utf16().collect::<Vec<_>>());
            }
            cmd::WRAP => {
                {
                    let mut p = self.prefs.borrow_mut();
                    p.wrap = !p.wrap;
                }
                self.remake_edits();
                self.save_prefs();
            }
            cmd::FONT => self.choose_font(),
            cmd::ZOOM_IN => self.set_zoom(self.zoom.get() + 10),
            cmd::ZOOM_OUT => self.set_zoom(self.zoom.get() - 10),
            cmd::ZOOM_RESET => self.set_zoom(100),
            cmd::STATUS => {
                {
                    let mut p = self.prefs.borrow_mut();
                    p.status = !p.status;
                }
                self.layout();
                self.save_prefs();
            }
            cmd::TABS => {
                // in the file first: save_prefs keeps what is there
                let on = !tabs;
                let mut all: Vec<(String, String)> = gui::load_settings(DATA).into_iter().filter(|k| k.0 != "tabs").collect();
                all.push(("tabs".into(), (on as u8).to_string()));
                gui::save_settings(DATA, &all.iter().map(|(k, v)| (k.as_str(), v.clone())).collect::<Vec<_>>());
                self.set_tabs(on);
                // the other windows
                unsafe { gui::PostMessageW(0xFFFF, settings_message(), 0, 0) };
            }
            cmd::HELP => self.tell(HELP),
            cmd::ABOUT => self.tell(concat!("Rusty Notepad ", env!("CARGO_PKG_VERSION"), "\n\nThe classic Notepad, part of Rustify My Windows. Written in Rust, with no external crates.")),
            cmd::NEXT_TAB | cmd::PREVIOUS_TAB => {
                let n = self.docs.borrow().len();
                self.go((self.cur.get() + if id == cmd::NEXT_TAB { 1 } else { n - 1 }) % n);
            }
            _ => {}
        }
    }
    /// A log opened with the dialog gets its time too.
    fn log_stamp_if_new(&self, before: &Rc<Doc>) {
        if self.doc().is_some_and(|d| !Rc::ptr_eq(&d, before) && !d.modified()) {
            self.log_stamp();
        }
    }
    /// The switches of the Control Panel's page.
    fn reload(&self) {
        let new = load().0;
        self.set_tabs(new.tabs);
        let (wrap, status) = {
            let mut p = self.prefs.borrow_mut();
            (p.case, p.around) = (new.case, new.around);
            (std::mem::replace(&mut p.wrap, new.wrap) != new.wrap, std::mem::replace(&mut p.status, new.status) != new.status)
        };
        if wrap {
            self.remake_edits();
        }
        if status {
            self.layout();
        }
    }
    fn set_tabs(&self, on: bool) {
        if self.prefs.borrow().tabs == on {
            return;
        }
        self.prefs.borrow_mut().tabs = on;
        unsafe {
            SetMenu(self.hwnd.get(), self.menu());
            DrawMenuBar(self.hwnd.get());
        }
        self.layout();
    }
    fn set_zoom(&self, z: i32) {
        let z = z.clamp(10, 500);
        if self.zoom.replace(z) != z {
            self.new_font();
            self.repaint_bars();
        }
    }
    /// Wrapping is decided when the control is made.
    fn remake_edits(&self) {
        for d in self.docs.borrow().clone() {
            let old = d.edit.get();
            let (a, b) = selection(old);
            self.make_edit(&d);
            send(d.edit.get(), EM_SETSEL, a, b as isize);
            unsafe { gui::DestroyWindow(old) };
        }
        self.go(self.cur.get());
        if let Some(d) = self.doc() {
            // the caret in the middle of the window
            let e = d.edit.get();
            let line = send(e, EM_LINEFROMCHAR, d.at.get().0, 0);
            let first = send(e, EM_GETFIRSTVISIBLELINE, 0, 0);
            send(e, EM_LINESCROLL, 0, line - first - 8);
        }
    }
    fn choose_font(&self) {
        let dpi = unsafe { GetDpiForSystem() } as i32;
        let mut lf = {
            let p = self.prefs.borrow();
            logfont(&p, -(p.points * dpi / 720))
        };
        let mut c: CHOOSEFONTW = unsafe { std::mem::zeroed() };
        c.lStructSize = std::mem::size_of::<CHOOSEFONTW>() as u32;
        c.hwndOwner = self.hwnd.get();
        c.lpLogFont = &mut lf;
        // CF_SCREENFONTS | CF_INITTOLOGFONTSTRUCT | CF_NOVERTFONTS
        c.Flags = 0x1 | 0x40 | 0x0100_0000;
        if unsafe { ChooseFontW(&mut c) } == 0 {
            return;
        }
        {
            let mut p = self.prefs.borrow_mut();
            let n = lf.lfFaceName.iter().position(|c| *c == 0).unwrap_or(32);
            p.face = String::from_utf16_lossy(&lf.lfFaceName[..n]);
            p.points = c.iPointSize.clamp(10, 7200);
            p.weight = lf.lfWeight.clamp(100, 900);
            p.italic = lf.lfItalic != 0;
        }
        self.new_font();
        self.save_prefs();
    }
    /// A menu opens: what can be done now.
    fn update_menu(&self, m: HANDLE) {
        let Some(d) = self.doc() else { return };
        let on = |id: u16, yes: bool| unsafe {
            EnableMenuItem(m, id as u32, !yes as u32);
        };
        let check = |id: u16, yes: bool| unsafe {
            CheckMenuItem(m, id as u32, if yes { 8 } else { 0 });
        };
        let menus = self.menus.get();
        if m == menus[1] {
            let (a, b) = selection(d.edit.get());
            let some = !d.hist.borrow().text.is_empty();
            on(cmd::UNDO, d.hist.borrow().can_undo());
            on(cmd::REDO, d.hist.borrow().can_redo());
            for id in [cmd::CUT, cmd::COPY, cmd::DELETE, cmd::SEARCH_WEB] {
                on(id, a != b);
            }
            for id in [cmd::FIND, cmd::FIND_NEXT, cmd::FIND_PREVIOUS, cmd::REPLACE] {
                on(id, some);
            }
        } else if m == menus[2] {
            check(cmd::WRAP, self.prefs.borrow().wrap);
        } else if m == menus[3] {
            check(cmd::STATUS, self.prefs.borrow().status);
            check(cmd::TABS, self.prefs.borrow().tabs);
        }
    }

    // ---- the tab strip
    /// The tabs from left to right, and the button for a new one.
    fn tab_rects(&self) -> (Vec<RECT>, RECT) {
        let r = client_rect(self.hwnd.get());
        let (n, h, add) = (self.docs.borrow().len() as i32, self.sc(34), self.sc(34));
        let w = ((r.right - add - self.sc(6)) / n.max(1)).clamp(self.sc(48), self.sc(210));
        // more than fit: the current one stays in sight
        let room = ((r.right - add - self.sc(6)) / w).max(1);
        let first = (self.cur.get() as i32 - room + 1).max(0);
        let top = self.sc(5);
        let tabs = (0..n).map(|i| RECT::new(self.sc(6) + (i - first) * w, top, self.sc(6) + (i - first + 1) * w, h)).collect::<Vec<_>>();
        let x = (self.sc(6) + (n - first).min(room) * w).min(r.right - add);
        (tabs, RECT::new(x + self.sc(2), top + self.sc(2), x + add - self.sc(4), h - self.sc(3)))
    }
    fn cross(&self, t: &RECT) -> RECT {
        let (s, m) = (self.sc(20), (t.top + t.bottom) / 2);
        RECT::new(t.right - s - self.sc(6), m - s / 2, t.right - self.sc(6), m + s / 2)
    }
    fn hit(&self, x: i32, y: i32) -> Hot {
        if !self.strip() || y < 0 || y >= self.bars().0 {
            return Hot::None;
        }
        let (tabs, add) = self.tab_rects();
        if add.contains(x, y) {
            return Hot::Add;
        }
        match tabs.iter().position(|t| t.contains(x, y)) {
            Some(i) if self.cross(&tabs[i]).contains(x, y) => Hot::Close(i),
            Some(i) => Hot::Tab(i),
            None => Hot::None,
        }
    }
    fn set_hot(&self, h: Hot) {
        if self.hot.get() != h {
            self.hot.set(h);
            self.repaint_bars();
        }
    }
    fn draw_strip(&self, dc: HDC, w: i32, h: i32) {
        let t = self.theme();
        let l = self.look.borrow();
        let ground = if self.dark() { rgb(20, 20, 20) } else { rgb(226, 226, 226) };
        fill(dc, &RECT::new(0, 0, w, h), ground);
        let (tabs, add) = self.tab_rects();
        let docs = self.docs.borrow();
        for (i, (r, d)) in tabs.iter().zip(docs.iter()).enumerate() {
            let hot = matches!(self.hot.get(), Hot::Tab(j) | Hot::Close(j) if j == i);
            let current = i == self.cur.get();
            if current {
                fill(dc, r, self.paper());
                fill(dc, &RECT::new(r.left, r.top, r.right, r.top + l.sc(2)), t.accent);
            } else if hot {
                fill(dc, r, t.hover);
            }
            let x = self.cross(r);
            let cross = (current || hot) && r.w() > l.sc(70);
            let name = RECT::new(r.left + l.sc(10), r.top, if cross { x.left } else { r.right - l.sc(6) }, r.bottom);
            let label = format!("{}{}", if d.modified() { "*" } else { "" }, d.name());
            gui::text(dc, &name, &label, l.font(12, 400), if current { t.text } else { t.muted }, gui::DT_SINGLELINE | gui::DT_VCENTER | gui::DT_END_ELLIPSIS);
            if cross {
                if self.hot.get() == Hot::Close(i) {
                    gui::round_rect(dc, &x, l.sc(3), t.press);
                }
                gui::text(dc, &x, "\u{E8BB}", l.icons(9), t.text, gui::CENTER);
            }
        }
        // under the last tab when there are more than fit
        fill(dc, &RECT::new(add.left - l.sc(2), 0, w, h), ground);
        if self.hot.get() == Hot::Add {
            gui::round_rect(dc, &add, l.sc(3), t.hover);
        }
        gui::text(dc, &add, "\u{E710}", l.icons(11), t.text, gui::CENTER);
    }
    fn draw_status(&self, dc: HDC, w: i32, h: i32) {
        let t = self.theme();
        let l = self.look.borrow();
        fill(dc, &RECT::new(0, 0, w, h), t.bg);
        let line = if self.dark() { rgb(56, 56, 56) } else { rgb(215, 215, 215) };
        fill(dc, &RECT::new(0, 0, w, 1), line);
        let Some(d) = self.doc() else { return };
        let (row, col) = d.place.get();
        let mut right = w;
        // from the right; the first one takes what is left, as in the old Notepad
        for (s, width) in [(d.enc.get().name().to_string(), 118), (d.eol.get().name().to_string(), 124), (format!("{}%", self.zoom.get()), 56), (tf!("Ln {0}, Col {1}", row + 1, col + 1), 146)] {
            let left = right - l.sc(width);
            fill(dc, &RECT::new(left, l.sc(4), left + 1, h - l.sc(4)), line);
            gui::text(dc, &RECT::new(left + l.sc(8), 1, right, h), &s, l.font(12, 400), t.text, gui::DT_SINGLELINE | gui::DT_VCENTER | gui::DT_END_ELLIPSIS);
            right = left;
        }
    }
    fn paint(&self) {
        unsafe {
            let h = self.hwnd.get();
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            let r = client_rect(h);
            let (top, bottom) = self.bars();
            let band = |y: i32, height: i32, draw: &dyn Fn(HDC, i32, i32)| {
                if height <= 0 || r.right <= 0 || ps.rcPaint.bottom <= y || ps.rcPaint.top >= y + height {
                    return;
                }
                let mem = CreateCompatibleDC(dc);
                let bmp = CreateCompatibleBitmap(dc, r.right, height);
                let old = SelectObject(mem, bmp);
                draw(mem, r.right, height);
                BitBlt(dc, 0, y, r.right, height, mem, 0, 0, 0x00CC_0020);
                SelectObject(mem, old);
                DeleteObject(bmp);
                DeleteDC(mem);
            };
            band(0, top, &|dc, w, h| self.draw_strip(dc, w, h));
            band(r.bottom - bottom, bottom, &|dc, w, h| self.draw_status(dc, w, h));
            EndPaint(h, &ps);
        }
    }
    /// The line Windows draws under the menu bar is light: over it.
    fn menu_line(&self) {
        if !self.dark() {
            return;
        }
        let h = self.hwnd.get();
        let Some(b) = menu_bar(h) else { return };
        unsafe {
            let dc = GetWindowDC(h);
            fill(dc, &RECT::new(b.left, b.bottom, b.right, b.bottom + 1), self.theme().bg);
            ReleaseDC(h, dc);
        }
    }

    fn message(&'static self, h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match m {
            WM_COMMAND => {
                let (id, code) = (wp as u16, (wp >> 16) as u32);
                if lp != 0 {
                    // EN_CHANGE
                    if let (0x300, Some(d)) = (code, self.by_edit(lp)) {
                        self.changed(&d);
                    } else if matches!(code, 0x500 | 0x501) {
                        // EN_ERRSPACE, EN_MAXTEXT
                        self.tell(tr!("The text is too large for Rusty Notepad."));
                    }
                    return Some(0);
                }
                self.act(id);
                Some(0)
            }
            WM_INITMENUPOPUP => {
                self.update_menu(wp as HANDLE);
                None
            }
            WM_CTLCOLOREDIT => {
                let t = self.theme();
                unsafe {
                    SetTextColor(wp as HDC, if self.dark() { t.text } else { 0 });
                    SetBkColor(wp as HDC, self.paper());
                }
                Some(self.back.get())
            }
            gui::WM_ERASEBKGND => Some(1),
            gui::WM_PAINT => {
                self.paint();
                Some(0)
            }
            gui::WM_SIZE => {
                if wp != 1 {
                    self.layout();
                }
                Some(0)
            }
            WM_SETFOCUS => {
                self.focus();
                Some(0)
            }
            gui::WM_GETMINMAXINFO => {
                unsafe { (*(lp as *mut MINMAXINFO)).min_track = crate::gui::POINT { x: self.sc(240), y: self.sc(140) } };
                Some(0)
            }
            gui::WM_DPICHANGED => {
                self.look.borrow_mut().set_dpi((wp & 0xFFFF) as i32);
                let r = unsafe { *(lp as *const RECT) };
                unsafe { SetWindowPos(h, 0, r.left, r.top, r.w(), r.h(), 4 | 0x10) };
                self.new_font();
                gui::set_icons(h);
                self.layout();
                Some(0)
            }
            gui::WM_SETTINGCHANGE => {
                let t = gui::system_theme();
                if t.bg != self.theme().bg {
                    self.look.borrow_mut().t = t;
                    allow_dark(self.dark());
                    self.new_colors();
                }
                None
            }
            WM_DROPFILES => {
                self.dropped(dropped_files(wp));
                Some(0)
            }
            WM_COPYDATA => {
                let d = unsafe { &*(lp as *const COPYDATASTRUCT) };
                if d.dwData != OPEN_FILE || d.lpData.is_null() || unsafe { IsWindowEnabled(h) } == 0 {
                    return Some(0);
                }
                use std::os::windows::ffi::OsStringExt;
                let s = unsafe { std::slice::from_raw_parts(d.lpData as *const u16, d.cbData as usize / 2) };
                let f = PathBuf::from(OsString::from_wide(s));
                // answer the other program first: a question may come up
                self.waiting.borrow_mut().push(f);
                unsafe { gui::SetTimer(h, 1, 10, null()) };
                Some(1)
            }
            gui::WM_TIMER if wp == 1 => {
                unsafe { gui::KillTimer(h, 1) };
                let files = std::mem::take(&mut *self.waiting.borrow_mut());
                for f in files {
                    self.open(&f, None);
                    self.log_stamp();
                }
                Some(0)
            }
            gui::WM_MOUSEMOVE => {
                let (x, y) = gui::mouse(lp);
                gui::track_leave(h);
                let hot = self.hit(x, y);
                self.set_hot(hot);
                // dragging a tab to another place
                if let (Hot::Tab(from), Hot::Tab(to) | Hot::Close(to)) = (self.pressed.get(), hot) {
                    if from != to {
                        let mut docs = self.docs.borrow_mut();
                        let d = docs.remove(from);
                        docs.insert(to, d);
                        drop(docs);
                        self.cur.set(to);
                        self.pressed.set(Hot::Tab(to));
                        self.repaint_bars();
                    }
                }
                Some(0)
            }
            gui::WM_MOUSELEAVE => {
                self.set_hot(Hot::None);
                Some(0)
            }
            gui::WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = gui::mouse(lp);
                let p = self.hit(x, y);
                if let Hot::Tab(i) = p {
                    self.go(i);
                }
                if p != Hot::None {
                    self.pressed.set(p);
                    unsafe { SetCapture(h) };
                } else if m == WM_LBUTTONDBLCLK && self.strip() && y < self.bars().0 && self.prefs.borrow().tabs {
                    self.act(cmd::NEW);
                }
                Some(0)
            }
            gui::WM_LBUTTONUP => {
                let (x, y) = gui::mouse(lp);
                let p = self.pressed.replace(Hot::None);
                unsafe { ReleaseCapture() };
                if p == self.hit(x, y) {
                    match p {
                        Hot::Close(i) => {
                            self.close_tab(i);
                        }
                        Hot::Add => self.add(Doc::empty()),
                        _ => {}
                    }
                }
                Some(0)
            }
            WM_CAPTURECHANGED => {
                self.pressed.set(Hot::None);
                Some(0)
            }
            WM_MBUTTONUP => {
                let (x, y) = gui::mouse(lp);
                if let Hot::Tab(i) | Hot::Close(i) = self.hit(x, y) {
                    self.close_tab(i);
                }
                Some(0)
            }
            WM_UAHDRAWMENU if self.dark() => {
                if let Some(b) = menu_bar(h) {
                    fill(unsafe { (*(lp as *const UahMenu)).hdc }, &RECT::new(b.left, b.top, b.right, b.bottom + 1), self.theme().bg);
                }
                Some(0)
            }
            WM_UAHDRAWMENUITEM if self.dark() => {
                let i = unsafe { &*(lp as *const UahItem) };
                let t = self.theme();
                // ODS_SELECTED | ODS_HOTLIGHT, ODS_INACTIVE, ODS_NOACCEL
                let on = i.itemState & 0x41 != 0;
                fill(i.menu.hdc, &i.rcItem, if on { t.hover } else { t.bg });
                let s = wz(BAR.get(i.position as usize).copied().unwrap_or(""));
                let mut r = i.rcItem;
                unsafe {
                    let old = SelectObject(i.menu.hdc, self.look.borrow().font(12, 400));
                    SetBkMode(i.menu.hdc, 1);
                    SetTextColor(i.menu.hdc, if i.itemState & 0x80 != 0 { t.muted } else { t.text });
                    DrawTextW(i.menu.hdc, s.as_ptr(), -1, &mut r, gui::CENTER | if i.itemState & 0x100 != 0 { 0x10_0000 } else { 0 });
                    SelectObject(i.menu.hdc, old);
                }
                Some(0)
            }
            WM_NCPAINT | WM_NCACTIVATE => {
                let r = unsafe { DefWindowProcW(h, m, wp, lp) };
                self.menu_line();
                Some(r)
            }
            gui::WM_CLOSE => {
                self.close();
                Some(0)
            }
            // Windows lists the window as the one that waits, and the user decides
            WM_QUERYENDSESSION => Some(!self.docs.borrow().iter().any(|d| d.modified() && !(d.path.borrow().is_none() && d.hist.borrow().text.is_empty())) as isize),
            WM_ENDSESSION => {
                if wp != 0 {
                    self.save_prefs();
                }
                Some(0)
            }
            gui::WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            _ if m >= 0xC000 && m == gui::icons_message() => {
                if wp == 0 {
                    gui::set_icons(h);
                }
                Some(0)
            }
            // Rusty Explorer or another window switched the tabs
            _ if m >= 0xC000 && m == settings_message() => {
                crate::i18n::reload();
                self.reload();
                Some(0)
            }
            _ => None,
        }
    }
    fn dropped(&self, files: Vec<PathBuf>) {
        let tabs = self.prefs.borrow().tabs;
        for (i, f) in files.iter().enumerate() {
            if i > 0 && !tabs {
                new_window(Some(f));
            } else if tabs || self.may_lose(self.cur.get()) {
                self.open(f, None);
                self.log_stamp();
            }
        }
    }
}
const HELP: &str = "New, new window: Ctrl+N, Ctrl+Shift+N\n\
Open, save, save as: Ctrl+O, Ctrl+S, Ctrl+Shift+S\n\
Undo, redo: Ctrl+Z, Ctrl+Y\n\
Find, next, previous: Ctrl+F, F3, Shift+F3\n\
Replace, go to a line: Ctrl+H, Ctrl+G\n\
Time and date: F5\n\
Zoom: Ctrl+Plus, Ctrl+Minus, Ctrl+0, or Ctrl and the wheel\n\
Next tab, close a tab: Ctrl+Tab, Ctrl+W\n\n\
A file whose first line is .LOG gets the time and date at its end each time you open it.\n\n\
Header and footer (Page Setup): &f file, &p page, &d date, &t time, &l left, &c center, &r right.";

/// Sent to every window when the settings were changed.
fn settings_message() -> u32 {
    thread_local!(static M: u32 = unsafe { RegisterWindowMessageW(wz("RustifyMyWindows.Notepad").as_ptr()) });
    M.with(|m| *m)
}
fn normal_place(h: HWND) -> RECT {
    unsafe {
        let mut p: WINDOWPLACEMENT = std::mem::zeroed();
        p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        GetWindowPlacement(h, &mut p);
        p.rcNormalPosition
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // messages while it is being made, before `hwnd` is known
    match app().filter(|a| a.hwnd.get() == h).and_then(|a| a.message(h, m, wp, lp)) {
        Some(r) => r,
        None => DefWindowProcW(h, m, wp, lp),
    }
}

/// In front of the text control's own procedure.
unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(a) = app() else { return DefWindowProcW(h, m, wp, lp) };
    let next = || CallWindowProcW(a.edit_proc.get(), h, m, wp, lp);
    let Some(d) = a.by_edit(h) else { return next() };
    match m {
        // its own undo has one step
        EM_UNDO | WM_UNDO => {
            a.undo(true);
            return 1;
        }
        EM_CANUNDO => return d.hist.borrow().can_undo() as isize,
        WM_DROPFILES => return SendMessageW(a.hwnd.get(), m, wp, lp),
        gui::WM_MOUSEWHEEL if key_down(0x11) => {
            let up = (wp >> 16) as i16 > 0;
            a.set_zoom(a.zoom.get() + if up { 10 } else { -10 });
            return 0;
        }
        WM_PASTE => {
            // with the line endings of this file
            if let Some(t) = gui::paste_text(h) {
                let t: Vec<u16> = t.encode_utf16().collect();
                let kind = if a.any_eol.get() { d.eol.get() } else { Eol::Crlf };
                d.before.set(selection(h).0);
                replace_selection(h, &text::with_eol(&t, kind));
            }
            return 0;
        }
        // Ctrl+Backspace: the word before
        gui::WM_KEYDOWN if wp == 8 && key_down(0x11) => {
            let (s, e) = selection(h);
            let from = if s != e { s } else { word_before(&d.hist.borrow().text, s) };
            d.hist.borrow_mut().stop_joining();
            if from != e {
                SendMessageW(h, EM_SETSEL, from, e as isize);
                d.before.set(from);
                replace_selection(h, &[]);
            }
            return 0;
        }
        gui::WM_CHAR if wp == 0x7F => return 0,
        // 0x102..0x10F: characters and what an input method writes; keys; cut, copy, clear
        gui::WM_KEYDOWN | 0x0102..=0x010F | 0x0286 | 0x0300 | 0x0303 => d.before.set(selection(h).0),
        _ => {}
    }
    let r = next();
    match m {
        gui::WM_KEYDOWN | WM_KEYUP | gui::WM_CHAR | gui::WM_LBUTTONDOWN | gui::WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
            // arrows, Home, End and the mouse end a step of typing
            if m == gui::WM_LBUTTONDOWN || (m == gui::WM_KEYDOWN && (0x21..=0x28).contains(&wp)) {
                d.hist.borrow_mut().stop_joining();
            }
            a.caret(&d);
        }
        gui::WM_MOUSEMOVE if wp & 1 != 0 => a.caret(&d),
        _ => {}
    }
    r
}
fn word_before(t: &[u16], at: usize) -> usize {
    let mut i = at.min(t.len());
    let kind = |c: u16| match c {
        9 | 32 => 0,
        10 | 13 => 1,
        c if c >= 128 || (c as u8).is_ascii_alphanumeric() || c == 95 => 2,
        _ => 3,
    };
    if i > 0 && kind(t[i - 1]) == 1 {
        // one line ending
        return i - if i > 1 && t[i - 1] == 10 && t[i - 2] == 13 { 2 } else { 1 };
    }
    while i > 0 && kind(t[i - 1]) == 0 {
        i -= 1;
    }
    if i > 0 && kind(t[i - 1]) != 1 {
        let k = kind(t[i - 1]);
        while i > 0 && kind(t[i - 1]) == k {
            i -= 1;
        }
    }
    i
}

// ---- reading and writing -----------------------------------------------------------------------

fn why(f: &Path, e: &std::io::Error) -> String {
    let what = match e.kind() {
        std::io::ErrorKind::PermissionDenied => tr!("Windows doesn't allow it. The file may be read-only, or need administrator rights.").to_string(),
        std::io::ErrorKind::NotFound => tr!("The folder or file isn't there.").to_string(),
        // ERROR_SHARING_VIOLATION
        _ if e.raw_os_error() == Some(32) => tr!("Another program is using it.").to_string(),
        _ => e.to_string(),
    };
    format!("{}\n\n{what}", f.to_string_lossy())
}
fn read(f: &Path, enc: Option<Enc>) -> Result<text::Decoded, String> {
    let size = std::fs::metadata(f).map_err(|e| why(f, &e))?.len();
    let large = || tf!("{0} is too large for Rusty Notepad.", f.to_string_lossy());
    if size > text::MAX as u64 * 2 {
        return Err(large());
    }
    let d = text::decode(&std::fs::read(f).map_err(|e| why(f, &e))?, enc);
    if d.text.len() > text::MAX { Err(large()) } else { Ok(d) }
}
/// The file is replaced only when the new one is whole, unless its folder doesn't allow another file.
fn write(f: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    // the file behind a link, not the link
    let real = std::fs::canonicalize(f).unwrap_or_else(|_| f.to_path_buf());
    if real.exists() && !std::fs::metadata(&real)?.permissions().readonly() {
        let mut name = real.file_name().unwrap_or_default().to_os_string();
        name.push(format!(".{}.tmp", std::process::id()));
        let tmp = real.with_file_name(name);
        let whole = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).and_then(|mut t| {
            t.write_all(bytes)?;
            t.sync_all()
        });
        if whole.is_ok() && swap_file(&tmp, &real) {
            return Ok(());
        }
        let _ = std::fs::remove_file(&tmp);
        // no room for the new one: the old one must not be emptied for it
        if let Err(e) = whole {
            if matches!(e.raw_os_error(), Some(39 | 112)) {
                return Err(e);
            }
        }
    }
    std::fs::write(&real, bytes)
}

// ---- pictures of the window (development) ------------------------------------------------------

/// `--screenshot out.bmp [--tabs] [--wrap] [--light|--dark] [--find|--replace] [file...]`: the window,
/// drawn outside of the screen.
pub fn screenshot(args: &[OsString]) -> i32 {
    let has = |s: &str| args.iter().any(|a| a == s);
    let Some(out) = args.first() else { return 2 };
    let prefs = Prefs { tabs: has("--tabs"), wrap: has("--wrap"), ..Default::default() };
    let a = make(prefs, Page::default(), true);
    for (flag, t) in [("--light", gui::LIGHT), ("--dark", DARK)] {
        if has(flag) {
            a.look.borrow_mut().t = t;
            allow_dark(t.bg == DARK.bg);
            a.new_colors();
        }
    }
    for f in args[1..].iter().filter(|f| !f.to_string_lossy().starts_with("--")) {
        a.open(Path::new(f), None);
    }
    // SW_SHOWNOACTIVATE
    unsafe { ShowWindow(a.hwnd.get(), 4) };
    if has("--find") || has("--replace") {
        a.finding.borrow_mut().0 = "text".encode_utf16().collect();
        a.find_dialog(has("--replace"));
    }
    let end = std::time::Instant::now() + std::time::Duration::from_millis(400);
    unsafe {
        let mut m: MSG = std::mem::zeroed();
        while std::time::Instant::now() < end {
            while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
    let h = if a.find_window() != 0 { a.find_window() } else { a.hwnd.get() };
    match picture_of(h) {
        Some(b) if std::fs::write(out, &b).is_ok() => 0,
        _ => 1,
    }
}
/// A window as a .bmp file.
fn picture_of(h: HWND) -> Option<Vec<u8>> {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(h, &mut r);
        let screen = GetDC(0);
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, r.w(), r.h());
        let old = SelectObject(dc, bmp);
        // PW_RENDERFULLCONTENT. Outside of the screen the controls paint only when asked: once for that
        PrintWindow(h, dc, 2);
        std::thread::sleep(std::time::Duration::from_millis(150));
        let ok = PrintWindow(h, dc, 2) != 0;
        SelectObject(dc, old);
        let mut head: Vec<u8> = [40u32, r.w() as u32, r.h() as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut px = vec![0u8; r.w() as usize * r.h() as usize * 4];
        GetDIBits(dc, bmp, 0, r.h() as u32, px.as_mut_ptr() as *mut _, head.as_mut_ptr(), 0);
        DeleteObject(bmp);
        DeleteDC(dc);
        ReleaseDC(0, screen);
        let mut out = b"BM".to_vec();
        for v in [54 + px.len() as u32, 0, 54] {
            out.extend(v.to_le_bytes());
        }
        out.extend(&head[..40]);
        out.extend(px);
        ok.then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_to_erase() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(word_before(&w("one two  "), 9), 4);
        assert_eq!(word_before(&w("one two"), 7), 4);
        assert_eq!(word_before(&w("a\r\n"), 3), 1);
        assert_eq!(word_before(&w("a+="), 3), 1);
        assert_eq!(word_before(&w(""), 0), 0);
    }

    #[test]
    fn files_are_replaced_whole() {
        let d = std::env::temp_dir().join(format!("rusty-notepad-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a b.txt");
        write(&f, b"one").unwrap();
        write(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
