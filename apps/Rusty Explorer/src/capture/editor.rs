//! Rusty Snipping Tool: the window a screenshot or recording opens in (`--snip-editor [file]`, a
//! process of its own, so a fault in it can't take the desktop down). Draw, highlight, erase,
//! crop, read text, then save, copy, print, share or open the picture in another program.
//!
//! The file is never changed behind the user's back: saving always asks where, and writes a file
//! whole or not at all. Reading, writing, copying, printing and text recognition run on threads
//! that post their result back; what is drawn is in ink.rs.
use super::ink::{self, pt, Doc, Item, Kind, Pt, State};
use super::media::{self, Dib};
use super::player::Player;
use super::{ocr, share, Mode, Outcome};
use crate::fileops;
use crate::gfx::{self, sc, Fonts, Theme};
use crate::popmenu::{Icon, PItem};
use crate::quick::winrt::iid;
use crate::sys::*;
use crate::titlebar::{self, Btn, Caption};
use crate::transfer::Ep;
use crate::util::*;
use core::ffi::c_void;

#[link(name = "gdi32")]
extern "system" {
    fn GetDeviceCaps(dc: HDC, i: i32) -> i32;
    fn StartDocW(dc: HDC, info: *const DocInfo) -> i32;
    fn EndDoc(dc: HDC) -> i32;
    fn AbortDoc(dc: HDC) -> i32;
    fn StartPage(dc: HDC) -> i32;
    fn EndPage(dc: HDC) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    fn SHAssocEnumHandlers(ext: *const u16, filter: u32, out: *mut *mut c_void) -> HRESULT;
    fn SHCreateItemFromParsingName(path: *const u16, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
/// DOCINFOW
#[repr(C)]
struct DocInfo {
    size: i32,
    name: *const u16,
    output: *const u16,
    datatype: *const u16,
    kind: u32,
}
/// PRINTDLGW (packed only in 32-bit programs)
#[repr(C)]
struct PrintDlg {
    size: u32,
    owner: HWND,
    dev_mode: isize,
    dev_names: isize,
    dc: HDC,
    flags: u32,
    from: u16,
    to: u16,
    min: u16,
    max: u16,
    copies: u16,
    instance: isize,
    data: isize,
    print_hook: usize,
    setup_hook: usize,
    print_template: *const u16,
    setup_template: *const u16,
    h_print_template: isize,
    h_setup_template: isize,
}

const CLASS: &str = "BS_SnipEditor";
pub const TITLE: &str = "Rusty Snipping Tool";
const PICTURES: &[&str] = &["png", "jpg", "jpeg", "jpe", "jfif", "bmp", "dib", "gif", "tif", "tiff", "webp", "heic", "avif", "ico"];
const VIDEOS: &[&str] = &["mp4", "m4v", "mov", "wmv", "avi", "mkv", "webm"];

/// A capture ended (Box<Outcome>).
const M_DONE: u32 = WM_APP + 601;
/// A picture was read (Box<Loaded>).
const M_LOADED: u32 = WM_APP + 602;
/// A file was written (Box<Result<(), String>>), see `Saving`.
const M_WRITTEN: u32 = WM_APP + 603;
/// Text was recognised (Box<(serial, Result<Vec<Word>, String>)>).
const M_TEXT: u32 = WM_APP + 604;
/// Something to tell (Box<String>).
const M_NOTE: u32 = WM_APP + 605;
/// A file is ready for the share panel (Box<Result<share::File, String>>).
const M_SHARE: u32 = WM_APP + 606;
/// The video's thumbnail (Box<thumbs::Done>).
const M_THUMB: u32 = WM_APP + 607;
/// The picture is on the clipboard (`wp`: it worked, `lp`: tell the user).
const M_COPIED: u32 = WM_APP + 608;

/// The video has a new picture, or its time or state changed.
const M_PLAYER: u32 = WM_APP + 610;
/// Another file to show (Box<String>).
const M_OPEN: u32 = WM_APP + 609;
/// `dwData` of the WM_COPYDATA with its path; the answer is 1 when the window takes it.
const COPYDATA_OPEN: usize = 0x534E_4950;

const T_NOTE: usize = 1;
const T_SNIP: usize = 2;
const T_TIP: usize = 3;

const IDC_CROSS: usize = 32515;
const IDC_SIZENWSE: usize = 32642;
const IDC_SIZENESW: usize = 32643;
const IDC_SIZEALL: usize = 32646;

/// The pen's colours, 0xRRGGBB.
const PEN: [u32; 30] = [
    0x000000, 0xFFFFFF, 0xD1D3D4, 0xA7A9AC, 0x808285, 0x58595B, 0xB31564, 0xE61B1B, 0xFF5500, 0xFFAA00, 0xFFCE00, 0xFFE600, 0xA2E61B, 0x26E600, 0x008055, 0x00AACC, 0x004DE6, 0x3D00B8, 0x6600CC, 0x600080, 0xF7D7C4,
    0xBB9167, 0x8E562E, 0x613D30, 0xFF80FF, 0xFFC680, 0xFFFF80, 0x80FF9E, 0x80D6FF, 0xBCB3FF,
];
const MARKER: [u32; 6] = [0xFFE600, 0x26E600, 0x44C8F5, 0xEC008C, 0xFF5500, 0x6600CC];
/// For shapes; the first is "none".
const SHAPE: [Option<u32>; 12] = [None, Some(0xE61B1B), Some(0xFF5500), Some(0xFFCE00), Some(0x26E600), Some(0x008055), Some(0x00AACC), Some(0x004DE6), Some(0x6600CC), Some(0xEC008C), Some(0x000000), Some(0xFFFFFF)];
const KINDS: [Kind; 4] = [Kind::Rect, Kind::Ellipse, Kind::Line, Kind::Arrow];
const DELAYS: [u32; 4] = [0, 3, 5, 10];

/// 0xRRGGBB to GDI's order.
fn cr(c: u32) -> COLORREF {
    gfx::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

// ------------------------------------------------------------------ start
/// Open a screenshot or recording in the editor (from the shell: its own process).
pub fn launch(path: &str) {
    if !path_exists(path) {
        return message_later(tf!("{0} isn't there any more.", file_name(path)));
    }
    if !crate::config::get().snip_reuse {
        return launch_new(path);
    }
    let path = path.to_string();
    // (a window that is busy takes a moment to answer)
    std::thread::spawn(move || {
        com_init();
        if !show_in_open(&path) {
            launch_new(&path);
        }
    });
}
/// Show it in a window that is open, the one used last. False: there is none that can take it now.
fn show_in_open(path: &str) -> bool {
    let (class, text) = (wz(CLASS), wz(path));
    let data = COPYDATASTRUCT { dwData: COPYDATA_OPEN, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as _ };
    let mut h = 0;
    loop {
        h = unsafe { FindWindowExW(0, h, class.as_ptr(), std::ptr::null()) };
        if h == 0 {
            return false;
        }
        let mut taken = 0usize;
        unsafe {
            AllowSetForegroundWindow(window_pid(h));
            SendMessageTimeoutW(h, WM_COPYDATA, 0, &data as *const _ as LPARAM, SMTO_ABORTIFHUNG, 2000, &mut taken);
        }
        if taken == 1 {
            return true;
        }
    }
}
fn launch_new(path: &str) {
    if !shell_exec(0, &exe_path(), &format!("--snip-editor \"{path}\""), None, None) {
        warn!("snip editor: couldn't start: {}", last_error());
        fileops::open_file(0, path);
    }
}
/// A message box that doesn't hold up the shell.
fn message_later(text: String) {
    std::thread::spawn(move || message_box(0, &text, TITLE, MB_ICONINFORMATION | MB_SETFOREGROUND));
}

/// `--snip-editor [file]`
pub fn run(file: Option<String>) {
    std::thread::spawn(clean_temp);
    register_class::<Editor>(CLASS, CS_DBLCLKS, IDC_ARROW);
    let m = unsafe { MonitorFromPoint(cursor_pos(), MONITOR_DEFAULTTOPRIMARY) };
    let dpi = crate::taskbar::monitor_dpi(m);
    let wa = crate::taskbar::usable_area(m);
    let (w, h) = (sc(1080, dpi).min(gfx::width(&wa)), sc(720, dpi).min(gfx::height(&wa)));
    let (x, y) = (wa.left + (gfx::width(&wa) - w) / 2, wa.top + (gfx::height(&wa) - h) / 2);
    let hwnd = create_window(Editor::new(dpi, Prefs::load()), CLASS, TITLE, WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 0, x, y, w, h, 0);
    if hwnd == 0 {
        error!("snip editor: no window: {}", last_error());
        return;
    }
    let ed = unsafe { &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Editor) };
    if let Some(f) = file {
        ed.open(&f);
    }
    unsafe { ShowWindow(hwnd, SW_SHOW) };
    force_foreground(hwnd);
    message_loop();
}

/// Copies for other programs (share). They may still read them, so they are only cleaned up later.
fn temp_folder() -> String {
    format!("{}\\RustyExplorer Snips", temp_dir())
}
fn clean_temp() {
    let old = std::time::Duration::from_secs(2 * 86400);
    for f in std::fs::read_dir(temp_folder()).into_iter().flatten().flatten() {
        if f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > old)) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

// ------------------------------------------------------------------ remembered choices
#[derive(Clone, PartialEq, Debug)]
struct Prefs {
    pen: (u32, f32),
    marker: (u32, f32),
    shape: Kind,
    line: Option<u32>,
    fill: Option<u32>,
    width: f32,
    mode: Mode,
    /// Seconds.
    delay: u32,
}
impl Default for Prefs {
    fn default() -> Prefs {
        let k = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
        Prefs { pen: (0xE61B1B, (4.0 * k).round()), marker: (0xFFE600, (20.0 * k).round()), shape: Kind::Rect, line: Some(0xE61B1B), fill: None, width: (4.0 * k).round(), mode: Mode::Rect, delay: 0 }
    }
}
const MODES: [(Mode, &str, char); 5] = [(Mode::Rect, "Rectangle", super::glyph::RECT), (Mode::Window, "Window", super::glyph::WINDOW), (Mode::Full, "Full screen", super::glyph::FULL), (Mode::All, "All displays", super::glyph::ALL), (Mode::Free, "Free form", super::glyph::FREE)];
impl Prefs {
    fn path() -> String {
        join_path(&crate::config::config_dir(), "snip.ini")
    }
    fn load() -> Prefs {
        Prefs::parse(&std::fs::read_to_string(Prefs::path()).unwrap_or_default())
    }
    fn save(&self) {
        let _ = std::fs::create_dir_all(crate::config::config_dir());
        if let Err(e) = media::write_whole(&Prefs::path(), |t| std::fs::write(t, self.text()).map_err(|e| e.to_string())) {
            warn!("snip editor: settings not saved: {e}");
        }
    }
    fn text(&self) -> String {
        let c = |c: Option<u32>| c.map_or("none".into(), |c| format!("{c:06X}"));
        format!(
            "pen={:06X}\r\npen_size={}\r\nmarker={:06X}\r\nmarker_size={}\r\nshape={}\r\noutline={}\r\nfill={}\r\nshape_size={}\r\nmode={}\r\ndelay={}\r\n",
            self.pen.0,
            self.pen.1,
            self.marker.0,
            self.marker.1,
            KINDS.iter().position(|k| *k == self.shape).unwrap_or(0),
            c(self.line),
            c(self.fill),
            self.width,
            self.mode as u8,
            self.delay
        )
    }
    fn parse(s: &str) -> Prefs {
        let mut p = Prefs::default();
        let hex = |v: &str| u32::from_str_radix(v, 16).ok().map(|c| c & 0xFF_FFFF);
        let size = |v: &str, r: (f32, f32)| v.parse::<f32>().ok().filter(|s| s.is_finite()).map(|s| s.clamp(r.0, r.1));
        for (k, v) in s.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())) {
            match k {
                "pen" => p.pen.0 = hex(v).unwrap_or(p.pen.0),
                "pen_size" => p.pen.1 = size(v, PEN_SIZE).unwrap_or(p.pen.1),
                "marker" => p.marker.0 = hex(v).unwrap_or(p.marker.0),
                "marker_size" => p.marker.1 = size(v, MARKER_SIZE).unwrap_or(p.marker.1),
                "shape" => p.shape = v.parse::<usize>().ok().and_then(|i| KINDS.get(i).copied()).unwrap_or(p.shape),
                "outline" => p.line = hex(v),
                "fill" => p.fill = hex(v),
                "shape_size" => p.width = size(v, PEN_SIZE).unwrap_or(p.width),
                "mode" => p.mode = v.parse::<usize>().ok().and_then(|i| MODES.iter().find(|m| m.0 as usize == i && m.0 != Mode::All)).map_or(p.mode, |m| m.0),
                "delay" => p.delay = v.parse().ok().filter(|d| DELAYS.contains(d)).unwrap_or(0),
                _ => {}
            }
        }
        if p.line.is_none() && p.fill.is_none() {
            p.line = Prefs::default().line;
        }
        p
    }
}
const PEN_SIZE: (f32, f32) = (1.0, 40.0);
const MARKER_SIZE: (f32, f32) = (6.0, 80.0);

// ------------------------------------------------------------------ state
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tool {
    None,
    Pen,
    Marker,
    Eraser,
    Shapes,
}
/// Everything that can be clicked or reached with Tab.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    New,
    /// What New takes: a video or a picture.
    Video(bool),
    Mode,
    Delay,
    Tool(Tool),
    Crop,
    Text,
    Undo,
    Redo,
    Edit,
    EditMore,
    Save,
    Copy,
    Share,
    More,
    // in the panel of a tool
    Color(u8),
    Fill(u8),
    Kind(u8),
    Size,
    EraseAll,
    // over the picture
    CropOk,
    CropCancel,
    TextCopy,
    TextAll,
    TextDone,
    // under a video
    Play,
    Seek,
    Mute,
    Folder,
    /// Play it in another app, when this one can't.
    Elsewhere,
}
enum Content {
    Empty,
    Loading(String),
    Picture(Box<Doc>, Option<Dib>),
    /// The picture of its thumbnail is shown until the player has the first one.
    Video { key: crate::thumbs::Key, player: Option<Player> },
}
enum Drag {
    None,
    Press(Hit),
    Size,
    /// Along a video; it was playing.
    Seek(bool),
    /// The pen, highlighter or a shape: `Editor::live`.
    Draw(Pt),
    Erase(State),
    Pan(i32, i32, f64, f64),
    /// Edges that move (1 left, 2 top, 4 right, 8 bottom, 15 all), from where, and the frame then.
    Frame(u8, Pt, RECT),
    Words(usize),
}
/// What to do once a file is written.
#[derive(Clone)]
enum After {
    Nothing,
    Close,
    New,
    Load(String),
    OpenIn(Program),
    Share,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Program {
    Paint,
    Handler(usize),
    Choose,
}
struct Saving {
    /// What was written; None for a copy that isn't the user's (share).
    state: Option<State>,
    path: String,
    after: After,
}
struct Loaded {
    path: String,
    res: Result<(u32, u32, Vec<u8>), String>,
}
struct Words {
    list: Vec<ocr::Word>,
    sel: Option<(usize, usize)>,
    busy: bool,
}
#[derive(Default)]
struct Layout {
    title: RECT,
    canvas: RECT,
    /// Toolbar rows (the tools move to the bottom of a narrow window).
    rows: Vec<RECT>,
    buttons: Vec<(Hit, RECT)>,
    seps: Vec<RECT>,
    edit_text: bool,
}

struct Editor {
    hwnd: HWND,
    dpi: u32,
    w: i32,
    h: i32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    cap: Caption,
    lay: Layout,
    prefs: Prefs,
    saved_prefs: Prefs,
    /// The next snip takes all displays (not remembered: it would take them without a click).
    all_next: bool,
    content: Content,
    /// The file it is in.
    path: Option<String>,
    video: bool,
    /// Videos are played without sound.
    muted: bool,
    tool: Tool,
    /// The colours and sizes of the tool are open.
    panel: bool,
    hot: Option<Hit>,
    focus: Option<Hit>,
    drag: Drag,
    live: Option<Item>,
    crop: Option<RECT>,
    words: Option<Words>,
    /// Which text recognition the answer must belong to.
    serial: u32,
    zoom: f64,
    fit: bool,
    ox: f64,
    oy: f64,
    note: Option<String>,
    saving: Option<Saving>,
    paint: Option<String>,
    programs: Vec<Com>,
    panel_share: Option<share::Panel>,
    /// A menu or dialog of ours is open: the window mustn't go away under it.
    modal: u32,
    /// Hidden while a snip is taken.
    away: bool,
    /// The picture as it last went to the clipboard, or as it was opened.
    copied: Option<State>,
    /// The thread that is putting it there.
    copying: Option<std::thread::JoinHandle<()>>,
    /// It changed meanwhile: once more after that. True: tell the user.
    copy_again: Option<bool>,
}

impl Editor {
    fn new(dpi: u32, prefs: Prefs) -> Editor {
        Editor {
            hwnd: 0,
            dpi,
            w: 0,
            h: 0,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            cap: Caption::new(),
            lay: Layout::default(),
            saved_prefs: prefs.clone(),
            prefs,
            all_next: false,
            content: Content::Empty,
            path: None,
            video: false,
            muted: false,
            tool: Tool::None,
            panel: false,
            hot: None,
            focus: None,
            drag: Drag::None,
            live: None,
            crop: None,
            words: None,
            serial: 0,
            zoom: 1.0,
            fit: true,
            ox: 0.0,
            oy: 0.0,
            note: None,
            saving: None,
            paint: paint_exe(),
            programs: vec![],
            panel_share: None,
            modal: 0,
            away: false,
            copied: None,
            copying: None,
            copy_again: None,
        }
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }
    fn doc(&self) -> Option<&Doc> {
        match &self.content {
            Content::Picture(d, _) => Some(d),
            _ => None,
        }
    }
    fn doc_mut(&mut self) -> Option<&mut Doc> {
        match &mut self.content {
            Content::Picture(d, _) => Some(d),
            _ => None,
        }
    }
    fn modified(&self) -> bool {
        self.doc().is_some_and(|d| d.modified())
    }
    fn is_video(&self) -> bool {
        matches!(self.content, Content::Video { .. })
    }

    fn player(&self) -> Option<&Player> {
        match &self.content {
            Content::Video { player, .. } => player.as_ref(),
            _ => None,
        }
    }
    /// Where a video is shown: above its buttons.
    fn screen(&self) -> RECT {
        let c = self.lay.canvas;
        gfx::rc(c.left, c.top, c.right, (c.bottom - self.s(56)).max(c.top + 1))
    }
    fn size_player(&self) {
        if let Some(p) = self.player() {
            let r = self.screen();
            p.size(gfx::width(&r), gfx::height(&r));
        }
    }
    fn play(&mut self, on: bool) {
        if let Some(p) = self.player() {
            p.play(on);
        }
        invalidate(self.hwnd);
    }
    fn play_pause(&mut self) {
        if let Some(p) = self.player().filter(|p| p.state().error.is_none()) {
            p.toggle();
        }
        invalidate(self.hwnd);
    }
    fn seek_by(&mut self, d: f64) {
        if let Some(p) = self.player() {
            p.seek(p.state().time + d);
        }
        invalidate(self.hwnd);
    }
    /// To where the pointer is on the line of a video.
    fn seek_at(&mut self, x: i32) {
        let Some((_, r)) = self.floats().1.into_iter().find(|h| h.0 == Hit::Seek) else { return };
        let k = self.s(8);
        let f = ((x - r.left - k) as f64 / (gfx::width(&r) - 2 * k).max(1) as f64).clamp(0.0, 1.0);
        if let Some(p) = self.player() {
            p.seek(f * p.state().length);
        }
        invalidate(self.hwnd);
    }

    // -------------------------------------------------------------- layout
    fn relayout(&mut self) {
        let s = |v| sc(v, self.dpi);
        let (w, h) = (self.w, self.h);
        let mut l = Layout { title: gfx::rc(0, 0, w, s(34)), ..Default::default() };
        let bar = gfx::rc(0, l.title.bottom, w, l.title.bottom + s(48));
        l.rows.push(bar);
        let text_w = |t: &str| unsafe {
            let dc = CreateCompatibleDC(0);
            let n = gfx::measure(dc, self.fonts.ui, t);
            DeleteDC(dc);
            n
        };
        let b = s(36);
        // each group: (button, width, space before it with a line in the middle)
        let left = [(Hit::New, s(40) + text_w(tr!("New")), 0), (Hit::Video(false), b, s(16)), (Hit::Video(true), b, 0), (Hit::Mode, s(48), s(16)), (Hit::Delay, s(48), 0)];
        let picture = self.doc().is_some();
        let tools: &[(Hit, i32, i32)] = &[
            (Hit::Tool(Tool::Pen), b, 0),
            (Hit::Tool(Tool::Marker), b, 0),
            (Hit::Tool(Tool::Eraser), b, 0),
            (Hit::Tool(Tool::Shapes), b, 0),
            (Hit::Crop, b, s(16)),
            (Hit::Text, b, 0),
            (Hit::Undo, b, s(16)),
            (Hit::Redo, b, 0),
        ];
        let tools = if picture { tools } else { &[] };
        let width = |g: &[(Hit, i32, i32)]| g.iter().map(|x| x.1 + x.2).sum::<i32>();
        let edit = s(44) + text_w(self.edit_label());
        let right = |long: bool| {
            let mut v = vec![];
            if picture {
                v.push((Hit::Edit, if long { edit } else { b }, 0));
                if self.paint.is_some() {
                    v.push((Hit::EditMore, s(22), 0));
                }
            }
            if picture || self.is_video() {
                v.extend([(Hit::Save, b, s(8)), (Hit::Copy, b, 0), (Hit::Share, b, 0), (Hit::More, b, s(16))]);
            } else {
                v.push((Hit::More, b, 0));
            }
            v
        };
        let edge = s(10);
        let (lw, tw) = (width(&left), width(tools));
        let one_row = lw + tw + width(&right(true)) + edge * 2 + s(48) <= w;
        l.edit_text = lw + width(&right(true)) + edge * 2 + s(24) <= w;
        let r = right(l.edit_text);
        let mut put = |g: &[(Hit, i32, i32)], mut x: i32, row: &RECT| {
            for &(hit, bw, gap) in g {
                if gap >= s(16) {
                    l.seps.push(gfx::rcw(x + gap / 2, row.top + s(14), 1, gfx::height(row) - s(28)));
                }
                x += gap;
                l.buttons.push((hit, gfx::rcw(x, row.top + (gfx::height(row) - b) / 2, bw, b)));
                x += bw;
            }
        };
        put(&left, edge, &bar);
        let mut canvas = gfx::rc(0, bar.bottom, w, h);
        if !tools.is_empty() {
            if one_row {
                let lo = edge + lw + s(24);
                put(tools, ((w - tw) / 2).clamp(lo, (w - edge - width(&r) - s(24) - tw).max(lo)), &bar);
            } else {
                let low = gfx::rc(0, h - s(48), w, h);
                put(tools, (w - tw) / 2, &low);
                canvas.bottom = low.top;
                l.rows.push(low);
            }
        }
        put(&r, w - edge - width(&r), &bar);
        l.canvas = canvas;
        self.cap.layout(&l.title, self.dpi);
        self.lay = l;
        self.place();
    }
    fn edit_label(&self) -> &'static str {
        if self.paint.is_some() {
            tr!("Edit in Paint")
        } else {
            tr!("Edit in...")
        }
    }
    /// The part of the picture that is shown.
    fn src(&self) -> RECT {
        self.doc().map_or(RECT::default(), |d| if self.crop.is_some() { d.full() } else { d.now.crop })
    }
    /// Zoom and position of the picture for the current window.
    fn place(&mut self) {
        let (c, src, m) = (self.lay.canvas, self.src(), self.s(16) as f64);
        let (w, h) = (gfx::width(&src).max(1) as f64, gfx::height(&src).max(1) as f64);
        let (cw, ch) = (gfx::width(&c) as f64, gfx::height(&c) as f64);
        if self.fit {
            self.zoom = ((cw - 2.0 * m) / w).min((ch - 2.0 * m) / h).clamp(0.01, 1.0);
        }
        let axis = |o: f64, lo: f64, len: f64, size: f64| if size + 2.0 * m <= len { lo + ((len - size) / 2.0).floor() } else { o.clamp(lo + len - size - m, lo + m).round() };
        self.ox = axis(self.ox, c.left as f64, cw, w * self.zoom);
        self.oy = axis(self.oy, c.top as f64, ch, h * self.zoom);
    }
    fn to_img(&self, x: i32, y: i32) -> Pt {
        let s = self.src();
        pt(((x as f64 + 0.5 - self.ox) / self.zoom) as f32 + s.left as f32, ((y as f64 + 0.5 - self.oy) / self.zoom) as f32 + s.top as f32)
    }
    fn to_view(&self, r: &RECT) -> RECT {
        let s = self.src();
        let x = |v: i32| (self.ox + (v - s.left) as f64 * self.zoom).round() as i32;
        let y = |v: i32| (self.oy + (v - s.top) as f64 * self.zoom).round() as i32;
        gfx::rc(x(r.left), y(r.top), x(r.right), y(r.bottom))
    }
    /// Zoom, keeping what is at (x, y) there.
    fn zoom_to(&mut self, z: f64, x: i32, y: i32) {
        if self.doc().is_none() {
            return;
        }
        let z = z.clamp(0.05, 16.0);
        let (fx, fy) = ((x as f64 - self.ox) / self.zoom, (y as f64 - self.oy) / self.zoom);
        self.fit = false;
        self.zoom = z;
        self.ox = x as f64 - fx * z;
        self.oy = y as f64 - fy * z;
        self.place();
        self.say(&format!("{:.0}%", z * 100.0));
        invalidate(self.hwnd);
    }
    fn zoom_step(&mut self, up: bool, x: i32, y: i32) {
        const STEPS: [f64; 15] = [0.05, 0.1, 0.17, 0.25, 0.33, 0.5, 0.67, 0.8, 1.0, 1.5, 2.0, 3.0, 4.0, 8.0, 16.0];
        let z = self.zoom;
        let next = if up { STEPS.iter().copied().find(|s| *s > z * 1.01) } else { STEPS.iter().rev().copied().find(|s| *s < z * 0.99) };
        if let Some(n) = next {
            self.zoom_to(n, x, y);
        }
    }

    // -------------------------------------------------------------- the panel of a tool
    /// Its frame, what is in it, and the captions.
    fn panel(&self) -> Option<(RECT, Vec<(Hit, RECT)>, Vec<(RECT, String)>)> {
        if !self.panel {
            return None;
        }
        let s = |v| sc(v, self.dpi);
        let at = self.lay.buttons.iter().find(|b| b.0 == Hit::Tool(self.tool))?.1;
        let (pad, cell) = (s(12), s(32));
        let w = cell * 6 + pad * 2;
        let (mut hits, mut texts, mut y) = (vec![], vec![], pad);
        let caption = |t: String, y: &mut i32, texts: &mut Vec<(RECT, String)>| {
            texts.push((gfx::rcw(pad, *y, w - 2 * pad, s(20)), t));
            *y += s(24);
        };
        let grid = |n: usize, f: fn(u8) -> Hit, y: &mut i32, hits: &mut Vec<(Hit, RECT)>| {
            for i in 0..n {
                hits.push((f(i as u8), gfx::rcw(pad + cell * (i % 6) as i32, *y + cell * (i / 6) as i32, cell, cell)));
            }
            *y += cell * n.div_ceil(6) as i32 + s(8);
        };
        let slider = |v: f32, y: &mut i32, hits: &mut Vec<(Hit, RECT)>, texts: &mut Vec<(RECT, String)>| {
            caption(tf!("Size: {0}", format!("{:.0}", v)), y, texts);
            hits.push((Hit::Size, gfx::rcw(pad, *y, w - 2 * pad, s(28))));
            *y += s(28);
        };
        match self.tool {
            Tool::Pen => {
                caption(tr!("Color").into(), &mut y, &mut texts);
                grid(PEN.len(), Hit::Color, &mut y, &mut hits);
                slider(self.prefs.pen.1, &mut y, &mut hits, &mut texts);
            }
            Tool::Marker => {
                caption(tr!("Color").into(), &mut y, &mut texts);
                grid(MARKER.len(), Hit::Color, &mut y, &mut hits);
                slider(self.prefs.marker.1, &mut y, &mut hits, &mut texts);
            }
            Tool::Shapes => {
                caption(tr!("Shape").into(), &mut y, &mut texts);
                grid(KINDS.len(), Hit::Kind, &mut y, &mut hits);
                caption(tr!("Outline").into(), &mut y, &mut texts);
                grid(SHAPE.len(), Hit::Color, &mut y, &mut hits);
                if matches!(self.prefs.shape, Kind::Rect | Kind::Ellipse) {
                    caption(tr!("Fill").into(), &mut y, &mut texts);
                    grid(SHAPE.len(), Hit::Fill, &mut y, &mut hits);
                }
                slider(self.prefs.width, &mut y, &mut hits, &mut texts);
            }
            Tool::Eraser => {
                caption(tr!("Click or drag over ink to erase it").into(), &mut y, &mut texts);
                hits.push((Hit::EraseAll, gfx::rcw(pad, y, w - 2 * pad, s(34))));
                y += s(34);
            }
            Tool::None => return None,
        }
        let h = y + pad;
        let x = ((at.left + at.right - w) / 2).clamp(s(8), (self.w - w - s(8)).max(s(8)));
        let top = if at.top > self.lay.canvas.top { at.top - h - s(8) } else { at.bottom + s(8) };
        let mv = |r: RECT| gfx::rc(r.left + x, r.top + top, r.right + x, r.bottom + top);
        Some((gfx::rcw(x, top, w, h), hits.into_iter().map(|(k, r)| (k, mv(r))).collect(), texts.into_iter().map(|(r, t)| (mv(r), t)).collect()))
    }
    /// The bar over the picture while cropping or reading text, and the buttons of a video.
    fn floats(&self) -> (RECT, Vec<(Hit, RECT)>) {
        let s = |v| sc(v, self.dpi);
        if self.is_video() && self.player().is_none_or(|p| p.state().error.is_none()) {
            let c = self.lay.canvas;
            let bar = gfx::rc(c.left, c.bottom - s(56), c.right, c.bottom);
            let (y, b) = (bar.top + s(10), s(36));
            let at = |x: i32, w: i32| gfx::rcw(x, y, w, b);
            let (left, right) = (bar.left + s(12), bar.right - s(12));
            let seek = left + b + s(8 + 104);
            return (bar, vec![(Hit::Play, at(left, b)), (Hit::Seek, at(seek, (right - b * 2 - s(14) - seek).max(s(40)))), (Hit::Mute, at(right - b * 2 - s(4), b)), (Hit::Folder, at(right - b, b))]);
        }
        let list: &[(Hit, i32)] = if self.crop.is_some() {
            &[(Hit::CropOk, 90), (Hit::CropCancel, 90)]
        } else if self.words.as_ref().is_some_and(|w| !w.busy && !w.list.is_empty()) {
            &[(Hit::TextCopy, 120), (Hit::TextAll, 90), (Hit::TextDone, 70)]
        } else if self.is_video() {
            &[(Hit::Elsewhere, 180), (Hit::Folder, 130)]
        } else {
            return (RECT::default(), vec![]);
        };
        let c = self.lay.canvas;
        let w = list.iter().map(|b| s(b.1) + s(6)).sum::<i32>() + s(6);
        let y = if self.is_video() { c.bottom - s(72) } else { c.top + s(12) };
        let bar = gfx::rcw((c.left + c.right - w) / 2, y, w, s(44));
        let mut x = bar.left + s(6);
        let hits = list
            .iter()
            .map(|b| {
                let r = gfx::rcw(x, bar.top + s(6), s(b.1), s(32));
                x += s(b.1) + s(6);
                (b.0, r)
            })
            .collect();
        (bar, hits)
    }
    /// Everything that can be clicked now; in a panel only what is in it when `tab` (Tab key).
    fn hits(&self, tab: bool) -> Vec<(Hit, RECT)> {
        let mut v = self.panel().map(|p| p.1).unwrap_or_default();
        if !tab || v.is_empty() {
            v.extend(self.floats().1);
            v.extend(self.lay.buttons.iter().copied().filter(|b| self.enabled(b.0)));
        }
        v
    }
    fn enabled(&self, h: Hit) -> bool {
        match h {
            Hit::Undo => self.crop.is_none() && self.doc().is_some_and(|d| d.can_undo()),
            Hit::Redo => self.crop.is_none() && self.doc().is_some_and(|d| d.can_redo()),
            _ => true,
        }
    }
    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        if let Some((r, hits, _)) = self.panel() {
            if gfx::hit(&r, x, y) {
                return hits.into_iter().find(|h| gfx::hit(&h.1, x, y)).map(|h| h.0);
            }
        }
        self.hits(false).into_iter().find(|h| gfx::hit(&h.1, x, y)).map(|h| h.0)
    }
    /// Over something of ours that isn't the picture.
    fn covered(&self, x: i32, y: i32) -> bool {
        !gfx::hit(&self.lay.canvas, x, y) || self.panel().is_some_and(|p| gfx::hit(&p.0, x, y)) || gfx::hit(&self.floats().0, x, y)
    }

    // -------------------------------------------------------------- drawing
    /// Bring part of the shown picture up to date.
    fn present(&mut self, r: &RECT) {
        let bg = canvas_color(&gfx::theme());
        let Content::Picture(doc, dib) = &mut self.content else { return };
        let Some(dib) = dib else { return };
        let mut p = doc.piece(r, self.live.as_ref());
        let b = [bg >> 16 & 255, bg >> 8 & 255, bg & 255];
        for c in p.px.chunks_exact_mut(4).filter(|c| c[3] != 255) {
            let a = c[3] as u32;
            for k in 0..3 {
                c[k] = ((c[k] as u32 * a + b[k] * (255 - a)) / 255) as u8;
            }
        }
        let w = dib.w;
        p.paste(dib.pixels_mut(), w);
    }
    fn present_and_paint(&mut self, r: &RECT) {
        if ink::is_empty(r) {
            return;
        }
        self.present(r);
        let m = 2 + self.zoom.ceil() as i32;
        let v = gfx::inflate(&self.to_view(r), m, m);
        unsafe { InvalidateRect(self.hwnd, &v, 0) };
    }
    /// After a step, undo or crop.
    fn changed(&mut self, dirty: RECT) {
        self.present(&dirty);
        self.words = None;
        self.serial += 1;
        self.refresh();
        // the clipboard always has the picture as it looks now
        let new = self.doc().is_some_and(|d| !self.copied.as_ref().is_some_and(|c| c.same(&d.now)));
        if new && self.hwnd != 0 {
            self.copy_picture(false);
        }
    }
    fn refresh(&mut self) {
        self.relayout();
        self.size_player();
        if self.hwnd != 0 {
            set_text(self.hwnd, &self.title());
            invalidate(self.hwnd);
        }
    }
    fn title(&self) -> String {
        let name = match (&self.path, &self.content) {
            (Some(p), _) => file_name(p),
            (None, Content::Picture(..)) => tr!("Unsaved snip"),
            _ => return TITLE.into(),
        };
        format!("{}{name} - {TITLE}", if self.modified() { "*" } else { "" })
    }

    fn draw(&self, dc: HDC, rc: &RECT) {
        let t = gfx::theme();
        gfx::fill(dc, rc, t.surface);
        self.draw_title(dc, &t);
        self.draw_canvas(dc, &t);
        for r in &self.lay.rows {
            gfx::fill(dc, r, t.surface);
            let y = if r.top > self.lay.canvas.top { r.top } else { r.bottom - 1 };
            gfx::hline(dc, r.left, r.right, y, t.border);
        }
        for r in &self.lay.seps {
            gfx::fill(dc, r, t.border);
        }
        for (h, r) in &self.lay.buttons {
            self.draw_button(dc, *h, r, &t);
        }
        let (bar, hits) = self.floats();
        if hits.iter().any(|h| h.0 == Hit::Seek) {
            self.draw_player(dc, &bar, &hits, &t);
        } else if !hits.is_empty() {
            if !self.is_video() {
                gfx::round_fill(dc, &bar, self.s(8), t.flyout);
                gfx::round_frame(dc, &bar, self.s(8), t.border);
            }
            for (h, r) in &hits {
                let (text, main) = match h {
                    Hit::CropOk => (tr!("Crop"), true),
                    Hit::CropCancel => (tr!("Cancel"), false),
                    Hit::TextCopy => (if self.words.as_ref().is_some_and(|w| w.sel.is_some()) { tr!("Copy text") } else { tr!("Copy all text") }, true),
                    Hit::TextAll => (tr!("Select all"), false),
                    Hit::TextDone => (tr!("Done"), false),
                    Hit::Elsewhere => (tr!("Open in another app"), true),
                    _ => (tr!("Open folder"), false),
                };
                self.push_button(dc, *h, r, text, main, &t);
            }
        }
        self.draw_panel(dc, &t);
        if let Some(n) = &self.note {
            let c = self.lay.canvas;
            let w = (gfx::measure(dc, self.fonts.ui, n) + self.s(28)).min(gfx::width(&c) - self.s(16));
            let mut r = gfx::rc(0, 0, w - self.s(28), 0);
            unsafe {
                let text = crate::util::w(n);
                DrawTextW(dc, text.as_ptr(), text.len() as i32, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
            }
            let h = r.bottom + self.s(14);
            let b = gfx::rcw((c.left + c.right - w) / 2, c.bottom - h - self.s(if self.is_video() { 72 } else { 16 }), w, h);
            gfx::round_fill(dc, &b, self.s(8), t.flyout);
            gfx::round_frame(dc, &b, self.s(8), t.border);
            gfx::text(dc, n, &gfx::inflate(&b, -self.s(14), -self.s(7)), t.text, self.fonts.ui, DT_WORDBREAK | DT_CENTER);
        }
        if let Some((_, r)) = self.focus.and_then(|f| self.hits(false).into_iter().find(|h| h.0 == f)) {
            gfx::round_frame(dc, &r, self.s(5), t.text);
        }
    }
    /// The buttons of a video: play, the time, the line with where it is, the sound and its folder.
    fn draw_player(&self, dc: HDC, bar: &RECT, hits: &[(Hit, RECT)], t: &Theme) {
        let s = |v| self.s(v);
        gfx::fill(dc, bar, t.surface);
        gfx::hline(dc, bar.left, bar.right, bar.top, t.border);
        let st = self.player().map(|p| p.state()).unwrap_or_default();
        for (h, r) in hits {
            let icon = match h {
                Hit::Play if st.playing => '\u{E769}',
                Hit::Play => '\u{E768}',
                Hit::Mute if self.muted => super::glyph::MUTE,
                Hit::Mute => super::glyph::VOLUME,
                Hit::Folder => '\u{E838}',
                _ => {
                    let time = gfx::rc(r.left - s(104), r.top, r.left - s(4), r.bottom);
                    gfx::text(dc, &format!("{} / {}", fmt_duration(st.time as u64), fmt_duration(st.length.round() as u64)), &time, t.text, self.fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
                    let k = s(8);
                    let f = if st.length > 0.0 { (st.time / st.length).clamp(0.0, 1.0) } else { 0.0 };
                    let (mid, x) = ((r.top + r.bottom) / 2, r.left + k + ((gfx::width(r) - 2 * k) as f64 * f) as i32);
                    let big = self.hot == Some(Hit::Seek) || matches!(self.drag, Drag::Seek(_));
                    let (th, knob) = (s(4), if big { s(16) } else { s(12) });
                    gfx::pill(dc, &gfx::rc(r.left + k, mid - th / 2, r.right - k, mid - th / 2 + th), 0.0, t.border);
                    gfx::pill(dc, &gfx::rc(r.left + k, mid - th / 2, x.max(r.left + k + th), mid - th / 2 + th), 0.0, t.accent);
                    gfx::pill(dc, &gfx::rcw(x - knob / 2, mid - knob / 2, knob, knob), 0.0, t.accent);
                    continue;
                }
            };
            self.back(dc, *h, r, false, t);
            gfx::glyph(dc, self.fonts.icon, icon, r, t.text);
        }
    }
    fn draw_title(&self, dc: HDC, t: &Theme) {
        let r = self.lay.title;
        let px = self.s(16);
        let icon = crate::appicons::hicon(crate::appicons::of_icon(ICON_SNIP), px);
        crate::thumbs::draw_hicon(dc, icon, r.left + self.s(10), (r.top + r.bottom - px) / 2, px);
        let text = gfx::rc(r.left + self.s(34), r.top, r.right - Caption::width(self.dpi) - self.s(8), r.bottom);
        gfx::label(dc, &self.title(), &text, if self.cap.active { t.text } else { t.dim }, self.fonts.ui);
        self.cap.draw(dc, t, self.hwnd != 0 && unsafe { IsZoomed(self.hwnd) } != 0);
    }
    fn back(&self, dc: HDC, h: Hit, r: &RECT, on: bool, t: &Theme) {
        let pressed = matches!(self.drag, Drag::Press(p) if p == h) && self.hot == Some(h);
        if on || pressed || self.hot == Some(h) {
            gfx::round_fill(dc, r, self.s(5), if on && !pressed { t.press } else if pressed { t.press } else { t.hover });
        }
        if on {
            gfx::round_frame(dc, r, self.s(5), t.accent);
        }
    }
    fn draw_button(&self, dc: HDC, h: Hit, r: &RECT, t: &Theme) {
        let s = |v| self.s(v);
        let on = match h {
            Hit::Video(v) => self.video == v,
            Hit::Tool(k) => self.tool == k,
            Hit::Crop => self.crop.is_some(),
            Hit::Text => self.words.is_some(),
            _ => false,
        };
        let ink = if self.enabled(h) { t.text } else { gfx::blend(t.dim, t.surface, 0.5) };
        if h == Hit::New {
            gfx::round_fill(dc, r, s(5), if self.hot == Some(h) { t.press } else { t.hover });
            gfx::round_frame(dc, r, s(5), t.border);
        } else {
            self.back(dc, h, r, on, t);
        }
        let icon = gfx::rc(r.left, r.top, r.left + s(36), r.bottom);
        let chevron = |x: i32| gfx::glyph(dc, self.fonts.icon_sm, gfx::g::CHEVRON_DOWN, &gfx::rc(x, r.top, x + s(12), r.bottom), t.dim);
        let glyph = |c: char, r: &RECT| gfx::glyph(dc, self.fonts.icon, c, r, ink);
        // a line in the colour the tool draws with
        let bar = |c: Option<u32>| {
            if let Some(c) = c {
                let b = gfx::rcw(r.left + s(9), r.bottom - s(8), gfx::width(r) - s(18), s(4));
                gfx::pill(dc, &gfx::inflate(&b, 1, 1), 0.0, gfx::blend(t.dim, t.surface, 0.4));
                gfx::pill(dc, &b, 0.0, cr(c));
            }
        };
        let up = gfx::rc(r.left, r.top, r.right, r.bottom - s(6));
        match h {
            Hit::New => {
                glyph(gfx::g::ADD, &icon);
                gfx::label(dc, tr!("New"), &gfx::rc(r.left + s(32), r.top, r.right, r.bottom), ink, self.fonts.ui);
            }
            Hit::Video(v) => glyph(if v { super::glyph::VIDEO } else { super::glyph::CAMERA }, r),
            Hit::Mode => {
                let m = MODES.iter().find(|m| m.0 == self.snip_mode()).unwrap_or(&MODES[0]);
                glyph(m.2, &gfx::rc(r.left, r.top, r.left + s(32), r.bottom));
                chevron(r.right - s(17));
            }
            Hit::Delay => {
                let i = gfx::rc(r.left, r.top, r.left + s(32), r.bottom);
                match self.prefs.delay {
                    0 => glyph('\u{E916}', &i),
                    d => gfx::text(dc, &format!("{d} s"), &i, t.accent, self.fonts.bold, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOCLIP),
                }
                chevron(r.right - s(17));
            }
            Hit::Tool(Tool::Pen) => {
                glyph('\u{E76D}', &up);
                bar(Some(self.prefs.pen.0));
            }
            Hit::Tool(Tool::Marker) => {
                glyph('\u{E7E6}', &up);
                bar(Some(self.prefs.marker.0));
            }
            Hit::Tool(Tool::Eraser) => glyph('\u{E75C}', r),
            Hit::Tool(_) => {
                self.shape_icon(dc, self.prefs.shape, &up, ink, None);
                bar(self.prefs.line.or(self.prefs.fill));
            }
            Hit::Crop => glyph('\u{E7A8}', r),
            Hit::Text => self.text_icon(dc, r, ink),
            Hit::Undo => glyph('\u{E7A7}', r),
            Hit::Redo => glyph('\u{E7A6}', r),
            Hit::Edit => {
                glyph('\u{E790}', &icon);
                if self.lay.edit_text {
                    gfx::label(dc, self.edit_label(), &gfx::rc(r.left + s(34), r.top, r.right, r.bottom), ink, self.fonts.ui);
                }
            }
            Hit::EditMore => chevron((r.left + r.right) / 2 - s(6)),
            Hit::Save => glyph('\u{E792}', r),
            Hit::Copy => glyph(gfx::g::COPY, r),
            Hit::Share => glyph('\u{E72D}', r),
            Hit::More => glyph(gfx::g::MORE, r),
            _ => {}
        }
    }
    fn push_button(&self, dc: HDC, h: Hit, r: &RECT, text: &str, main: bool, t: &Theme) {
        let hot = self.hot == Some(h);
        if main {
            gfx::round_fill(dc, r, self.s(5), if hot { gfx::blend(t.accent, t.bg, 0.85) } else { t.accent });
        } else {
            gfx::round_fill(dc, r, self.s(5), if hot { t.press } else { t.hover });
            gfx::round_frame(dc, r, self.s(5), t.border);
        }
        gfx::text(dc, text, r, if main { t.accent_text } else { t.text }, self.fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
    /// A drawing of ours as an icon: smooth, in any colour.
    fn vector(&self, dc: HDC, r: &RECT, items: &[Item]) {
        let (w, h) = (gfx::width(r), gfx::height(r));
        let mut p = ink::Piece { r: gfx::rc(0, 0, w, h), px: vec![0; (w * h * 4).max(0) as usize] };
        items.iter().for_each(|i| p.draw(i));
        let px: Vec<u32> = p.px.chunks_exact(4).map(|c| (0..3).fold((c[3] as u32) << 24, |v, k| v | (c[k] as u32 * c[3] as u32 / 255) << (8 * k))).collect();
        gfx::blend_pixels(dc, r.left, r.top, w, h, &px);
    }
    fn shape_icon(&self, dc: HDC, k: Kind, r: &RECT, c: COLORREF, fill: Option<u32>) {
        let u = self.dpi as f32 / 96.0;
        let (x, y) = (gfx::width(r) as f32 / 2.0, gfx::height(r) as f32 / 2.0);
        let (dx, dy) = if k == Kind::Ellipse { (7.0 * u, 7.0 * u) } else { (7.5 * u, 6.0 * u) };
        let c = Some((c & 255) << 16 | c & 0xFF00 | c >> 16 & 255);
        self.vector(dc, r, &[Item { kind: k, pts: vec![pt(x - dx, y + dy), pt(x + dx, y - dy)], size: 1.4 * u, line: c, fill }]);
    }
    /// Lines of text in the corners of a frame.
    fn text_icon(&self, dc: HDC, r: &RECT, c: COLORREF) {
        let u = self.dpi as f32 / 96.0;
        let (x, y) = (gfx::width(r) as f32 / 2.0, gfx::height(r) as f32 / 2.0);
        let c = Some((c & 255) << 16 | c & 0xFF00 | c >> 16 & 255);
        let l = |a: f32, b: f32, d: f32, e: f32| Item { kind: Kind::Line, pts: vec![pt(x + a * u, y + b * u), pt(x + d * u, y + e * u)], size: 1.3 * u, line: c, fill: None };
        let mut v = vec![l(-3.5, -3.0, 3.5, -3.0), l(-3.5, 0.0, 3.5, 0.0), l(-3.5, 3.0, 1.0, 3.0)];
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            v.push(l(7.0 * sx, 7.0 * sy, 3.5 * sx, 7.0 * sy));
            v.push(l(7.0 * sx, 7.0 * sy, 7.0 * sx, 3.5 * sy));
        }
        self.vector(dc, r, &v);
    }
    fn draw_panel(&self, dc: HDC, t: &Theme) {
        let Some((r, hits, texts)) = self.panel() else { return };
        let s = |v| self.s(v);
        gfx::round_fill(dc, &r, s(8), t.flyout);
        gfx::round_frame(dc, &r, s(8), t.border);
        for (r, text) in &texts {
            gfx::label(dc, text, r, t.dim, self.fonts.small);
        }
        for (h, r) in &hits {
            let swatch = |c: Option<u32>, on: bool| {
                if on || self.hot == Some(*h) {
                    gfx::pill(dc, &gfx::inflate(r, -s(2), -s(2)), s(2) as f32, if on { t.accent } else { t.scroll });
                }
                let d = gfx::inflate(r, -s(6), -s(6));
                match c {
                    Some(c) => {
                        gfx::pill(dc, &d, 0.0, cr(c));
                        gfx::pill(dc, &d, 1.0, gfx::blend(t.dim, t.flyout, 0.5));
                    }
                    None => {
                        gfx::pill(dc, &d, 1.0, t.dim);
                        let (w, h) = (gfx::width(&d) as f32, gfx::height(&d) as f32);
                        self.vector(dc, &d, &[Item { kind: Kind::Line, pts: vec![pt(w * 0.2, h * 0.8), pt(w * 0.8, h * 0.2)], size: self.dpi as f32 / 64.0, line: Some(0xE61B1B), fill: None }]);
                    }
                }
            };
            match *h {
                Hit::Color(i) => match self.tool {
                    Tool::Pen => swatch(Some(PEN[i as usize]), self.prefs.pen.0 == PEN[i as usize]),
                    Tool::Marker => swatch(Some(MARKER[i as usize]), self.prefs.marker.0 == MARKER[i as usize]),
                    _ => swatch(SHAPE[i as usize], self.prefs.line == SHAPE[i as usize]),
                },
                Hit::Fill(i) => swatch(SHAPE[i as usize], self.prefs.fill == SHAPE[i as usize]),
                Hit::Kind(i) => {
                    let i = KINDS[i as usize];
                    self.back(dc, *h, r, self.prefs.shape == i, t);
                    self.shape_icon(dc, i, r, t.text, None);
                }
                Hit::Size => {
                    let (v, lim) = self.size();
                    let f = (v - lim.0) / (lim.1 - lim.0);
                    let y = (r.top + r.bottom) / 2;
                    let k = s(8);
                    let x = r.left + k + ((gfx::width(r) - 2 * k) as f32 * f) as i32;
                    gfx::pill(dc, &gfx::rc(r.left, y - s(2), r.right, y + s(2)), 0.0, t.scroll);
                    gfx::pill(dc, &gfx::rc(r.left, y - s(2), x, y + s(2)), 0.0, t.accent);
                    gfx::pill(dc, &gfx::rc(x - k, y - k, x + k, y + k), 0.0, t.accent);
                }
                Hit::EraseAll => self.push_button(dc, *h, r, tr!("Erase all ink"), false, t),
                _ => {}
            }
        }
    }
    fn draw_canvas(&self, dc: HDC, t: &Theme) {
        let c = self.lay.canvas;
        gfx::fill(dc, &c, canvas_color(t));
        let mid = |dy: i32, h: i32| gfx::rc(c.left + self.s(16), (c.top + c.bottom) / 2 + self.s(dy), c.right - self.s(16), (c.top + c.bottom) / 2 + self.s(dy + h));
        let center = DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS;
        match &self.content {
            Content::Empty => {
                gfx::text(dc, if self.video { tr!("Record your screen") } else { tr!("Capture your screen") }, &mid(-40, 30), t.text, self.fonts.big, center);
                gfx::text(dc, tr!("Click New or press Ctrl+N to start. Win+Shift+S works from anywhere."), &mid(-4, 22), t.dim, self.fonts.ui, center);
                gfx::text(dc, tr!("To edit a picture you have, drop it here or press Ctrl+O."), &mid(18, 22), t.dim, self.fonts.ui, center);
            }
            Content::Loading(p) => gfx::text(dc, &tf!("Opening {0}...", file_name(p)), &mid(-11, 22), t.dim, self.fonts.ui, center),
            Content::Video { key, player } => {
                let area = self.screen();
                if let Some(f) = player.as_ref().and_then(|p| p.frame()) {
                    f.draw(dc, &area);
                } else {
                    match crate::thumbs::lookup(key) {
                        crate::thumbs::Look::Ready(th) if th.w <= gfx::width(&area) && th.h <= gfx::height(&area) => crate::thumbs::draw_in(dc, &th, &area, false),
                        _ => gfx::glyph(dc, self.fonts.icon_xl, super::glyph::VIDEO, &area, t.dim),
                    }
                }
                if let Some(e) = player.as_ref().and_then(|p| p.state().error) {
                    gfx::text(dc, &e, &gfx::rc(c.left + self.s(16), c.bottom - self.s(112), c.right - self.s(16), c.bottom - self.s(84)), t.text, self.fonts.ui, center);
                }
            }
            Content::Picture(_, None) => gfx::text(dc, tr!("There isn't enough memory to show this picture."), &mid(-11, 22), t.dim, self.fonts.ui, center),
            Content::Picture(_, Some(dib)) => unsafe {
                let saved = SaveDC(dc);
                IntersectClipRect(dc, c.left, c.top, c.right, c.bottom);
                self.draw_picture(dc, dib);
                self.draw_words(dc, t);
                self.draw_crop(dc, t);
                RestoreDC(dc, saved);
            },
        }
    }
    unsafe fn draw_picture(&self, dc: HDC, dib: &Dib) {
        let (src, c) = (self.src(), self.lay.canvas);
        let mut s = src;
        if self.zoom >= 1.0 {
            // whole pixels, and only those in sight: enlarged pictures get huge
            let (a, b) = (self.to_img(c.left, c.top), self.to_img(c.right, c.bottom));
            s = ink::both(&src, &gfx::rc(a.x.floor() as i32 - 1, a.y.floor() as i32 - 1, b.x.ceil() as i32 + 1, b.y.ceil() as i32 + 1));
            if ink::is_empty(&s) {
                return;
            }
            SetStretchBltMode(dc, 3 /*COLORONCOLOR*/);
        } else {
            SetStretchBltMode(dc, HALFTONE);
            SetBrushOrgEx(dc, 0, 0, std::ptr::null_mut());
        }
        let d = self.to_view(&s);
        if gfx::width(&d) == gfx::width(&s) && gfx::height(&d) == gfx::height(&s) {
            BitBlt(dc, d.left, d.top, gfx::width(&d), gfx::height(&d), dib.dc, s.left, s.top, SRCCOPY);
        } else {
            StretchBlt(dc, d.left, d.top, gfx::width(&d), gfx::height(&d), dib.dc, s.left, s.top, gfx::width(&s), gfx::height(&s), SRCCOPY);
        }
    }
    fn draw_words(&self, dc: HDC, t: &Theme) {
        let Some(w) = &self.words else { return };
        for (i, word) in w.list.iter().enumerate() {
            let r = gfx::inflate(&self.to_view(&word.r), 2, 2);
            let on = w.sel.is_some_and(|(a, b)| i >= a.min(b) && i <= a.max(b));
            gfx::alpha_fill(dc, &r, t.accent, if on { 110 } else { 34 });
        }
    }
    fn draw_crop(&self, dc: HDC, t: &Theme) {
        let Some(crop) = &self.crop else { return };
        let (all, r) = (self.to_view(&self.src()), self.to_view(crop));
        for d in [gfx::rc(all.left, all.top, all.right, r.top), gfx::rc(all.left, r.bottom, all.right, all.bottom), gfx::rc(all.left, r.top, r.left, r.bottom), gfx::rc(r.right, r.top, all.right, r.bottom)] {
            gfx::alpha_fill(dc, &d, 0, 150);
        }
        for i in 0..self.s(2).max(1) {
            gfx::frame(dc, &gfx::inflate(&r, i, i), t.accent);
        }
        for (_, k) in self.handles() {
            gfx::pill(dc, &k, 0.0, t.accent);
            gfx::pill(dc, &gfx::inflate(&k, -self.s(2), -self.s(2)), 0.0, 0xFFFFFF);
        }
        let label = format!("{} x {}", gfx::width(crop), gfx::height(crop));
        let w = gfx::measure(dc, self.fonts.small, &label) + self.s(14);
        let b = gfx::rcw((r.left + r.right - w) / 2, (r.bottom + self.s(10)).min(self.lay.canvas.bottom - self.s(26)), w, self.s(22));
        gfx::round_fill(dc, &b, self.s(4), t.flyout);
        gfx::text(dc, &label, &b, t.text, self.fonts.small, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
    }
    /// The handles of the crop frame, with the edges each one moves; corners first.
    fn handles(&self) -> Vec<(u8, RECT)> {
        let Some(c) = &self.crop else { return vec![] };
        let r = self.to_view(c);
        let k = self.s(7);
        let (mx, my) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        [(3, r.left, r.top), (6, r.right, r.top), (9, r.left, r.bottom), (12, r.right, r.bottom), (1, r.left, my), (4, r.right, my), (2, mx, r.top), (8, mx, r.bottom)].into_iter().map(|(e, x, y)| (e, gfx::rc(x - k, y - k, x + k, y + k))).collect()
    }
    /// The edges of the crop frame at a point: a handle, near an edge, or inside (all).
    fn edges_at(&self, x: i32, y: i32) -> Option<u8> {
        let r = self.to_view(self.crop.as_ref()?);
        let m = self.s(6);
        if let Some(h) = self.handles().into_iter().find(|h| gfx::hit(&gfx::inflate(&h.1, m, m), x, y)) {
            return Some(h.0);
        }
        if !gfx::hit(&gfx::inflate(&r, m, m), x, y) {
            return None;
        }
        let e = (((x - r.left).abs() <= m) as u8) | ((y - r.top).abs() <= m) as u8 * 2 | ((x - r.right).abs() <= m) as u8 * 4 | ((y - r.bottom).abs() <= m) as u8 * 8;
        Some(if e == 0 { 15 } else { e })
    }

    // -------------------------------------------------------------- content
    fn say(&mut self, text: &str) {
        self.note = Some(text.to_string());
        if self.hwnd != 0 {
            unsafe { SetTimer(self.hwnd, T_NOTE, 3000 + 40 * text.len() as u32, std::ptr::null()) };
            invalidate(self.hwnd);
        }
    }
    fn reset(&mut self) {
        self.crop = None;
        self.words = None;
        self.serial += 1;
        self.live = None;
        self.drag = Drag::None;
        self.panel = false;
        self.focus = None;
        self.fit = true;
    }
    fn set_picture(&mut self, w: u32, h: u32, px: Vec<u8>, path: Option<String>) {
        self.reset();
        let doc = Doc::new(w as i32, h as i32, px, path.is_some());
        self.copied = Some(doc.now.clone());
        self.copy_again = None;
        if self.tool == Tool::None {
            // ready to draw
            self.tool = Tool::Pen;
        }
        let all = doc.full();
        let dib = Dib::new(doc.w, doc.h);
        self.path = path;
        self.content = Content::Picture(Box::new(doc), dib);
        self.present(&all);
        self.refresh();
    }
    fn set_video(&mut self, path: &str) {
        self.reset();
        let md = std::fs::metadata(path).ok();
        let size = md.as_ref().map_or(0, |m| m.len());
        use std::os::windows::fs::MetadataExt;
        let (time, attrs) = md.as_ref().map_or((0, 0), |m| (m.last_write_time(), m.file_attributes()));
        let key = crate::thumbs::Key::new(path, time, size, self.s(420));
        if self.hwnd != 0 && crate::thumbs::eligible(path, &ext_of(file_name(path)), attrs) {
            crate::thumbs::want(self.hwnd, M_THUMB, 0, vec![(key.clone(), path.to_string())]);
        }
        self.path = Some(path.to_string());
        self.tool = Tool::None;
        self.content = Content::Video { key, player: None };
        self.relayout();
        if self.hwnd != 0 {
            let r = self.screen();
            let p = Player::open(self.hwnd, M_PLAYER, path, (gfx::width(&r), gfx::height(&r)), self.muted);
            if let Content::Video { player, .. } = &mut self.content {
                *player = Some(p);
            }
        }
        self.refresh();
    }
    fn open(&mut self, path: &str) {
        let path = path.trim_matches('"');
        if VIDEOS.contains(&ext_of(file_name(path)).as_str()) && path_exists(path) {
            return self.set_video(path);
        }
        self.reset();
        self.path = None;
        self.content = Content::Loading(path.to_string());
        self.refresh();
        let (hwnd, path) = (self.hwnd, path.to_string());
        std::thread::spawn(move || {
            com_init();
            let res = media::load_picture(&path);
            post_box(hwnd, M_LOADED, 0, Loaded { path, res });
        });
    }
    /// Before the picture goes away: with unsaved changes ask. True: go on now. When the user
    /// wants to save first, `after` happens once that is done.
    fn may_leave(&mut self, after: After) -> bool {
        if !self.modified() {
            return true;
        }
        match self.ask(tr!("Save your changes to this snip?"), MB_YESNOCANCEL | MB_ICONQUESTION) {
            IDYES => {
                self.save_as(after);
                false
            }
            IDNO => true,
            _ => false,
        }
    }
    fn ask(&mut self, text: &str, flags: u32) -> i32 {
        self.modal += 1;
        let r = message_box(self.hwnd, text, TITLE, flags);
        self.modal -= 1;
        r
    }
    fn close(&mut self) {
        if self.modal > 0 {
            return;
        }
        if let Some(s) = &mut self.saving {
            // the file first
            s.after = After::Close;
            return;
        }
        if self.may_leave(After::Close) {
            unsafe { DestroyWindow(self.hwnd) };
        }
    }

    // -------------------------------------------------------------- snips
    fn snip_mode(&self) -> Mode {
        if self.all_next && !self.video && crate::taskbar::monitors().len() > 1 {
            return Mode::All;
        }
        if self.video && matches!(self.prefs.mode, Mode::Free | Mode::All) {
            return Mode::Rect;
        }
        self.prefs.mode
    }
    fn new_snip(&mut self) {
        if self.away || self.saving.is_some() || !self.may_leave(After::New) {
            return;
        }
        self.go_away();
    }
    fn go_away(&mut self) {
        self.away = true;
        self.play(false);
        crate::tooltip::hide();
        unsafe {
            ShowWindow(self.hwnd, SW_HIDE);
            // long enough for the window to be gone from the screen
            SetTimer(self.hwnd, T_SNIP, (self.prefs.delay * 1000).max(300), std::ptr::null());
        }
    }
    fn come_back(&mut self) {
        self.away = false;
        unsafe { ShowWindow(self.hwnd, SW_SHOW) };
        force_foreground(self.hwnd);
        self.refresh();
    }
    fn snipped(&mut self, o: Outcome) {
        // what was chosen here was for that snip (and the setting may have changed meanwhile)
        crate::config::reload();
        self.video = super::fixed_start().unwrap_or(self.video);
        match o {
            Outcome::Cancelled => {}
            Outcome::Picture { w, h, px, file, copied } => {
                let note = match (&file, copied) {
                    (Ok(p), true) => tf!("Saved as {0} and copied", file_name(p)),
                    (Ok(p), false) => tf!("Saved as {0}", file_name(p)),
                    (Err(e), true) => tf!("Copied, but not saved: {0}", e),
                    (Err(e), false) => tf!("Not saved: {0}", e),
                };
                self.set_picture(w, h, px, file.ok());
                self.say(&note);
            }
            Outcome::Video(Ok(p)) => self.set_video(&p),
            Outcome::Video(Err(e)) => self.say(&tf!("Nothing was recorded: {0}", e)),
        }
        self.come_back();
    }

    // -------------------------------------------------------------- files
    /// Write the picture on a thread; `keep`: it is the user's file from now on.
    fn write(&mut self, path: String, keep: bool, after: After) {
        if self.saving.is_some() {
            return self.say(tr!("Still saving."));
        }
        let Some(d) = self.doc() else { return };
        let (w, h, px) = d.export();
        let state = keep.then(|| d.now.clone());
        self.saving = Some(Saving { state, path: path.clone(), after });
        let hwnd = self.hwnd;
        std::thread::spawn(move || {
            com_init();
            post_box(hwnd, M_WRITTEN, 0, media::save_picture(&path, w, h, &px));
        });
    }
    fn written(&mut self, res: Result<(), String>) {
        let Some(s) = self.saving.take() else { return };
        if let Err(e) = res {
            warn!("snip editor: writing {} failed: {e}", s.path);
            self.ask(&tf!("{0} couldn't be saved.\n\n{1}", file_name(&s.path), e), MB_ICONERROR);
            return;
        }
        if let Some(state) = s.state {
            if let Some(d) = self.doc_mut() {
                d.set_saved(state);
            }
            self.path = Some(s.path.clone());
            self.say(&tf!("Saved as {0}", file_name(&s.path)));
            self.refresh();
        }
        match s.after {
            After::Nothing => {}
            After::Close => self.close(),
            After::New => self.new_snip(),
            After::Load(p) => self.open(&p),
            After::OpenIn(p) => self.open_in(p, &s.path),
            After::Share => self.share_file(&s.path),
        }
    }
    fn save_as(&mut self, after: After) {
        let (dir, name) = match &self.path {
            Some(p) => (parent_path(p).unwrap_or_default(), file_name(p).to_string()),
            None => {
                let p = media::output_path(&folders::PICTURES, "%USERPROFILE%\\Pictures", "Screenshots", tr!("Screenshot"), "png");
                (parent_path(&p).unwrap_or_default(), file_name(&p).to_string())
            }
        };
        if self.is_video() {
            let Some(from) = self.path.clone() else { return };
            let ext = ext_of(&name);
            self.modal += 1;
            let to = file_dialog(self.hwnd, true, &dir, &name, &[(tr!("Video"), &format!("*.{ext}"))], 1, &ext);
            self.modal -= 1;
            let Some(to) = to.filter(|t| !same_path(t, &from)) else { return };
            self.say(tr!("Copying..."));
            let hwnd = self.hwnd;
            std::thread::spawn(move || {
                let r = media::write_whole(&to, |tmp| std::fs::copy(&from, tmp).map(|_| ()).map_err(|e| e.to_string()));
                post_box(hwnd, M_NOTE, 0, r.map_or_else(|e| tf!("The video couldn't be saved: {0}", e), |_| tf!("Saved as {0}", file_name(&to))));
            });
            return;
        }
        if self.doc().is_none() {
            return;
        }
        let (stem, ext) = split_ext(&name);
        let kind = match ext.to_ascii_lowercase().as_str() {
            ".jpg" | ".jpeg" | ".jpe" | ".jfif" => 2,
            ".bmp" | ".dib" => 3,
            _ => 1,
        };
        let name = if kind == 1 { format!("{stem}.png") } else { name.clone() };
        self.modal += 1;
        let to = file_dialog(self.hwnd, true, &dir, &name, &[(tr!("PNG picture"), "*.png"), (tr!("JPEG picture"), "*.jpg;*.jpeg;*.jpe;*.jfif"), (tr!("Bitmap"), "*.bmp;*.dib")], kind, "png");
        self.modal -= 1;
        let Some(mut to) = to else { return };
        if !["png", "jpg", "jpeg", "jpe", "jfif", "bmp", "dib"].contains(&ext_of(file_name(&to)).as_str()) {
            // another ending was typed: the picture is a PNG, so it is called one
            to.push_str(".png");
            if path_exists(&to) && self.ask(&tf!("{0} already exists. Replace it?", file_name(&to)), MB_YESNO | MB_ICONWARNING) != IDYES {
                return;
            }
        }
        self.write(to, true, after);
    }
    fn open_dialog(&mut self) {
        let dir = self.path.as_ref().and_then(|p| parent_path(p)).or_else(|| known_folder(&folders::PICTURES).map(|p| join_path(&p, "Screenshots")).filter(|p| is_dir(p))).unwrap_or_default();
        let list = |e: &[&str]| e.iter().map(|e| format!("*.{e}")).collect::<Vec<_>>().join(";");
        let (p, v) = (list(PICTURES), list(VIDEOS));
        self.modal += 1;
        let f = file_dialog(self.hwnd, false, &dir, "", &[(tr!("Pictures and videos"), &format!("{p};{v}")), (tr!("All files"), "*.*")], 1, "");
        self.modal -= 1;
        if let Some(f) = f {
            self.load(f);
        }
    }
    fn load(&mut self, f: String) {
        if self.saving.is_none() && self.may_leave(After::Load(f.clone())) {
            self.open(&f);
        }
    }
    fn copy(&mut self) {
        if let Some(w) = &self.words {
            if !w.busy && !w.list.is_empty() {
                return self.copy_text();
            }
        }
        if let (true, Some(p)) = (self.is_video(), self.path.clone()) {
            let ok = fileops::copy_to_clipboard(self.hwnd, &[Ep::Local(p)], false);
            return self.say(if ok { tr!("The video file is copied") } else { tr!("Another program is using the clipboard. Try again.") });
        }
        self.copy_picture(true);
    }
    /// Put the picture on the clipboard, on a thread, one at a time so that the newest stays.
    /// `tell`: the user asked for it, so say that it worked.
    fn copy_picture(&mut self, tell: bool) {
        if self.copying.is_some() {
            self.copy_again = Some(tell || self.copy_again == Some(true));
            return;
        }
        let Some(d) = self.doc() else { return };
        let (w, h, px) = d.export();
        self.copied = Some(d.now.clone());
        let hwnd = self.hwnd;
        self.copying = Some(std::thread::spawn(move || {
            let ok = media::copy_picture(w, h, &px);
            unsafe { PostMessageW(hwnd, M_COPIED, ok as usize, tell as isize) };
        }));
    }
    fn picture_copied(&mut self, ok: bool, tell: bool) {
        self.copying = None;
        if let Some(t) = self.copy_again.take() {
            return self.copy_picture(t || tell);
        }
        if !ok {
            // the next change, or Copy, tries again
            self.copied = None;
            self.say(tr!("Another program is using the clipboard. Choose Copy to try again."));
        } else if tell {
            self.say(tr!("Copied"));
        }
    }
    /// The window closes: the last change still has to get to the clipboard.
    fn finish_copy(&mut self) {
        let Some(t) = self.copying.take() else { return };
        let start = std::time::Instant::now();
        while !t.is_finished() && start.elapsed().as_secs() < 3 {
            // not `join`: emptying the clipboard may send a message to a window of this thread
            unsafe {
                let mut m: MSG = std::mem::zeroed();
                PeekMessageW(&mut m, 0, 0, 0, 0);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if self.copy_again.take().is_some() {
            if let Some(d) = self.doc() {
                let (w, h, px) = d.export();
                media::copy_picture(w, h, &px);
            }
        }
    }

    // -------------------------------------------------------------- other programs
    /// Open the picture in another program: the file itself, or with unsaved changes a new file
    /// next to it, so the original stays as it is.
    fn edit_in(&mut self, p: Program) {
        match self.path.clone().filter(|_| !self.modified()) {
            Some(f) => self.open_in(p, &f),
            None => {
                let to = match &self.path {
                    Some(f) => free_name(&parent_path(f).unwrap_or_default(), &tf!("{0} (edited)", split_ext(file_name(f)).0), "png"),
                    None => media::output_path(&folders::PICTURES, "%USERPROFILE%\\Pictures", "Screenshots", tr!("Screenshot"), "png"),
                };
                self.write(to, true, After::OpenIn(p));
            }
        }
    }
    fn open_in(&mut self, p: Program, file: &str) {
        let ok = match p {
            Program::Paint => self.paint.as_ref().is_some_and(|e| shell_exec(self.hwnd, e, &format!("\"{file}\""), None, None)),
            Program::Choose => {
                crate::openwith::open(file);
                true
            }
            Program::Handler(i) => self.programs.get(i).is_some_and(|h| unsafe {
                let items = fileops::parse_pidls(&[file.to_string()]);
                AllowSetForegroundWindow(u32::MAX);
                // IAssocHandler::Invoke
                let invoke: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = h.f(8);
                fileops::ui_object(self.hwnd, &items, &fileops::IID_IDATAOBJECT).is_some_and(|d| invoke(h.0, d.0) >= 0)
            }),
        };
        if !ok {
            self.say(tr!("The program couldn't be started."));
        }
    }
    /// The programs Windows recommends for PNG pictures.
    fn program_items(&mut self) -> Vec<PItem> {
        self.programs.clear();
        let mut v = vec![];
        if self.paint.is_some() {
            v.push(PItem::new(1, tr!("Paint"), Icon::Glyph('\u{E790}')));
            v.push(PItem::sep());
        }
        unsafe {
            let mut p = std::ptr::null_mut();
            if SHAssocEnumHandlers(wz(".png").as_ptr(), 1 /*ASSOC_FILTER_RECOMMENDED*/, &mut p) == 0 && !p.is_null() {
                let en = Com(p);
                let next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT = en.f(3);
                while self.programs.len() < 16 {
                    let (mut p, mut n) = (std::ptr::null_mut(), 0);
                    if next(en.0, 1, &mut p, &mut n) != 0 || n == 0 || p.is_null() {
                        break;
                    }
                    let h = Com(p);
                    // IAssocHandler: GetUIName, GetIconLocation
                    let name: unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT = h.f(4);
                    let place: unsafe extern "system" fn(*mut c_void, *mut *mut u16, *mut i32) -> HRESULT = h.f(5);
                    let mut s = std::ptr::null_mut();
                    if name(h.0, &mut s) != 0 {
                        continue;
                    }
                    let label = take_cotask_str(s);
                    let (mut s, mut i) = (std::ptr::null_mut(), 0);
                    let icon = if place(h.0, &mut s, &mut i) == 0 { Some(take_cotask_str(s)).filter(|p| !p.is_empty() && !p.starts_with('@')) } else { None };
                    if self.paint.is_some() && label.eq_ignore_ascii_case("paint") {
                        continue;
                    }
                    let icon = icon.map_or(Icon::None, |p| crate::ctxmenu::path_icon(&format!("{p},{i}"), self.s(16)));
                    v.push(PItem::new(100 + self.programs.len() as u32, &label.replace('&', "&&"), icon));
                    self.programs.push(h);
                }
            }
        }
        v.push(PItem::sep());
        v.push(PItem::new(2, tr!("Choose another app..."), Icon::Glyph('\u{E7AC}')));
        v
    }
    fn share(&mut self) {
        match self.path.clone().filter(|_| !self.modified()) {
            Some(f) => self.share_file(&f),
            None => {
                // a copy: sharing isn't saving
                let dir = temp_folder();
                let _ = std::fs::create_dir_all(&dir);
                let name = self.path.as_ref().map_or(tr!("Screenshot").to_string(), |p| split_ext(file_name(p)).0.to_string());
                self.write(free_name(&dir, &name, "png"), false, After::Share);
            }
        }
    }
    fn share_file(&mut self, path: &str) {
        let (hwnd, path, picture) = (self.hwnd, path.to_string(), !self.is_video());
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 0 /*COINIT_MULTITHREADED*/) };
            post_box(hwnd, M_SHARE, 0, share::File::open(&path, picture));
        });
    }
    fn print(&mut self) {
        let Some(d) = self.doc() else { return };
        let (w, h, px) = d.export();
        let name = self.path.as_ref().map_or(TITLE.to_string(), |p| file_name(p).to_string());
        self.modal += 1;
        let dc = printer(self.hwnd);
        self.modal -= 1;
        let dc = match dc {
            Ok(Some(dc)) => dc,
            Ok(None) => return,
            Err(e) => return self.say(&e),
        };
        self.say(tr!("Printing..."));
        let hwnd = self.hwnd;
        std::thread::spawn(move || {
            let r = print_picture(dc, &name, w as i32, h as i32, px);
            unsafe { DeleteDC(dc) };
            post_box(hwnd, M_NOTE, 0, r.map_or_else(|e| tf!("Printing failed: {0}", e), |_| tr!("Sent to the printer").to_string()));
        });
    }

    // -------------------------------------------------------------- text
    fn read_text(&mut self) {
        if self.words.is_some() {
            self.words = None;
            self.serial += 1;
            return self.refresh();
        }
        let Some(d) = self.doc() else { return };
        let (w, h, mut px) = d.export();
        self.crop = None;
        self.tool = Tool::None;
        self.panel = false;
        self.serial += 1;
        self.words = Some(Words { list: vec![], sel: None, busy: true });
        self.say(tr!("Looking for text..."));
        self.refresh();
        let (hwnd, serial) = (self.hwnd, self.serial);
        std::thread::spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 0 /*COINIT_MULTITHREADED*/) };
            ink::on_white(&mut px);
            post_box(hwnd, M_TEXT, 0, (serial, ocr::read(w, h, &px)));
        });
    }
    fn text_read(&mut self, serial: u32, res: Result<Vec<ocr::Word>, String>) {
        if serial != self.serial {
            return; // the picture changed meanwhile
        }
        match res {
            Ok(mut list) if !list.is_empty() => {
                let c = self.src();
                for w in &mut list {
                    w.r = gfx::rc(w.r.left + c.left, w.r.top + c.top, w.r.right + c.left, w.r.bottom + c.top);
                }
                self.note = None;
                self.words = Some(Words { list, sel: None, busy: false });
            }
            Ok(_) => {
                self.words = None;
                self.say(tr!("There is no text in this picture."));
            }
            Err(e) => {
                self.words = None;
                self.say(&e);
            }
        }
        self.refresh();
    }
    fn copy_text(&mut self) {
        let Some(w) = &self.words else { return };
        let (a, b) = w.sel.unwrap_or((0, w.list.len().saturating_sub(1)));
        let text = ocr::text(&w.list[a.min(b)..=a.max(b)]);
        fileops::set_clipboard_text(self.hwnd, &text);
        self.say(tr!("Text copied"));
    }
    /// The word at a point, or the nearest one.
    fn word_at(&self, x: i32, y: i32, exact: bool) -> Option<usize> {
        let p = self.to_img(x, y);
        let far = |r: &RECT| (p.x - p.x.clamp(r.left as f32, r.right as f32)).hypot((p.y - p.y.clamp(r.top as f32, r.bottom as f32)) * 3.0);
        let list = &self.words.as_ref()?.list;
        let i = (0..list.len()).min_by(|&a, &b| far(&list[a].r).total_cmp(&far(&list[b].r)))?;
        (!exact || far(&list[i].r) * self.zoom as f32 <= self.s(4) as f32).then_some(i)
    }

    // -------------------------------------------------------------- commands
    /// The size of the current tool and its limits.
    fn size(&self) -> (f32, (f32, f32)) {
        match self.tool {
            Tool::Marker => (self.prefs.marker.1, MARKER_SIZE),
            Tool::Shapes => (self.prefs.width, PEN_SIZE),
            _ => (self.prefs.pen.1, PEN_SIZE),
        }
    }
    fn set_size(&mut self, v: f32) {
        let lim = self.size().1;
        let v = v.round().clamp(lim.0, lim.1);
        match self.tool {
            Tool::Marker => self.prefs.marker.1 = v,
            Tool::Shapes => self.prefs.width = v,
            _ => self.prefs.pen.1 = v,
        }
        invalidate(self.hwnd);
    }
    fn slide(&mut self, x: i32) {
        let Some((_, r)) = self.panel().and_then(|p| p.1.into_iter().find(|h| h.0 == Hit::Size)) else { return };
        let k = self.s(8);
        let f = (x - r.left - k) as f32 / (gfx::width(&r) - 2 * k).max(1) as f32;
        let lim = self.size().1;
        self.set_size(lim.0 + f.clamp(0.0, 1.0) * (lim.1 - lim.0));
    }
    fn menu(&mut self, at: Hit, items: Vec<PItem>, keyboard: bool) -> u32 {
        let r = self.lay.buttons.iter().find(|b| b.0 == at).map_or(RECT::default(), |b| b.1);
        let mut p = POINT { x: r.left, y: r.bottom + self.s(4) };
        unsafe { ClientToScreen(self.hwnd, &mut p) };
        self.modal += 1;
        let c = crate::popmenu::track(self.hwnd, p.x, p.y, items, &mut |_| vec![], keyboard);
        self.modal -= 1;
        self.hot = None;
        c.unwrap_or(0)
    }
    fn undo(&mut self, back: bool) {
        if self.crop.is_some() || !matches!(self.drag, Drag::None | Drag::Press(_)) {
            return;
        }
        if let Some(d) = self.doc_mut() {
            let r = if back { d.undo() } else { d.redo() };
            self.changed(r);
        }
    }
    fn start_crop(&mut self) {
        let Some(c) = self.doc().map(|d| d.now.crop) else { return };
        self.words = None;
        self.serial += 1;
        self.panel = false;
        self.tool = Tool::None;
        self.crop = Some(c);
        self.fit = true;
        self.refresh();
    }
    fn end_crop(&mut self, apply: bool) {
        let Some(c) = self.crop.take() else { return };
        self.fit = true;
        let mut dirty = RECT::default();
        if let (true, Some(d)) = (apply, self.doc_mut()) {
            dirty = d.change(State { crop: c, ..d.now.clone() });
        }
        self.changed(dirty);
    }
    fn act(&mut self, h: Hit, keyboard: bool) {
        match h {
            Hit::New => return self.new_snip(),
            Hit::Video(v) => {
                self.video = v;
                if v {
                    self.all_next = false;
                }
                self.refresh();
            }
            Hit::Mode => {
                let now = self.snip_mode();
                let items = MODES.iter().filter(|m| (m.0 != Mode::All || !self.video && crate::taskbar::monitors().len() > 1) && (!self.video || m.0 != Mode::Free)).map(|m| PItem::new(m.0 as u32 + 1, crate::i18n::tr(m.1), Icon::Glyph(m.2)).checked(m.0 == now)).collect();
                let c = self.menu(h, items, keyboard);
                if let Some(m) = MODES.iter().find(|m| m.0 as u32 + 1 == c) {
                    self.all_next = m.0 == Mode::All;
                    if !self.all_next {
                        self.prefs.mode = m.0;
                    }
                }
            }
            Hit::Delay => {
                let items = DELAYS.iter().map(|&d| PItem::new(d + 1, &if d == 0 { tr!("No delay").to_string() } else { tf!("{0} seconds", d) }, Icon::None).checked(d == self.prefs.delay)).collect();
                let c = self.menu(h, items, keyboard);
                if c > 0 {
                    self.prefs.delay = c - 1;
                }
            }
            Hit::Tool(t) => {
                if self.crop.is_some() {
                    self.end_crop(false);
                }
                self.words = None;
                self.serial += 1;
                // the first click takes the tool, the next one opens its colours
                self.panel = if self.tool == t { !self.panel } else { keyboard };
                self.tool = t;
                if self.panel && keyboard {
                    self.focus = self.panel().and_then(|p| p.1.first().map(|h| h.0));
                }
                self.refresh();
            }
            Hit::Crop => {
                if self.crop.is_some() {
                    self.end_crop(false);
                } else {
                    self.start_crop();
                }
            }
            Hit::CropOk => self.end_crop(true),
            Hit::CropCancel => self.end_crop(false),
            Hit::Text => self.read_text(),
            Hit::TextDone => self.read_text(),
            Hit::TextCopy => self.copy_text(),
            Hit::TextAll => {
                if let Some(w) = self.words.as_mut().filter(|w| !w.list.is_empty()) {
                    w.sel = Some((0, w.list.len() - 1));
                }
            }
            Hit::Undo => self.undo(true),
            Hit::Redo => self.undo(false),
            Hit::Edit if self.paint.is_some() => self.edit_in(Program::Paint),
            Hit::Edit | Hit::EditMore => {
                let items = self.program_items();
                match self.menu(h, items, keyboard) {
                    0 => {}
                    1 => self.edit_in(Program::Paint),
                    2 => self.edit_in(Program::Choose),
                    c => self.edit_in(Program::Handler(c as usize - 100)),
                }
            }
            Hit::Save => self.save_as(After::Nothing),
            Hit::Copy => self.copy(),
            Hit::Share => self.share(),
            Hit::More => self.more(keyboard),
            Hit::Color(i) => match self.tool {
                Tool::Pen => self.prefs.pen.0 = PEN[i as usize],
                Tool::Marker => self.prefs.marker.0 = MARKER[i as usize],
                _ => {
                    self.prefs.line = SHAPE[i as usize];
                    if self.prefs.line.is_none() && self.prefs.fill.is_none() {
                        // something must be visible
                        self.prefs.fill = SHAPE[1];
                    }
                }
            },
            Hit::Fill(i) => {
                self.prefs.fill = SHAPE[i as usize];
                if self.prefs.line.is_none() && self.prefs.fill.is_none() {
                    self.prefs.line = SHAPE[1];
                }
            }
            Hit::Kind(i) => self.prefs.shape = KINDS[i as usize],
            Hit::Size => {}
            Hit::EraseAll => {
                self.panel = false;
                if let Some(d) = self.doc_mut() {
                    let r = d.change(State { items: vec![], crop: d.now.crop });
                    self.changed(r);
                }
            }
            Hit::Play => self.play_pause(),
            Hit::Mute => {
                self.muted = !self.muted;
                if let Some(p) = self.player() {
                    p.mute(self.muted);
                }
            }
            Hit::Seek => {}
            Hit::Elsewhere => {
                if let Some(p) = self.path.clone() {
                    fileops::open_file(self.hwnd, &p);
                }
            }
            Hit::Folder => self.folder(),
        }
        invalidate(self.hwnd);
    }
    fn folder(&mut self) {
        if let Some(p) = &self.path {
            shell_exec(self.hwnd, &exe_path(), &format!("/select,\"{p}\""), None, None);
        }
    }
    fn more(&mut self, keyboard: bool) {
        let (file, pic) = (self.path.is_some(), self.doc().is_some());
        let mut v = vec![PItem::new(1, "&Open...", Icon::Glyph('\u{E8E5}')).hint("Ctrl+O")];
        if file {
            v.push(PItem::new(2, if pic { tr!("Open in the default &viewer") } else { tr!("&Play in the default player") }, Icon::Glyph('\u{E8A7}')));
            v.push(PItem::new(3, "Open &folder", Icon::Glyph(gfx::g::FOLDER)));
        }
        if pic {
            v.push(PItem::new(4, "&Print...", Icon::Glyph('\u{E749}')).hint("Ctrl+P"));
            v.push(PItem::sep());
            v.push(PItem::new(5, tr!("Fit to &window"), Icon::Glyph('\u{E9A6}')).hint("Ctrl+0").checked(self.fit));
            v.push(PItem::new(6, tr!("&Actual size"), Icon::None).hint("Ctrl+1"));
        }
        v.push(PItem::sep());
        v.push(PItem::new(7, "Capture &settings", Icon::Glyph(gfx::g::SETTINGS)));
        match self.menu(Hit::More, v, keyboard) {
            1 => self.open_dialog(),
            2 => {
                if let Some(p) = self.path.clone() {
                    fileops::open_file(self.hwnd, &p);
                }
            }
            3 => self.folder(),
            4 => self.print(),
            5 => self.fit_view(),
            6 => self.actual_size(),
            7 => {
                shell_exec(self.hwnd, &exe_path(), "--settings capture", None, None);
            }
            _ => {}
        }
    }
    fn fit_view(&mut self) {
        self.fit = true;
        self.place();
        invalidate(self.hwnd);
    }
    fn actual_size(&mut self) {
        let c = self.lay.canvas;
        self.zoom_to(1.0, (c.left + c.right) / 2, (c.top + c.bottom) / 2);
    }

    // -------------------------------------------------------------- mouse
    fn press(&mut self, x: i32, y: i32) {
        self.focus = None;
        crate::tooltip::hide();
        if let Some(h) = self.hit(x, y) {
            unsafe { SetCapture(self.hwnd) };
            self.hot = Some(h);
            self.drag = match h {
                Hit::Size => Drag::Size,
                Hit::Seek => Drag::Seek(self.player().is_some_and(|p| p.state().playing)),
                _ => Drag::Press(h),
            };
            if h == Hit::Seek {
                // (still while it is dragged)
                self.play(false);
                self.seek_at(x);
            }
            if h == Hit::Size {
                self.slide(x);
            }
            return invalidate(self.hwnd);
        }
        if self.covered(x, y) {
            return;
        }
        if self.panel {
            self.panel = false;
            invalidate(self.hwnd);
        }
        if self.is_video() {
            return self.play_pause();
        }
        if self.doc().is_none() {
            return;
        }
        let p = self.to_img(x, y);
        self.drag = if let Some(c) = self.crop {
            match self.edges_at(x, y) {
                Some(e) => Drag::Frame(e, p, c),
                None => return,
            }
        } else if let Some(w) = &self.words {
            if w.busy {
                return;
            }
            let at = self.word_at(x, y, true);
            if let Some(w) = &mut self.words {
                w.sel = at.map(|i| (i, i));
            }
            invalidate(self.hwnd);
            match at {
                Some(i) => Drag::Words(i),
                None => return,
            }
        } else {
            let (kind, size, line, fill) = match self.tool {
                Tool::Pen => (Kind::Pen, self.prefs.pen.1, Some(self.prefs.pen.0), None),
                Tool::Marker => (Kind::Highlighter, self.prefs.marker.1, Some(self.prefs.marker.0), None),
                Tool::Shapes => {
                    let closed = matches!(self.prefs.shape, Kind::Rect | Kind::Ellipse);
                    (self.prefs.shape, self.prefs.width, if closed { self.prefs.line } else { self.prefs.line.or(self.prefs.fill) }, self.prefs.fill.filter(|_| closed))
                }
                Tool::Eraser => {
                    let Some(before) = self.doc().map(|d| d.now.clone()) else { return };
                    self.drag = Drag::Erase(before);
                    unsafe { SetCapture(self.hwnd) };
                    return self.erase(p);
                }
                Tool::None => return self.start_pan(x, y),
            };
            self.live = Some(Item { kind, pts: vec![p], size, line, fill });
            if self.tool != Tool::Shapes {
                self.repaint_live(RECT::default());
            }
            Drag::Draw(p)
        };
        unsafe { SetCapture(self.hwnd) };
    }
    fn start_pan(&mut self, x: i32, y: i32) {
        if self.doc().is_some() {
            self.drag = Drag::Pan(x, y, self.ox, self.oy);
            unsafe { SetCapture(self.hwnd) };
        }
    }
    fn erase(&mut self, p: Pt) {
        let reach = (self.s(5) as f64 / self.zoom) as f32;
        if let Some(d) = self.doc_mut() {
            let r = d.erase_at(p, reach);
            self.present_and_paint(&r);
        }
    }
    fn repaint_live(&mut self, before: RECT) {
        let r = self.live.as_ref().map_or(before, |i| ink::around(&before, &i.bounds()));
        let r = self.doc().map_or(r, |d| ink::both(&r, &d.full()));
        self.present_and_paint(&r);
    }
    fn moved(&mut self, x: i32, y: i32) {
        let p = self.to_img(x, y);
        match &self.drag {
            Drag::None => self.hover(x, y),
            Drag::Press(h) => {
                let on = (self.hit(x, y) == Some(*h)).then_some(*h);
                if on != self.hot {
                    self.hot = on;
                    invalidate(self.hwnd);
                }
            }
            Drag::Size => self.slide(x),
            Drag::Seek(_) => self.seek_at(x),
            Drag::Draw(from) => {
                let from = *from;
                let square = key_down(VK_SHIFT);
                let Some(i) = &mut self.live else { return };
                if i.is_shape() {
                    let before = i.bounds();
                    i.pts = vec![from, if square { straight(i.kind, from, p) } else { p }];
                    self.repaint_live(before);
                } else {
                    let l = i.pts[i.pts.len() - 1];
                    if (l.x - p.x).hypot(l.y - p.y) < 0.7 {
                        return;
                    }
                    i.pts.push(p);
                    // only the end of the stroke looks different
                    let tail = Item { pts: i.pts[i.pts.len().saturating_sub(4)..].to_vec(), ..i.clone() }.bounds();
                    let r = self.doc().map_or(tail, |d| ink::both(&tail, &d.full()));
                    self.present_and_paint(&r);
                }
            }
            Drag::Erase(_) => self.erase(p),
            Drag::Pan(x0, y0, ox, oy) => {
                (self.ox, self.oy) = (ox + (x - x0) as f64, oy + (y - y0) as f64);
                self.place();
                invalidate(self.hwnd);
            }
            Drag::Frame(e, from, was) => {
                let d = ((p.x - from.x).round() as i32, (p.y - from.y).round() as i32);
                let c = move_frame(was, *e, d, &self.src());
                self.crop = Some(c);
                invalidate(self.hwnd);
            }
            Drag::Words(a) => {
                let a = *a;
                let b = self.word_at(x, y, false).unwrap_or(a);
                if let Some(w) = &mut self.words {
                    w.sel = Some((a, b));
                }
                invalidate(self.hwnd);
            }
        }
    }
    fn hover(&mut self, x: i32, y: i32) {
        let h = self.hit(x, y);
        if h != self.hot {
            self.hot = h;
            crate::tooltip::hide();
            unsafe {
                if h.is_some() {
                    SetTimer(self.hwnd, T_TIP, 600, std::ptr::null());
                } else {
                    KillTimer(self.hwnd, T_TIP);
                }
            }
            invalidate(self.hwnd);
        }
    }
    fn released(&mut self, x: i32, y: i32) {
        let d = std::mem::replace(&mut self.drag, Drag::None);
        if matches!(d, Drag::None) {
            return;
        }
        unsafe { ReleaseCapture() };
        match d {
            Drag::Press(h) if self.hit(x, y) == Some(h) => self.act(h, false),
            Drag::Seek(playing) => self.play(playing),
            Drag::Draw(_) => {
                if let Some(i) = self.live.take() {
                    // a shape needs two corners; ink next to the picture is none
                    let seen = self.doc().is_some_and(|d| !ink::is_empty(&ink::both(&i.bounds(), &d.now.crop)));
                    if seen && (!i.is_shape() || i.pts.len() > 1) {
                        let r = self.doc_mut().map_or(RECT::default(), |d| d.add(i));
                        self.changed(r);
                    } else {
                        let r = self.doc().map_or(RECT::default(), |d| ink::both(&i.bounds(), &d.full()));
                        self.present_and_paint(&r);
                    }
                }
            }
            Drag::Erase(before) => {
                if let Some(d) = self.doc_mut() {
                    d.end_erase(before);
                }
                self.changed(RECT::default());
            }
            _ => invalidate(self.hwnd),
        }
    }
    /// The mouse was taken away in the middle of something.
    fn drop_drag(&mut self) {
        match std::mem::replace(&mut self.drag, Drag::None) {
            Drag::Seek(playing) => self.play(playing),
            Drag::Draw(_) => {
                let r = self.live.take().map_or(RECT::default(), |i| i.bounds());
                let r = self.doc().map_or(r, |d| ink::both(&r, &d.full()));
                self.present_and_paint(&r);
            }
            Drag::Erase(before) => {
                if let Some(d) = self.doc_mut() {
                    d.end_erase(before);
                }
                self.changed(RECT::default());
            }
            _ => {}
        }
    }
    fn cursor(&self) -> usize {
        let mut p = cursor_pos();
        unsafe { ScreenToClient(self.hwnd, &mut p) };
        if matches!(self.drag, Drag::Pan(..)) {
            return IDC_SIZEALL;
        }
        if self.doc().is_none() || self.covered(p.x, p.y) {
            return IDC_ARROW;
        }
        if self.crop.is_some() {
            return match self.edges_at(p.x, p.y) {
                Some(3 | 12) => IDC_SIZENWSE,
                Some(6 | 9) => IDC_SIZENESW,
                Some(1 | 4) => IDC_SIZEWE,
                Some(2 | 8) => IDC_SIZENS,
                Some(_) => IDC_SIZEALL,
                None => IDC_ARROW,
            };
        }
        if self.words.is_some() {
            return if self.word_at(p.x, p.y, true).is_some() { IDC_IBEAM } else { IDC_ARROW };
        }
        if self.tool == Tool::None { IDC_ARROW } else { IDC_CROSS }
    }
    fn tip(&self, h: Hit) -> String {
        match h {
            Hit::New => tr!("Take a new snip (Ctrl+N)"),
            Hit::Video(false) => tr!("Take pictures"),
            Hit::Video(true) => tr!("Record videos"),
            Hit::Mode => return tf!("Shape of the snip: {0}", MODES.iter().find(|m| m.0 == self.snip_mode()).map_or("", |m| crate::i18n::tr(m.1))),
            Hit::Delay => tr!("Wait before the snip"),
            Hit::Tool(Tool::Pen) => tr!("Pen (click again for colors and size)"),
            Hit::Tool(Tool::Marker) => tr!("Highlighter (click again for colors and size)"),
            Hit::Tool(Tool::Eraser) => tr!("Eraser (click again to erase everything)"),
            Hit::Tool(_) => tr!("Shapes (click again for shape, colors and size)"),
            Hit::Crop => tr!("Crop"),
            Hit::Text => tr!("Find text to select and copy"),
            Hit::Undo => tr!("Undo (Ctrl+Z)"),
            Hit::Redo => tr!("Redo (Ctrl+Y)"),
            Hit::Edit => self.edit_label(),
            Hit::EditMore => tr!("Edit in another program"),
            Hit::Save => tr!("Save as (Ctrl+S)"),
            Hit::Copy => tr!("Copy (Ctrl+C)"),
            Hit::Share => tr!("Share"),
            Hit::More => tr!("More"),
            Hit::Play if self.player().is_some_and(|p| p.state().playing) => tr!("Pause (Space)"),
            Hit::Play => tr!("Play (Space)"),
            Hit::Mute if self.muted => tr!("Turn the sound on (M)"),
            Hit::Mute => tr!("Turn the sound off (M)"),
            Hit::Folder => tr!("Open folder"),
            _ => "",
        }
        .to_string()
    }
    fn show_tip(&self) {
        let Some(h) = self.hot else { return };
        let floats = if self.is_video() { self.floats().1 } else { vec![] };
        let Some((_, r)) = self.lay.buttons.iter().chain(&floats).find(|b| b.0 == h) else { return };
        if self.tip(h).is_empty() {
            return;
        }
        if self.panel && Hit::Tool(self.tool) == h {
            return;
        }
        let above = r.top > self.lay.canvas.top;
        let mut p = POINT { x: (r.left + r.right) / 2, y: if above { r.top } else { r.bottom - self.s(8) } };
        unsafe { ClientToScreen(self.hwnd, &mut p) };
        crate::tooltip::show(&self.tip(h), p.x, p.y, above);
    }

    // -------------------------------------------------------------- keyboard
    fn key(&mut self, vk: u32) -> bool {
        let (ctrl, shift) = (key_down(VK_CONTROL), key_down(VK_SHIFT));
        if key_down(VK_MENU) || !matches!(self.drag, Drag::None) {
            return false;
        }
        let c = self.lay.canvas;
        let mid = ((c.left + c.right) / 2, (c.top + c.bottom) / 2);
        if ctrl {
            match vk {
                0x4E => self.new_snip(),                             // N
                0x4F => self.open_dialog(),                          // O
                0x53 => self.save_as(After::Nothing),                // S
                0x43 | 0x2D => self.copy(),                          // C, Insert
                0x50 => self.print(),                                // P
                0x5A => self.undo(!shift),                           // Z
                0x59 => self.undo(false),                            // Y
                0x41 if self.words.is_some() => self.act(Hit::TextAll, true), // A
                0x30 | 0x60 => self.fit_view(),                      // 0
                0x31 | 0x61 => self.actual_size(),                   // 1
                0xBB | 0x6B => self.zoom_step(true, mid.0, mid.1),   // +
                0xBD | 0x6D => self.zoom_step(false, mid.0, mid.1),  // -
                _ => return false,
            }
            return true;
        }
        if self.player().is_some() && matches!(self.focus, None | Some(Hit::Seek)) {
            match vk {
                VK_SPACE | 0x4B => self.play_pause(), // K
                VK_LEFT => self.seek_by(-5.0),
                VK_RIGHT => self.seek_by(5.0),
                VK_HOME => self.seek_by(f64::MIN),
                0x4D => self.act(Hit::Mute, true), // M
                _ => return self.key_plain(vk, shift),
            }
            return true;
        }
        self.key_plain(vk, shift)
    }
    fn key_plain(&mut self, vk: u32, shift: bool) -> bool {
        let step = match vk {
            VK_LEFT => (-1, 0),
            VK_RIGHT => (1, 0),
            VK_UP => (0, -1),
            VK_DOWN => (0, 1),
            _ => (0, 0),
        };
        match vk {
            VK_ESCAPE => {
                if self.panel {
                    self.panel = false;
                    self.focus = Some(Hit::Tool(self.tool));
                    invalidate(self.hwnd);
                } else if self.crop.is_some() {
                    self.end_crop(false);
                } else if self.words.is_some() {
                    self.read_text();
                } else {
                    self.tool = Tool::None;
                    self.focus = None;
                    self.note = None;
                    invalidate(self.hwnd);
                }
            }
            VK_TAB => self.walk(!shift),
            VK_RETURN | VK_SPACE if self.focus.is_some() => {
                if let Some(h) = self.focus.filter(|f| self.hits(false).iter().any(|h| h.0 == *f)) {
                    self.act(h, true);
                }
            }
            VK_RETURN if self.crop.is_some() => self.end_crop(true),
            _ if step != (0, 0) => match (self.focus, self.crop) {
                (Some(Hit::Size), _) => self.set_size(self.size().0 + (step.0 - step.1) as f32),
                (Some(_), _) => self.walk(step.0 + step.1 > 0),
                (None, Some(r)) => {
                    // Shift changes the size, from the bottom right corner
                    self.crop = Some(move_frame(&r, if shift { 12 } else { 15 }, step, &self.src()));
                    invalidate(self.hwnd);
                }
                _ => {
                    let d = self.s(60) as f64;
                    self.ox -= step.0 as f64 * d;
                    self.oy -= step.1 as f64 * d;
                    self.place();
                    invalidate(self.hwnd);
                }
            },
            _ => return false,
        }
        true
    }
    /// Tab: the next thing that can be used.
    fn walk(&mut self, on: bool) {
        let v = self.hits(true);
        if v.is_empty() {
            return;
        }
        let n = v.len();
        let i = match self.focus.and_then(|f| v.iter().position(|h| h.0 == f)) {
            Some(i) if on => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if on => 0,
            None => n - 1,
        };
        self.focus = Some(v[i].0);
        invalidate(self.hwnd);
    }

    fn nc_hit(&self, lp: LPARAM) -> LRESULT {
        let def = unsafe { DefWindowProcW(self.hwnd, WM_NCHITTEST, 0, lp) };
        if def != titlebar::HTCLIENT {
            return def;
        }
        let mut p = POINT { x: x_of(lp), y: y_of(lp) };
        unsafe { ScreenToClient(self.hwnd, &mut p) };
        if unsafe { IsZoomed(self.hwnd) } == 0 && p.y >= 0 && p.y < titlebar::resize_band(self.dpi) {
            let corner = self.s(16);
            return if p.x < corner {
                titlebar::HTTOPLEFT
            } else if p.x >= self.w - corner {
                titlebar::HTTOPRIGHT
            } else {
                titlebar::HTTOP
            };
        }
        match self.cap.hit(p.x, p.y) {
            Btn::None if gfx::hit(&self.lay.title, p.x, p.y) => titlebar::HTCAPTION,
            b => b.ht(),
        }
    }
    fn paint_title(&self) {
        unsafe { InvalidateRect(self.hwnd, &self.lay.title, 0) };
    }
    fn theme_changed(&mut self) {
        set_dark_titlebar(self.hwnd, gfx::is_dark());
        // what is transparent shows the window's colour
        if let Some(r) = self.doc().map(|d| d.full()) {
            self.present(&r);
        }
        invalidate(self.hwnd);
    }
}

fn canvas_color(t: &Theme) -> COLORREF {
    if t.dark {
        t.bg
    } else {
        gfx::rgb(232, 232, 232)
    }
}
/// With Shift: a square or circle, or a line in steps of 45 degrees.
fn straight(k: Kind, a: Pt, b: Pt) -> Pt {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    if matches!(k, Kind::Rect | Kind::Ellipse) {
        let d = dx.abs().max(dy.abs());
        return pt(a.x + d.copysign(dx), a.y + d.copysign(dy));
    }
    let step = std::f32::consts::FRAC_PI_4;
    let (s, c) = ((dy.atan2(dx) / step).round() * step).sin_cos();
    let len = dx.hypot(dy);
    pt(a.x + len * c, a.y + len * s)
}
/// Move the edges of a crop frame, inside the picture and never closed.
fn move_frame(r: &RECT, edges: u8, d: (i32, i32), all: &RECT) -> RECT {
    let mut n = *r;
    if edges == 15 {
        let dx = d.0.clamp(all.left - r.left, all.right - r.right);
        let dy = d.1.clamp(all.top - r.top, all.bottom - r.bottom);
        return gfx::rc(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy);
    }
    let min = |len: i32| 8.min(len);
    let (mw, mh) = (min(gfx::width(all)), min(gfx::height(all)));
    if edges & 1 != 0 {
        n.left = (r.left + d.0).min(r.right - mw).max(all.left);
    }
    if edges & 2 != 0 {
        n.top = (r.top + d.1).min(r.bottom - mh).max(all.top);
    }
    if edges & 4 != 0 {
        n.right = (r.right + d.0).max(r.left + mw).min(all.right);
    }
    if edges & 8 != 0 {
        n.bottom = (r.bottom + d.1).max(r.top + mh).min(all.bottom);
    }
    n
}
/// A file name in `dir` nothing has yet.
fn free_name(dir: &str, stem: &str, ext: &str) -> String {
    let mut p = join_path(dir, &format!("{stem}.{ext}"));
    let mut n = 2;
    while path_exists(&p) {
        p = join_path(dir, &format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    p
}
/// Paint, where there is one: Rusty Paint (the installer puts it next to Rusty Explorer), the Windows 11 app's alias, a registered one, or the old program.
fn paint_exe() -> Option<String> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\mspaint.exe";
    let ours = parent_path(&exe_path()).and_then(|d| parent_path(&d).map(|d| format!(r"{d}\Rusty Paint\rusty-paint.exe")));
    [ours, Some(expand_env(r"%LOCALAPPDATA%\Microsoft\WindowsApps\mspaint.exe")), reg_get_string(HKEY_CURRENT_USER, KEY, ""), reg_get_string(HKEY_LOCAL_MACHINE, KEY, ""), Some(expand_env(r"%WINDIR%\System32\mspaint.exe"))]
        .into_iter()
        .flatten()
        .map(|p| p.trim_matches('"').to_string())
        .find(|p| path_exists(p))
}

/// Windows' Save As or Open dialog. `kind`: the file type to start with, from 1.
fn file_dialog(owner: HWND, save: bool, dir: &str, name: &str, types: &[(&str, &str)], kind: u32, ext: &str) -> Option<String> {
    // CLSID and IID of FileSaveDialog and FileOpenDialog (ShObjIdl_core.h)
    let (clsid, id) = if save { ("c0b4e2f3-ba21-4773-8dba-335ec946eb8b", "84bccd23-5fde-4cdb-aea4-af64b83d78ab") } else { ("dc1c5a9c-e88a-4dde-a5a1-60f82a20aef7", "d57c7288-d4ad-4768-be02-9d969532d960") };
    type SetStr = unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT;
    type SetNum = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
    unsafe {
        let mut p = std::ptr::null_mut();
        if CoCreateInstance(&iid(clsid), std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &iid(id), &mut p) < 0 || p.is_null() {
            warn!("snip editor: no file dialog");
            return None;
        }
        let d = Com(p);
        let texts: Vec<[Vec<u16>; 2]> = types.iter().map(|t| [wz(t.0), wz(t.1)]).collect();
        let specs: Vec<[*const u16; 2]> = texts.iter().map(|t| [t[0].as_ptr(), t[1].as_ptr()]).collect();
        let set_types: unsafe extern "system" fn(*mut c_void, u32, *const [*const u16; 2]) -> HRESULT = d.f(4);
        set_types(d.0, specs.len() as u32, specs.as_ptr());
        d.f::<SetNum>(5)(d.0, kind);
        let mut o = 0u32;
        let get: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT = d.f(10);
        get(d.0, &mut o);
        d.f::<SetNum>(9)(d.0, o | 0x40 /*FOS_FORCEFILESYSTEM*/ | if save { 0x2 /*FOS_OVERWRITEPROMPT*/ } else { 0x1000 /*FOS_FILEMUSTEXIST*/ });
        let mut p = std::ptr::null_mut();
        // IShellItem
        if !dir.is_empty() && SHCreateItemFromParsingName(wz(dir).as_ptr(), std::ptr::null_mut(), &iid("43826d1e-e718-42ee-bc55-a1e261c37bfe"), &mut p) == 0 && !p.is_null() {
            let folder = Com(p);
            let set: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = d.f(12);
            set(d.0, folder.0);
        }
        if !name.is_empty() {
            d.f::<SetStr>(15)(d.0, wz(name).as_ptr());
        }
        if !ext.is_empty() {
            d.f::<SetStr>(22)(d.0, wz(ext).as_ptr());
        }
        let show: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT = d.f(3);
        if show(d.0, owner) != 0 {
            return None;
        }
        let item = crate::quick::winrt::get_obj(&d, 20)?;
        let display: unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> HRESULT = item.f(5);
        let mut s = std::ptr::null_mut();
        (display(item.0, 0x8005_8000_u32 as i32 /*SIGDN_FILESYSPATH*/, &mut s) == 0).then(|| take_cotask_str(s)).filter(|s| !s.is_empty())
    }
}

/// Ask for a printer; None when the user cancels.
fn printer(owner: HWND) -> Result<Option<HDC>, String> {
    let show = dynproc("comdlg32.dll", b"PrintDlgW\0").ok_or(tr!("This Windows can't print."))?;
    unsafe {
        let show: unsafe extern "system" fn(*mut PrintDlg) -> BOOL = std::mem::transmute(show);
        let mut d: PrintDlg = zeroed();
        d.size = std::mem::size_of::<PrintDlg>() as u32;
        d.owner = owner;
        d.copies = 1;
        // PD_RETURNDC, PD_USEDEVMODECOPIESANDCOLLATE, PD_NOSELECTION, PD_NOPAGENUMS
        d.flags = 0x100 | 0x40000 | 0x4 | 0x8;
        let ok = show(&mut d) != 0;
        for g in [d.dev_mode, d.dev_names] {
            if g != 0 {
                GlobalFree(g);
            }
        }
        if ok && d.dc != 0 {
            return Ok(Some(d.dc));
        }
        let error = dynproc("comdlg32.dll", b"CommDlgExtendedError\0").map_or(0, |f| std::mem::transmute::<*const c_void, unsafe extern "system" fn() -> u32>(f)());
        match error {
            0 => Ok(None),
            0x1008 => Err(tr!("There is no printer. Add one in Settings > Bluetooth & devices.").into()), // PDERR_NODEFAULTPRN
            e => Err(tf!("The printer list couldn't be opened (error {0}).", format!("{:#x}", e))),
        }
    }
}
/// Where a picture goes on a page: as large as on a screen, or smaller to fit; centred.
fn on_page(w: i32, h: i32, page: (i32, i32), dpi: (i32, i32)) -> RECT {
    let (nw, nh) = (w as f64 * dpi.0 as f64 / 96.0, h as f64 * dpi.1 as f64 / 96.0);
    let k = (page.0 as f64 / nw).min(page.1 as f64 / nh).min(1.0);
    let (pw, ph) = ((nw * k).round() as i32, (nh * k).round() as i32);
    gfx::rcw((page.0 - pw) / 2, (page.1 - ph) / 2, pw, ph)
}
fn print_picture(dc: HDC, name: &str, w: i32, h: i32, mut px: Vec<u8>) -> Result<(), String> {
    ink::on_white(&mut px);
    // bottom row first, which every printer driver knows
    let row = w as usize * 4;
    let up: Vec<u8> = px.chunks_exact(row).rev().flatten().copied().collect();
    unsafe {
        // HORZRES, VERTRES, LOGPIXELSX, LOGPIXELSY
        let caps = |i| GetDeviceCaps(dc, i).max(1);
        let r = on_page(w, h, (caps(8), caps(10)), (caps(88), caps(90)));
        let title = wz(name);
        let info = DocInfo { size: std::mem::size_of::<DocInfo>() as i32, name: title.as_ptr(), output: std::ptr::null(), datatype: std::ptr::null(), kind: 0 };
        if StartDocW(dc, &info) <= 0 {
            // also "Print to PDF" when its file dialog is cancelled
            return Err(if GetLastError() == ERROR_CANCELLED { "cancelled.".into() } else { last_error() });
        }
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = w;
        bi.bmiHeader.biHeight = h;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        let ok = StartPage(dc) > 0 && {
            SetStretchBltMode(dc, HALFTONE);
            StretchDIBits(dc, r.left, r.top, gfx::width(&r), gfx::height(&r), 0, 0, w, h, up.as_ptr() as *const c_void, &bi, DIB_RGB_COLORS, SRCCOPY) != 0
        } && EndPage(dc) > 0;
        if !ok {
            let e = last_error();
            AbortDoc(dc);
            return Err(e);
        }
        if EndDoc(dc) > 0 { Ok(()) } else { Err(last_error()) }
    }
}

impl Wnd for Editor {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                self.hwnd = hwnd;
                self.video = super::fixed_start().unwrap_or(false);
                self.dpi = dpi_of(hwnd);
                self.fonts = Fonts::new(self.dpi);
                crate::app::register(hwnd);
                set_window_icon(hwnd, ICON_SNIP);
                crate::applink::set_apart(hwnd, crate::applink::SNIPPING_TOOL, "--snip-editor", "Rusty Snipping Tool", ICON_SNIP);
                set_dark_titlebar(hwnd, gfx::is_dark());
                unsafe {
                    DragAcceptFiles(hwnd, 1);
                }
                titlebar::frame_changed(hwnd);
                Some(0)
            }
            WM_DESTROY => {
                crate::app::unregister(hwnd);
                crate::thumbs::cancel(hwnd);
                self.finish_copy();
                self.content = Content::Empty;
                self.panel_share = None;
                if self.prefs != self.saved_prefs {
                    self.prefs.save();
                }
                unsafe { PostQuitMessage(0) };
                Some(0)
            }
            WM_CLOSE => {
                self.close();
                Some(0)
            }
            // Windows lists the window as holding up the sign-out, and the user decides
            WM_QUERYENDSESSION if self.modified() || self.saving.is_some() => Some(0),
            WM_SIZE => {
                let r = client_rect(hwnd);
                if r.right > 0 && r.bottom > 0 {
                    (self.w, self.h) = (r.right, r.bottom);
                    self.relayout();
                    self.size_player();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                set_window_icon(hwnd, ICON_SNIP);
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                self.refresh();
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let m = unsafe { &mut *(lp as *mut MINMAXINFO) };
                m.ptMinTrackSize = POINT { x: self.s(580), y: self.s(420) };
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, rc| self.draw(dc, &rc));
                self.bb = bb;
                Some(0)
            }
            WM_SETTINGCHANGE => {
                if lp != 0 && unsafe { from_ptr(lp as *const u16) } == "ImmersiveColorSet" {
                    crate::settings::apply_theme();
                }
                None
            }
            m if m == crate::app::WM_APP_THEME => {
                self.theme_changed();
                Some(0)
            }
            // ---- title bar (see titlebar.rs)
            titlebar::WM_NCCALCSIZE => Some(unsafe { titlebar::calc_size(hwnd, wp, lp) }),
            WM_NCHITTEST => Some(self.nc_hit(lp)),
            titlebar::WM_NCMOUSEMOVE => {
                let b = Btn::from_ht(wp);
                Caption::track(hwnd);
                if matches!(self.drag, Drag::None) {
                    self.hover(-1, -1);
                }
                if b != self.cap.hover {
                    self.cap.hover = b;
                    self.paint_title();
                }
                (b != Btn::None).then_some(0)
            }
            titlebar::WM_NCMOUSELEAVE => {
                (self.cap.hover, self.cap.press) = (Btn::None, Btn::None);
                self.paint_title();
                Some(0)
            }
            titlebar::WM_NCLBUTTONDOWN | titlebar::WM_NCLBUTTONDBLCLK if Btn::from_ht(wp) != Btn::None => {
                self.cap.press = Btn::from_ht(wp);
                self.cap.hover = self.cap.press;
                self.paint_title();
                Some(0)
            }
            titlebar::WM_NCLBUTTONUP => {
                let b = Btn::from_ht(wp);
                let pressed = std::mem::replace(&mut self.cap.press, Btn::None);
                self.paint_title();
                if b == Btn::None {
                    return None;
                }
                if b == pressed {
                    Caption::act(b, hwnd);
                }
                Some(0)
            }
            WM_NCACTIVATE => {
                self.cap.active = wp != 0;
                self.paint_title();
                Some(unsafe { DefWindowProcW(hwnd, msg, wp, -1) })
            }
            // ---- mouse
            WM_SETCURSOR if loword(lp as usize) as isize == titlebar::HTCLIENT => {
                unsafe { SetCursor(LoadCursorW(0, self.cursor())) };
                Some(1)
            }
            WM_MOUSEMOVE => {
                track_leave(hwnd);
                self.moved(x_of(lp), y_of(lp));
                Some(0)
            }
            WM_MOUSELEAVE => {
                if matches!(self.drag, Drag::None) {
                    self.hover(-1, -1);
                }
                Some(0)
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if matches!(self.drag, Drag::None) {
                    self.press(x_of(lp), y_of(lp));
                }
                Some(0)
            }
            WM_LBUTTONUP => {
                if !matches!(self.drag, Drag::Pan(..)) || self.tool == Tool::None {
                    self.released(x_of(lp), y_of(lp));
                }
                Some(0)
            }
            WM_MBUTTONDOWN => {
                let (x, y) = (x_of(lp), y_of(lp));
                if matches!(self.drag, Drag::None) && !self.covered(x, y) {
                    self.start_pan(x, y);
                }
                Some(0)
            }
            WM_MBUTTONUP => {
                if matches!(self.drag, Drag::Pan(..)) {
                    self.released(x_of(lp), y_of(lp));
                }
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if lp != hwnd {
                    self.drop_drag();
                }
                Some(0)
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                let d = hiword(wp) as i16 as f64 / 120.0;
                if self.doc().is_none() || !matches!(self.drag, Drag::None) {
                    return Some(0);
                }
                if msg == WM_MOUSEWHEEL && key_down(VK_CONTROL) {
                    self.zoom_to(self.zoom * 1.2f64.powf(d), p.x, p.y);
                } else {
                    let by = d * self.s(80) as f64;
                    if msg == WM_MOUSEHWHEEL {
                        self.ox -= by;
                    } else if key_down(VK_SHIFT) {
                        self.ox += by;
                    } else {
                        self.oy += by;
                    }
                    self.place();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_KEYDOWN => self.key(wp as u32).then_some(0),
            WM_DROPFILES => {
                if let Some(f) = fileops::dropped_files(wp).0.into_iter().next() {
                    self.load(f);
                }
                Some(0)
            }
            WM_TIMER => {
                unsafe { KillTimer(hwnd, wp) };
                match wp {
                    T_NOTE => {
                        self.note = None;
                        invalidate(hwnd);
                    }
                    T_TIP => self.show_tip(),
                    T_SNIP => {
                        if super::start_for(hwnd, M_DONE, self.snip_mode(), self.video) {
                            self.all_next = false;
                        } else {
                            self.come_back();
                            self.say(tr!("A capture is already running."));
                        }
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_COPYDATA => {
                let cds = unsafe { &*(lp as *const COPYDATASTRUCT) };
                if cds.dwData != COPYDATA_OPEN || cds.lpData.is_null() || cds.cbData > 1 << 17 || self.away || self.modal > 0 || self.saving.is_some() {
                    return Some(0);
                }
                let path = from_wz(unsafe { std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2) });
                // after the answer: it may ask about the changes to the picture that is there
                post_box(hwnd, M_OPEN, 0, path);
                Some(1)
            }
            M_OPEN => {
                let path = unsafe { take_box::<String>(lp) };
                unsafe {
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    }
                }
                force_foreground(hwnd);
                self.load(*path);
                Some(0)
            }
            // ---- answers of threads
            M_DONE => {
                let o = unsafe { take_box::<Outcome>(lp) };
                self.snipped(*o);
                Some(0)
            }
            M_LOADED => {
                let l = unsafe { take_box::<Loaded>(lp) };
                if !matches!(&self.content, Content::Loading(p) if *p == l.path) {
                    return Some(0); // another one was opened meanwhile
                }
                match l.res {
                    Ok((w, h, px)) => self.set_picture(w, h, px, Some(l.path)),
                    Err(e) => {
                        self.content = Content::Empty;
                        self.refresh();
                        self.say(&tf!("{0} couldn't be opened. {1}", file_name(&l.path), e));
                    }
                }
                Some(0)
            }
            M_WRITTEN => {
                let r = unsafe { take_box::<Result<(), String>>(lp) };
                self.written(*r);
                Some(0)
            }
            M_TEXT => {
                let r = unsafe { take_box::<(u32, Result<Vec<ocr::Word>, String>)>(lp) };
                self.text_read(r.0, r.1);
                Some(0)
            }
            M_NOTE => {
                let s = unsafe { take_box::<String>(lp) };
                self.say(&s);
                Some(0)
            }
            M_COPIED => {
                self.picture_copied(wp != 0, lp != 0);
                Some(0)
            }
            M_SHARE => {
                let f = unsafe { take_box::<Result<share::File, String>>(lp) };
                match (*f).and_then(|f| {
                    self.panel_share = None;
                    share::show(hwnd, f)
                }) {
                    Ok(p) => self.panel_share = Some(p),
                    Err(e) => self.say(&e),
                }
                Some(0)
            }
            M_PLAYER => {
                unsafe { InvalidateRect(hwnd, &self.lay.canvas, 0) };
                Some(0)
            }
            M_THUMB => {
                drop(unsafe { take_box::<crate::thumbs::Done>(lp) });
                invalidate(hwnd);
                Some(0)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ pictures of the window
/// `--snip-shot <folder>`: draw the editor in its states to PNGs, without showing a window.
pub fn screenshots(dir: &str) {
    let _ = std::fs::create_dir_all(dir);
    let sample = || {
        let (w, h) = (900, 560);
        let d = Dib::new(w, h).unwrap();
        gfx::fill(d.dc, &gfx::rc(0, 0, w, h), gfx::rgb(250, 250, 250));
        gfx::fill(d.dc, &gfx::rc(0, 0, w, 60), gfx::rgb(40, 90, 160));
        let f = [gfx::mkfont(30, 600, "Segoe UI"), gfx::mkfont(20, 400, "Segoe UI")];
        gfx::text(d.dc, tr!("Quarterly report"), &gfx::rc(30, 0, w, 60), 0xFFFFFF, f[0], DT_SINGLELINE | DT_VCENTER);
        for (i, l) in [tr!("Sales went up in every region this quarter."), tr!("The new shop in the harbour opened in May."), tr!("Call the office at 555 0199 for the details."), tr!("Next review: Thursday at 10:30.")].iter().enumerate() {
            gfx::text(d.dc, l, &gfx::rc(40, 100 + i as i32 * 60, w, 160 + i as i32 * 60), gfx::rgb(30, 30, 30), f[1], DT_SINGLELINE);
        }
        f.iter().for_each(|f| unsafe {
            DeleteObject(*f);
        });
        d.crop(&gfx::rc(0, 0, w, h))
    };
    let ink = |d: &mut Doc| {
        let item = |kind, pts: &[(f32, f32)], size, line, fill| Item { kind, pts: pts.iter().map(|p| pt(p.0, p.1)).collect(), size, line, fill };
        d.add(item(Kind::Highlighter, &[(36.0, 114.0), (200.0, 112.0), (420.0, 116.0), (300.0, 116.0)], 28.0, Some(0xFFE600), None));
        let wave: Vec<(f32, f32)> = (0..40).map(|i| (40.0 + i as f32 * 9.0, 196.0 + (i as f32 * 0.9).sin() * 6.0)).collect();
        d.add(item(Kind::Pen, &wave, 4.0, Some(0xE61B1B), None));
        d.add(item(Kind::Rect, &[(180.0, 210.0), (330.0, 256.0)], 4.0, Some(0x004DE6), None));
        d.add(item(Kind::Arrow, &[(620.0, 400.0), (350.0, 245.0)], 6.0, Some(0xE61B1B), None));
        d.add(item(Kind::Ellipse, &[(620.0, 340.0), (820.0, 480.0)], 5.0, Some(0x26E600), Some(0xFFFFFF)));
    };
    for (theme, dark) in [("dark", true), ("light", false)] {
        gfx::refresh_theme(Some(dark));
        for (name, w, h, dpi) in [("empty", 1080, 720, 96), ("ink", 1080, 720, 96), ("pen", 1080, 720, 96), ("marker", 1080, 720, 96), ("eraser", 1080, 720, 96), ("shapes", 1620, 1080, 144), ("crop", 1080, 720, 96), ("text", 1080, 720, 96), ("free", 1080, 720, 96), ("zoom", 1080, 720, 96), ("narrow", 640, 560, 96), ("video", 1080, 720, 96)] {
            let mut e = Editor::new(dpi, Prefs::parse(""));
            (e.w, e.h) = (w, h);
            e.relayout();
            if name != "empty" && name != "video" {
                let (pw, ph, mut px) = sample();
                if name == "free" {
                    let outline: Vec<Pt> = (0..60).map(|i| i as f32 / 60.0 * std::f32::consts::TAU).map(|a| pt(450.0 + a.cos() * (380.0 + 40.0 * (a * 5.0).sin()), 280.0 + a.sin() * 240.0)).collect();
                    ink::keep_inside(&mut px, pw as i32, ph as i32, &outline);
                }
                e.set_picture(pw, ph, px, Some("C:\\Pictures\\Screenshot 2026-01-01 120000.png".into()));
                if name != "text" {
                    e.doc_mut().map(ink);
                    let all = e.doc().unwrap().full();
                    e.changed(all);
                }
            }
            match name {
                "pen" => (e.tool, e.panel, e.hot, e.focus) = (Tool::Pen, true, Some(Hit::Color(9)), Some(Hit::Color(3))),
                "marker" => (e.tool, e.panel) = (Tool::Marker, true),
                "eraser" => (e.tool, e.panel) = (Tool::Eraser, true),
                "shapes" => (e.tool, e.panel) = (Tool::Shapes, true),
                "narrow" => (e.tool, e.panel) = (Tool::Marker, true),
                "ink" => {
                    e.prefs.delay = 3;
                    e.note = Some(tr!("Saved as Screenshot 2026-01-01 120000.png and copied").into());
                }
                "zoom" => {
                    e.fit = false;
                    e.zoom_to(3.0, 540, 400);
                    e.note = None;
                }
                "crop" => {
                    e.start_crop();
                    e.crop = Some(gfx::rc(20, 80, 520, 300));
                }
                "text" => {
                    let (w, h, px) = e.doc().unwrap().export();
                    let r = std::thread::spawn(move || {
                        unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
                        ocr::read(w, h, &px)
                    })
                    .join()
                    .unwrap_or_else(|_| Err(tr!("text recognition crashed").into()));
                    let n = e.serial;
                    e.text_read(n, r);
                    if let Some(w) = &mut e.words {
                        w.sel = Some((4, 12));
                    }
                }
                "video" => {
                    e.video = true;
                    e.set_video("C:\\Videos\\Recording 2026-01-01 120000.mp4");
                }
                _ => {}
            }
            gfx::draw_to_png(&format!("{dir}\\{name}-{theme}.png"), w, h, |dc, rc| e.draw(dc, &rc));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_are_remembered() {
        let p = Prefs { pen: (0x004DE6, 9.0), marker: (0x26E600, 33.0), shape: Kind::Arrow, line: None, fill: Some(0xFFFFFF), width: 7.0, mode: Mode::Free, delay: 5 };
        assert_eq!(Prefs::parse(&p.text()), p);
        // nonsense in the file: the usual values
        let d = Prefs::default();
        assert_eq!(Prefs::parse("pen=red\r\npen_size=NaN\r\ndelay=7\r\nmode=9\r\nshape=x\r\n"), d);
        assert_eq!(Prefs::parse("pen_size=9999").pen.1, PEN_SIZE.1);
        // a shape without outline and fill would be invisible
        assert!(Prefs::parse("outline=none\r\nfill=none").line.is_some());
    }

    #[test]
    fn crop_frame_stays_in_the_picture() {
        let all = gfx::rc(0, 0, 100, 60);
        let r = gfx::rc(10, 10, 50, 40);
        assert_eq!(move_frame(&r, 15, (-30, 90), &all), gfx::rc(0, 30, 40, 60));
        assert_eq!(move_frame(&r, 3, (500, -500), &all), gfx::rc(42, 0, 50, 40));
        assert_eq!(move_frame(&r, 12, (500, -500), &all), gfx::rc(10, 10, 100, 18));
        // a picture smaller than the smallest frame
        let tiny = gfx::rc(0, 0, 3, 3);
        assert_eq!(move_frame(&tiny, 1, (2, 0), &tiny), tiny);
    }

    #[test]
    fn view_and_picture_agree() {
        let mut e = Editor::new(96, Prefs::parse(""));
        (e.w, e.h) = (1000, 700);
        e.set_picture(3000, 200, vec![255; 3000 * 200 * 4], Some("C:\\a.png".into()));
        assert!(e.zoom < 0.33 && !e.modified());
        for z in [None, Some(1.0), Some(4.0)] {
            if let Some(z) = z {
                e.zoom_to(z, 300, 300);
            }
            let v = e.to_view(&gfx::rc(1500, 100, 1501, 101));
            let p = e.to_img(v.left, v.top);
            assert!((p.x - 1500.0).abs() < 4.0 && (p.y - 100.0).abs() < 4.0, "{z:?} {p:?}");
        }
        // zooming keeps the point under the mouse
        let a = e.to_img(300, 300);
        e.zoom_to(6.0, 300, 300);
        let b = e.to_img(300, 300);
        assert!((a.x - b.x).abs() < 1.0, "{a:?} {b:?}");
    }

    #[test]
    fn every_button_has_its_place() {
        for (w, dpi) in [(580, 96), (760, 96), (1080, 96), (1920, 96), (1160, 192), (2160, 192)] {
            for video in [false, true] {
                let mut e = Editor::new(dpi, Prefs::parse(""));
                (e.w, e.h) = (w, sc(420, dpi));
                for paint in [None, Some("mspaint.exe".to_string())] {
                    e.paint = paint;
                    if video {
                        e.set_video("C:\\none.mp4");
                    } else {
                        e.set_picture(10, 10, vec![255; 400], None);
                    }
                    assert_eq!(e.modified(), !video);
                    let b = &e.lay.buttons;
                    for (i, (h, r)) in b.iter().enumerate() {
                        assert!(r.left >= 0 && r.right <= w, "{h:?} outside at {w}");
                        for (k, q) in &b[i + 1..] {
                            assert!(!gfx::intersects(r, q), "{h:?} over {k:?} at {w}, dpi {dpi}");
                        }
                        assert!(!e.tip(*h).is_empty());
                    }
                }
                if !video {
                    for t in [Tool::Pen, Tool::Marker, Tool::Eraser, Tool::Shapes] {
                        (e.tool, e.panel) = (t, true);
                        let (r, hits, _) = e.panel().unwrap();
                        assert!(r.left >= 0 && r.right <= w && !hits.is_empty());
                    }
                }
            }
        }
    }

    #[test]
    fn shift_makes_shapes_even() {
        assert_eq!(straight(Kind::Rect, pt(10.0, 10.0), pt(40.0, -5.0)), pt(40.0, -20.0));
        let p = straight(Kind::Line, pt(0.0, 0.0), pt(50.0, 4.0));
        assert!(p.y.abs() < 0.01 && p.x > 50.0);
    }

    #[test]
    fn printed_size() {
        // small: as on a screen; large: the page's width
        assert_eq!(on_page(96, 96, (6000, 8000), (600, 600)), gfx::rcw(2700, 3700, 600, 600));
        assert_eq!(on_page(3840, 2160, (4800, 6600), (600, 600)), gfx::rcw(0, 1950, 4800, 2700));
        assert_eq!(std::mem::size_of::<PrintDlg>(), 120);
        assert_eq!(std::mem::size_of::<DocInfo>(), 40);
    }

    #[test]
    fn writes_whole_files_in_each_format() {
        com_init();
        let dir = format!("{}\\rusty-snip-test-{}", temp_dir(), unsafe { GetCurrentProcessId() });
        std::fs::create_dir_all(&dir).unwrap();
        let mut px = [200, 200, 200, 255].repeat(16 * 16);
        px[3] = 0;
        for (ext, alpha) in [("png", true), ("jpg", false), ("bmp", false)] {
            let p = format!("{dir}\\a.{ext}");
            std::fs::write(&p, "old").unwrap();
            media::save_picture(&p, 16, 16, &px).unwrap();
            let (w, h, back) = media::load_picture(&p).unwrap();
            assert_eq!((w, h, ink::has_alpha(&back)), (16, 16, alpha), "{ext}");
            assert!((190..=210).contains(&back[15 * 16 * 4]));
        }
        // a failure leaves the old file, and nothing else
        let p = format!("{dir}\\a.png");
        let before = std::fs::read(&p).unwrap();
        assert!(media::write_whole(&p, |t| std::fs::write(t, "half").map_err(|e| e.to_string()).and(Err("full".into()))).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), before);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        assert!(media::load_picture(&format!("{dir}\\none.png")).is_err());
        assert_eq!(free_name(&dir, "a", "png"), format!("{dir}\\a (2).png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
