//! The file manager window: tabs, breadcrumb/address bar, search, command bar,
//! customizable sidebar, virtualized details/icons list, status bar.
//! Every window runs on its own thread; all I/O happens on worker threads.
use crate::app;
use crate::config::{self, Config, SectionKind, SidebarItem, SidebarSection};
use crate::dialogs::{self, Field};
use crate::fileops::{self, CtxResult};
use crate::ftp;
use crate::gfx::{self, g, sc, Fonts, Theme};
use crate::icons;
use crate::sidebar;
use crate::sys::*;
use crate::thumbs;
use crate::titlebar::{self, Btn, Caption};
use crate::transfer::{self, Ep, Op, Policy};
use crate::util::*;
use crate::vfs::{self, Item, Kind, Loc, Watcher};
use std::cmp::Ordering as Ord;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

pub mod guide;
mod options;
mod pick;
mod restore;
pub(crate) use options::{attrs_shown, hover_ms, resting, type_badge, underlined};
pub use options::start_loc;
use options::{T_HOVER, T_PREVIEW, T_TIP};
pub use pick::run as run_picker;
pub use restore::come_back;

const WM_BATCH: u32 = WM_APP + 1;
const WM_ICON: u32 = WM_APP + 2;
const WM_DIRCHG: u32 = WM_APP + 3;
const WM_SIDEDATA: u32 = WM_APP + 4;
const WM_EDITKEY: u32 = WM_APP + 5;
const WM_INTERNAL_DROP: u32 = WM_APP + 6;
const WM_OPEN_LOC: u32 = WM_APP + 7;
const WM_SHOWFOLDER_SELECT: u32 = WM_APP + 908;
const WM_ERROR: u32 = WM_APP + 8;
const WM_THUMB: u32 = WM_APP + 9;
const WM_DRIVESPACE: u32 = WM_APP + 10;
const WM_PANEINFO: u32 = WM_APP + 11;
const WM_EJECT_RELEASE: u32 = WM_APP + 918;
static EJECT_WINDOWS: std::sync::Mutex<Vec<HWND>> = std::sync::Mutex::new(Vec::new());
pub fn release_drive(root: &str) -> bool {
    for hwnd in EJECT_WINDOWS.lock().unwrap().clone() {
        let (done, ack) = std::sync::mpsc::channel::<()>();
        if !post_box(hwnd, WM_EJECT_RELEASE, 0, (root.to_string(), done)) || ack.recv_timeout(std::time::Duration::from_secs(2)).is_err() { return false; }
    }
    true
}
fn on_ejecting_drive(root: &str, loc: &Loc) -> bool {
    match loc {
        Loc::Local(p) | Loc::Archive(p, _) | Loc::Library(p) => crate::eject::contains(root, p),
        Loc::Search(base, _) => on_ejecting_drive(root, base),
        _ => false,
    }
}
/// Subfolders of an expanded sidebar node: Box<(path, Vec<sidebar::Child>)>.
const WM_SIDECHILD: u32 = WM_APP + 12;
/// Size and contents of the folder being described: Box<(tip_gen, String)>.
const WM_TIP: u32 = WM_APP + 14;
/// Values of a plugin column: Box<(folder, HashMap<name, Cell>)>.
const WM_PLUGINCELLS: u32 = WM_APP + 13;
/// Re-read a plugin column every few seconds while one is shown (sync states change).
const T_PLUGINCOL: usize = 8;
const T_REFRESH: usize = 0x1000;
const T_SIDEBAR: usize = 4;
const T_TEST_ENDMENU: usize = 5;
const T_TEST: usize = 6;

// ------------------------------------------------------------------ FFI (menus)
#[repr(C)]
struct MENUITEMINFOW {
    cb_size: u32,
    f_mask: u32,
    f_type: u32,
    f_state: u32,
    w_id: u32,
    h_sub_menu: HMENU,
    hbmp_checked: HBITMAP,
    hbmp_unchecked: HBITMAP,
    dw_item_data: usize,
    dw_type_data: *mut u16,
    cch: u32,
    hbmp_item: HBITMAP,
}
#[link(name = "user32")]
extern "system" {
    fn SetMenuItemInfoW(m: HMENU, item: u32, by_pos: BOOL, mii: *const MENUITEMINFOW) -> BOOL;
    fn GetMenuItemCount(m: HMENU) -> i32;
    fn GetSubMenu(m: HMENU, pos: i32) -> HMENU;
    fn EndMenu() -> BOOL;
}
const MIIM_BITMAP: u32 = 0x80;
const ID_ADDR: usize = 10;
const ID_SEARCH: usize = 11;
const ID_RENAME: usize = 12;
pub const CLASS: &str = "BS_Explorer";

struct Batch {
    gen: u64,
    items: Vec<Item>,
    done: bool,
    error: Option<String>,
    free: Option<(u64, u64)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cmd {
    Back,
    Forward,
    Up,
    Refresh,
    New,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    Sort,
    View,
    Hidden,
    More,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hit {
    None,
    Tab(usize),
    TabClose(usize),
    NewTab,
    TabStrip,
    Btn(Cmd),
    Crumb(usize),
    Addr,
    Search,
    Split,
    Side(usize),
    SideEmpty,
    SideScroll,
    Header(usize),
    HeaderEdge(usize),
    Row(usize),
    Group(usize),
    ListEmpty,
    ListScroll,
    PaneSplit,
    Pane,
    /// A button or control of the picker panel (pick.rs), by index in its hit list.
    Pick(usize),
    /// One of the two view buttons at the end of the status bar.
    StatusView(View),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Col {
    Name,
    Info,
    Date,
    Type,
    Size,
    Free,
    /// A column of a plugin (OneDrive's Status...), see plugins::column_for.
    Plugin,
}

// ------------------------------------------------------------------ views
/// The eight Explorer views. The numbers are the `view_mode` values stored in
/// config.ini (0..2 kept their old meaning).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum View {
    Details,
    Large,
    XLarge,
    Medium,
    Small,
    List,
    Tiles,
    Content,
}

/// How items are laid out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Flow {
    /// One item per row, full width (Details, Content).
    Rows,
    /// Fixed size cells left to right, then down (icon views, Tiles).
    Grid,
    /// Top to bottom, then the next column; scrolls horizontally (List).
    Columns,
}

impl View {
    /// Order of the View menu, Ctrl+Shift+1..8 and Ctrl+mouse wheel.
    pub(crate) const ORDER: [View; 8] = [View::XLarge, View::Large, View::Medium, View::Small, View::List, View::Details, View::Tiles, View::Content];
    pub(crate) fn from_u8(v: u8) -> View {
        match v {
            1 => View::Large,
            2 => View::XLarge,
            3 => View::Medium,
            4 => View::Small,
            5 => View::List,
            6 => View::Tiles,
            7 => View::Content,
            _ => View::Details,
        }
    }
    pub(crate) fn to_u8(self) -> u8 {
        match self {
            View::Details => 0,
            View::Large => 1,
            View::XLarge => 2,
            View::Medium => 3,
            View::Small => 4,
            View::List => 5,
            View::Tiles => 6,
            View::Content => 7,
        }
    }
    fn label(self) -> &'static str {
        match self {
            View::XLarge => tr!("Extra large icons"),
            View::Large => tr!("Large icons"),
            View::Medium => tr!("Medium icons"),
            View::Small => tr!("Small icons"),
            View::List => tr!("List"),
            View::Details => tr!("Details"),
            View::Tiles => tr!("Tiles"),
            View::Content => tr!("Content"),
        }
    }
    fn glyph(self) -> char {
        match self {
            View::XLarge => g::VIEW_XL,
            View::Large => g::VIEW_LARGE,
            View::Medium => g::VIEW_MEDIUM,
            View::Small => g::VIEW_SMALL,
            View::List => g::LIST,
            View::Details => g::VIEW_DETAILS,
            View::Tiles => g::TILES,
            View::Content => g::VIEW_CONTENT,
        }
    }
    pub(crate) fn flow(self) -> Flow {
        match self {
            View::Details | View::Content => Flow::Rows,
            View::List => Flow::Columns,
            _ => Flow::Grid,
        }
    }
    /// Side of the item image (96 dpi px).
    pub(crate) fn icon_px(self) -> i32 {
        match self {
            View::Details | View::Small | View::List => 16,
            View::Medium | View::Tiles | View::Content => 48,
            View::Large => 96,
            View::XLarge => 256,
        }
    }
    /// Cell size (96 dpi px). Row based views use the full width (0).
    pub(crate) fn cell(self, compact: bool) -> (i32, i32) {
        let c = |a: i32, b: i32| if compact { b } else { a };
        match self {
            View::Details => (0, c(30, 24)),
            View::Content => (0, c(64, 54)),
            View::Tiles => (260, c(70, 62)),
            View::Small => (220, c(26, 22)),
            View::List => (240, c(26, 22)),
            View::Medium => (100, c(106, 98)),
            View::Large => (112, c(156, 148)),
            View::XLarge => (272, c(316, 308)),
        }
    }
    /// Views big enough to show thumbnails.
    fn thumbs(self) -> bool {
        self.icon_px() >= 48
    }
    /// Views whose check box sits in front of the item (others overlay it).
    fn inline_checkbox(self) -> bool {
        matches!(self, View::Details | View::Content | View::List | View::Small)
    }
}

/// Which config field remembers the view of a location.
fn view_of(cfg: &Config, loc: &Loc) -> View {
    View::from_u8(match loc {
        Loc::ThisPc => cfg.view_thispc,
        Loc::Network | Loc::Server(_) => cfg.view_network,
        _ => cfg.view_mode,
    })
}

/// A run of view entries under one group header (This PC, Recent). Locations without
/// groups have a single group without a title.
#[derive(Clone, Debug)]
struct Group {
    key: &'static str,
    title: &'static str,
    /// Range in `Tab::view` (empty when collapsed).
    start: usize,
    len: usize,
    /// Items in the group, also when collapsed.
    total: usize,
    collapsed: bool,
}

/// This PC groups: (key, title).
const PC_GROUPS: [(&str, &str); 3] = [("drives", "Devices and drives"), ("network", "Network locations"), ("folders", "Folders")];

fn pc_group(it: &Item) -> usize {
    match it.kind {
        Kind::Drive if it.extra.as_ref().is_some_and(|e| e.dtype == DRIVE_REMOTE) => 1,
        Kind::NetLoc | Kind::FtpServer | Kind::Share => 1,
        Kind::Special | Kind::Dir => 2,
        _ => 0,
    }
}
/// The same for Recent.
const RECENT_GROUPS: [(&str, &str); 2] = [("frequent", "Frequent folders"), ("recent", "Recent files")];

/// The groups of a location that has them, and which one an item is in.
fn groups_of(loc: &Loc) -> Option<(&'static [(&'static str, &'static str)], fn(&Item) -> usize)> {
    match loc {
        Loc::ThisPc => Some((&PC_GROUPS, pc_group)),
        Loc::Recent => Some((&RECENT_GROUPS, |it| (it.kind == Kind::File) as usize)),
        _ => None,
    }
}

/// The icon of a folder; of an archive, its own.
fn folder_icon(loc: &Loc) -> i32 {
    match loc {
        Loc::Archive(_, inside) if inside.is_empty() => icons::ext_info("zip", false).0,
        _ => icons::ext_info("", true).0,
    }
}
fn type_name(it: &Item) -> String {
    match it.kind {
        Kind::Dir => tr!("File folder").into(),
        Kind::Drive => vfs::drive_type_name(it.extra.as_ref().map_or(0, |e| e.dtype)).into(),
        Kind::Share => tr!("Shared folder").into(),
        Kind::NetLoc => tr!("Network location").into(),
        Kind::FtpServer => tr!("FTP server").into(),
        Kind::Special => tr!("System folder").into(),
        Kind::File => String::from_utf16_lossy(&icons::ext_info(&ext_of(&it.name_str()), false).1),
    }
}

// Pure layout math (unit tested below).
/// Cells that fit across `avail` pixels (at least one).
pub(crate) fn grid_cols(avail: i32, cw: i32) -> usize {
    (avail / cw.max(1)).max(1) as usize
}
/// List view: items per column for a viewport `avail` pixels high.
pub(crate) fn list_rows(avail: i32, ch: i32) -> usize {
    (avail / ch.max(1)).max(1) as usize
}
/// List view: (column, row) of entry `i`.
pub(crate) fn list_cell(i: usize, rows: usize) -> (usize, usize) {
    (i / rows.max(1), i % rows.max(1))
}
/// Stack groups vertically. `groups` = (has a header, entries shown). Returns
/// (header top, first row top) of every group and the total height.
pub(crate) fn stack_groups(groups: &[(bool, usize)], cols: usize, ch: i32, header_h: i32, gap: i32) -> (Vec<(i32, i32)>, i32) {
    let mut y = 0;
    let mut out = Vec::with_capacity(groups.len());
    for &(header, len) in groups {
        let top = y;
        if header {
            y += header_h;
        }
        out.push((top, y));
        y += len.div_ceil(cols.max(1)) as i32 * ch;
        if header && len > 0 {
            y += gap;
        }
    }
    (out, y)
}
/// Capacity bars turn red when less than a tenth of the drive is free.
pub(crate) fn bar_danger(free: u64, total: u64) -> bool {
    total > 0 && (free as u128) * 10 < total as u128
}
/// Fraction of a drive in use.
pub(crate) fn used_frac(free: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        1.0 - free.min(total) as f64 / total as f64
    }
}

/// Layout of the item area for the current view, in client pixels.
struct Geo {
    flow: Flow,
    cw: i32,
    ch: i32,
    /// Grid: cells per row. Rows: 1.
    cols: usize,
    /// List: entries per column.
    rows: usize,
    /// Left / top of the content at scroll position 0.
    x0: i32,
    y0: i32,
    /// Per group: (header top, items top) relative to y0.
    tops: Vec<(i32, i32)>,
    header_h: i32,
    /// Scrollable extent (height, or width for List).
    extent: i32,
}

enum Mouse {
    Idle,
    /// `open`: letting go opens the item (one click to open).
    ListPress { x: i32, y: i32, row: usize, deselect: bool, open: bool },
    Rubber { x0: i32, y0: i32, x1: i32, y1: i32, base: Vec<bool> },
    ColResize { col: usize, x0: i32, w0: i32 },
    Split { x0: i32, w0: i32 },
    PaneSplit { x0: i32, w0: i32 },
    ListScroll,
    SideScroll,
    SidePress { x: i32, y: i32, idx: usize },
    SideDrag { idx: usize, over: Option<usize> },
    InternalDrag { eps: Vec<Ep> },
}

struct Tab {
    id: usize,
    loc: Loc,
    back: Vec<Loc>,
    fwd: Vec<Loc>,
    items: Vec<Item>,
    incoming: Vec<Item>,
    view: Vec<u32>,
    sel: Vec<bool>,
    focus: Option<usize>,
    anchor: Option<usize>,
    scroll: gfx::VScroll,
    gen: u64,
    loading: bool,
    refreshing: bool,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
    watcher: Option<Watcher>,
    filter: String,
    pending_select: Vec<String>,
    pending_rename: bool,
    keep_scroll: i32,
    free: Option<(u64, u64)>,
    groups: Vec<Group>,
}

impl Tab {
    fn new(id: usize, loc: Loc) -> Tab {
        Tab {
            id,
            loc,
            back: vec![],
            fwd: vec![],
            items: vec![],
            incoming: vec![],
            view: vec![],
            sel: vec![],
            focus: None,
            anchor: None,
            scroll: Default::default(),
            gen: 0,
            loading: false,
            refreshing: false,
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
            watcher: None,
            filter: String::new(),
            pending_select: vec![],
            pending_rename: false,
            keep_scroll: 0,
            free: None,
            groups: vec![],
        }
    }
    fn selected(&self) -> Vec<usize> {
        self.view.iter().map(|&i| i as usize).filter(|&i| self.sel.get(i).copied().unwrap_or(false)).collect()
    }
    fn clear_sel(&mut self) {
        self.sel.iter_mut().for_each(|s| *s = false);
    }
}

struct Explorer {
    hwnd: HWND,
    dpi: u32,
    fonts: Fonts,
    bb: gfx::BackBuf,
    cfg: Config,
    tabs: Vec<Tab>,
    cur: usize,
    next_tab: usize,
    addr: HWND,
    search: HWND,
    rename: Option<(HWND, usize)>,
    addr_editing: bool,
    brush_input: HBRUSH,
    // layout
    r_tabs: RECT,
    r_nav: RECT,
    r_cmd: RECT,
    r_addr: RECT,
    r_search: RECT,
    r_side: RECT,
    r_list: RECT,
    r_header: RECT,
    r_rows: RECT,
    r_status: RECT,
    btns: Vec<(RECT, Cmd)>,
    tab_rects: Vec<(RECT, RECT)>,
    newtab_rect: RECT,
    crumb_rects: Vec<(RECT, Loc)>,
    // sidebar
    side: Vec<sidebar::Entry>,
    side_data: sidebar::Data,
    side_scroll: gfx::VScroll,
    // interaction
    hover: Hit,
    mouse: Mouse,
    drop_hint: Option<usize>,
    typeahead: String,
    typeahead_at: Instant,
    initial_select: Option<String>,
    // modern title bar
    cap: Caption,
    // partial repaints (thumbnail cells)
    paint_rc: RECT,
    // thumbnail timing (logged when BS_DEBUG_THUMBS is set)
    thumb_t0: Option<Instant>,
    thumb_n: usize,
    // details / preview pane
    r_pane: RECT,
    pane: PaneState,
    /// Icon font glyphs at arbitrary pixel sizes, plus a monospace font for text previews.
    glyph_fonts: std::cell::RefCell<Vec<(i32, HFONT)>>,
    mono: HFONT,
    /// Test hook (BS_TEST_MENU): which menu to open after start-up.
    test_menu: Option<String>,
    /// Open / Save As dialog mode (`--pick`, see pick.rs).
    pick: Option<Box<pick::Picker>>,
    /// The plugin column of the current folder (if a plugin has one for it) and its values.
    plugin_col: Option<(String, crate::plugins::ColumnDef)>,
    plugin_cells: std::collections::HashMap<String, crate::plugins::Cell>,
    plugin_cells_busy: bool,
    /// What Folder Options needs (options.rs).
    opt: options::State,
}

/// Information about the item shown in the details / preview pane that needs
/// disk access (fetched on a worker thread).
#[derive(Default)]
struct PaneState {
    key: String,
    gen: u64,
    done: bool,
    props: Vec<(String, String)>,
    text: Option<String>,
}
struct PaneInfo {
    gen: u64,
    props: Vec<(String, String)>,
    text: Option<String>,
}

/// What the pane describes.
enum PaneSubject {
    Folder,
    One(usize),
    Many(Vec<usize>),
}

fn text_ext(ext: &str) -> bool {
    matches!(
        ext,
        "txt" | "log" | "md" | "markdown" | "ini" | "cfg" | "conf" | "json" | "xml" | "yaml" | "yml" | "toml" | "csv" | "tsv" | "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "cs"
            | "java" | "js" | "mjs" | "ts" | "jsx" | "tsx" | "py" | "rb" | "go" | "php" | "html" | "htm" | "css" | "scss" | "bat" | "cmd" | "ps1" | "psm1" | "sh" | "sql"
            | "lua" | "kt" | "swift" | "gradle" | "properties" | "reg" | "inf" | "nfo" | "srt" | "vbs" | "gitignore" | "editorconfig" | "svg" | "csproj" | "sln" | "lock"
    )
}

/// Decode the start of a text file (UTF-8, UTF-16 with BOM, or ANSI as a
/// fallback). None for binary data.
pub(crate) fn decode_text(b: &[u8]) -> Option<String> {
    let s = if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        let le = b[0] == 0xFF;
        let u: Vec<u16> = b[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16_lossy(&u)
    } else {
        let b = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
        if b.iter().take(4096).filter(|&&c| c == 0).count() > 0 {
            return None;
        }
        match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            // A multi-byte sequence cut at the end of the buffer is fine.
            Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into_owned(),
            Err(_) => b.iter().map(|&c| c as char).collect(),
        }
    };
    let mut out = String::new();
    for (i, line) in s.lines().enumerate() {
        if i >= 300 {
            break;
        }
        out.push_str(&line.replace('\t', "    "));
        out.push('\n');
    }
    Some(out)
}

/// Worker thread: properties and text preview of a file, folder or drive.
fn pane_fetch(path: &str, root: bool, want_text: bool) -> (Vec<(String, String)>, Option<String>) {
    let mut props = vec![];
    if root {
        let mut name = [0u16; 261];
        let mut fs = [0u16; 64];
        let mut flags = 0u32;
        if unsafe { GetVolumeInformationW(wz(path).as_ptr(), name.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), &mut flags, fs.as_mut_ptr(), 64) } != 0 {
            let fs = from_wz(&fs);
            if !fs.is_empty() {
                props.push((tr!("File system").into(), fs));
            }
        }
    } else {
        let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
        if unsafe { GetFileAttributesExW(long_path(path).as_ptr(), 0, &mut d) } != 0 {
            props.push((tr!("Date created").into(), fmt_time(d.ftCreationTime.to_u64())));
            props.push((tr!("Date accessed").into(), fmt_time(d.ftLastAccessTime.to_u64())));
        }
    }
    let mut text = None;
    if want_text && !needs_exact(path) && !crate::cloudfiles::online_only(crate::cloudfiles::attributes(path)) {
        use std::io::Read;
        if let Ok(f) = std::fs::File::open(path) {
            let mut buf = Vec::with_capacity(32 * 1024);
            if f.take(32 * 1024).read_to_end(&mut buf).is_ok() {
                text = decode_text(&buf);
            }
        }
    }
    (props, text)
}

/// A Segoe Fluent glyph as a 32bpp premultiplied bitmap, for menu items, with
/// room on its left for a mark (radio dot or check mark). Themed menus don't
/// draw a check next to an item bitmap, so the mark is part of the image.
fn glyph_bitmap(ch: char, mark: Option<char>, px: i32, color: COLORREF) -> HBITMAP {
    let mw = px + px / 4;
    let bw = mw + px;
    unsafe {
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: bw, biHeight: -px, biPlanes: 1, biBitCount: 32, ..Default::default() },
            bmiColors: [0],
        };
        let dc = CreateCompatibleDC(0);
        let mut bits = std::ptr::null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if bmp == 0 || bits.is_null() {
            DeleteDC(dc);
            return 0;
        }
        let old = SelectObject(dc, bmp);
        let px_slice = std::slice::from_raw_parts_mut(bits as *mut u32, (bw * px) as usize);
        px_slice.iter_mut().for_each(|p| *p = 0);
        // Grey scale antialiasing: the coverage becomes the alpha channel.
        let font = CreateFontW(-px, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4 /*ANTIALIASED_QUALITY*/, 0, wz(gfx::icon_face()).as_ptr());
        let of = SelectObject(dc, font);
        SetTextColor(dc, 0xFFFFFF);
        SetBkMode(dc, TRANSPARENT);
        let put = |c: char, r: RECT| {
            let mut buf = [0u16; 2];
            let s = c.encode_utf16(&mut buf);
            let mut r = r;
            DrawTextW(dc, s.as_ptr(), s.len() as i32, &mut r, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX);
        };
        put(ch, gfx::rc(mw, 0, bw, px));
        if let Some(m) = mark {
            // The radio dot is drawn smaller, like the system's.
            let f2 = if m == g::RADIO_DOT { CreateFontW(-(px * 3 / 4), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 4, 0, wz(gfx::icon_face()).as_ptr()) } else { 0 };
            if f2 != 0 {
                SelectObject(dc, f2);
            }
            put(m, gfx::rc(0, 0, px, px));
            if f2 != 0 {
                SelectObject(dc, font);
                DeleteObject(f2);
            }
        }
        GdiFlush();
        let (cr, cg, cb) = (color & 0xFF, (color >> 8) & 0xFF, (color >> 16) & 0xFF);
        for p in px_slice.iter_mut() {
            let a = (*p >> 8) & 0xFF;
            let m = |c: u32| (c * a + 127) / 255;
            *p = (a << 24) | (m(cr) << 16) | (m(cg) << 8) | m(cb);
        }
        SelectObject(dc, of);
        DeleteObject(font);
        SelectObject(dc, old);
        DeleteDC(dc);
        bmp
    }
}
fn set_menu_bitmap(m: HMENU, item: u32, by_pos: bool, bmp: HBITMAP) {
    if bmp == 0 {
        return;
    }
    let mii = MENUITEMINFOW {
        cb_size: std::mem::size_of::<MENUITEMINFOW>() as u32,
        f_mask: MIIM_BITMAP,
        f_type: 0,
        f_state: 0,
        w_id: 0,
        h_sub_menu: 0,
        hbmp_checked: 0,
        hbmp_unchecked: 0,
        dw_item_data: 0,
        dw_type_data: std::ptr::null_mut(),
        cch: 0,
        hbmp_item: bmp,
    };
    unsafe { SetMenuItemInfoW(m, item, by_pos as BOOL, &mii) };
}

/// Menu ids of the View menu.
const VM_VIEW0: usize = 201; // + index in View::ORDER
const VM_DETAILS_PANE: usize = 210;
const VM_PREVIEW_PANE: usize = 211;
const VM_NAV_PANE: usize = 220;
const VM_COMPACT: usize = 221;
const VM_CHECKBOXES: usize = 222;
const VM_EXT: usize = 223;
const VM_HIDDEN: usize = 224;
const VM_THUMBS: usize = 225;

/// The View dropdown (Explorer's list: views, panes, Show submenu). The
/// bitmaps must be deleted after the menu is gone.
fn build_view_menu(cfg: &Config, cur: View) -> (Menu, Vec<HBITMAP>) {
    let m = Menu::new();
    let mut bmps = vec![];
    let px = unsafe { GetSystemMetrics(49 /*SM_CXSMICON*/) };
    let col = gfx::theme().text;
    // Item with an icon and an optional mark drawn into the icon bitmap.
    let mut add = |menu: &Menu, id: usize, text: &str, ch: char, mark: Option<char>| {
        menu.item(id, text);
        let b = glyph_bitmap(ch, mark, px, col);
        set_menu_bitmap(menu.0, id as u32, false, b);
        bmps.push(b);
    };
    let check = |on: bool| if on { Some(g::CHECK) } else { None };
    for (i, v) in View::ORDER.iter().enumerate() {
        add(&m, VM_VIEW0 + i, v.label(), v.glyph(), if *v == cur { Some(g::RADIO_DOT) } else { None });
    }
    m.sep();
    add(&m, VM_DETAILS_PANE, tr!("Details pane"), g::PANE_RIGHT, check(cfg.details_pane));
    add(&m, VM_PREVIEW_PANE, tr!("Preview pane"), g::PREVIEW, check(cfg.preview_pane));
    m.sep();
    let show = Menu::new();
    add(&show, VM_NAV_PANE, tr!("Navigation pane"), g::PANE_LEFT, check(cfg.nav_pane));
    add(&show, VM_COMPACT, tr!("Compact view"), g::COMPACT, check(cfg.compact_view));
    add(&show, VM_CHECKBOXES, tr!("Item check boxes"), g::CHECKBOX, check(cfg.item_checkboxes));
    add(&show, VM_EXT, tr!("File name extensions"), g::DOCUMENT, check(cfg.show_ext));
    add(&show, VM_HIDDEN, tr!("Hidden items"), g::EYE, check(cfg.show_hidden));
    add(&show, VM_THUMBS, tr!("Thumbnails"), g::PICTURES, check(cfg.show_thumbnails));
    m.sub(tr!("Show"), show);
    let n = unsafe { GetMenuItemCount(m.0) };
    let b = glyph_bitmap(g::VIEW, None, px, col);
    set_menu_bitmap(m.0, (n - 1) as u32, true, b);
    bmps.push(b);
    (m, bmps)
}
fn free_bitmaps(b: Vec<HBITMAP>) {
    for h in b {
        if h != 0 {
            unsafe { DeleteObject(h) };
        }
    }
}

fn thumb_debug() -> bool {
    static D: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var_os("BS_DEBUG_THUMBS").is_some())
}

// ------------------------------------------------------------------ entry
pub fn open_window(loc: Loc, select: Option<String>) {
    start_window(loc, select, None);
}
/// `place`: a window that comes back (comeback.rs).
fn start_window(loc: Loc, select: Option<String>, place: Option<restore::Place>) {
    app::FM_WINDOWS.fetch_add(1, Ordering::SeqCst);
    std::thread::Builder::new()
        .name("explorer-window".into())
        .spawn(move || {
            com_init();
            static REG: std::sync::Once = std::sync::Once::new();
            REG.call_once(|| register_class::<Explorer>(CLASS, CS_DBLCLKS, IDC_ARROW));
            let mi = monitor_info_at(cursor_pos());
            let dpi = unsafe { GetDpiForSystem() };
            let wa = mi.rcWork;
            let n = app::FM_WINDOWS.load(Ordering::SeqCst) as i32 - 1;
            let w = sc(1180, dpi).min(wa.right - wa.left - 40);
            let h = sc(740, dpi).min(wa.bottom - wa.top - 40);
            let off = (n % 6) * sc(28, dpi);
            let x = wa.left + (wa.right - wa.left - w) / 2 + off;
            let y = wa.top + (wa.bottom - wa.top - h) / 2 + off;
            let mut state = Explorer::new(loc, select);
            if let Some(p) = &place {
                state.put_tabs(p);
            }
            let hwnd = create_window(state, CLASS, "Rusty Explorer", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, WS_EX_ACCEPTFILES, x, y, w, h, 0);
            if hwnd != 0 {
                match &place {
                    Some(p) => p.frame.show(hwnd),
                    None => unsafe {
                        ShowWindow(hwnd, SW_SHOWNORMAL);
                        SetForegroundWindow(hwnd);
                    },
                }
                message_loop();
            }
            app::FM_WINDOWS.fetch_sub(1, Ordering::SeqCst);
        })
        .ok();
}

unsafe extern "system" fn edit_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, id: usize, parent: usize) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            let action = match wp as u32 {
                VK_RETURN => 1,
                VK_ESCAPE => 2,
                VK_DOWN if id == ID_SEARCH || id == ID_ADDR => 3,
                _ => 0,
            };
            if action != 0 {
                PostMessageW(parent as HWND, WM_EDITKEY, (id << 8) | action, 0);
                return 0;
            }
        }
        WM_CHAR if wp == 13 || wp == 27 => return 0,
        WM_CHAR if wp == 1 => {
            // Ctrl+A selects all text
            SendMessageW(h, EM_SETSEL, 0, -1);
            return 0;
        }
        _ => {}
    }
    DefSubclassProc(h, msg, wp, lp)
}

impl Explorer {
    fn new(loc: Loc, select: Option<String>) -> Explorer {
        let dpi = unsafe { GetDpiForSystem() };
        Explorer {
            hwnd: 0,
            dpi,
            fonts: Fonts::new(dpi),
            bb: Default::default(),
            cfg: config::snapshot(),
            tabs: vec![Tab::new(1, loc)],
            cur: 0,
            next_tab: 2,
            addr: 0,
            search: 0,
            rename: None,
            addr_editing: false,
            brush_input: 0,
            r_tabs: RECT::default(),
            r_nav: RECT::default(),
            r_cmd: RECT::default(),
            r_addr: RECT::default(),
            r_search: RECT::default(),
            r_side: RECT::default(),
            r_list: RECT::default(),
            r_header: RECT::default(),
            r_rows: RECT::default(),
            r_status: RECT::default(),
            btns: vec![],
            tab_rects: vec![],
            newtab_rect: RECT::default(),
            crumb_rects: vec![],
            side: vec![],
            side_data: Default::default(),
            side_scroll: Default::default(),
            hover: Hit::None,
            mouse: Mouse::Idle,
            drop_hint: None,
            typeahead: String::new(),
            typeahead_at: Instant::now(),
            initial_select: select,
            cap: Caption::new(),
            paint_rc: RECT::default(),
            thumb_t0: None,
            thumb_n: 0,
            r_pane: RECT::default(),
            pane: PaneState::default(),
            glyph_fonts: Default::default(),
            mono: 0,
            test_menu: std::env::var("BS_TEST_MENU").ok(),
            pick: None,
            plugin_col: None,
            plugin_cells: Default::default(),
            plugin_cells_busy: false,
            opt: Default::default(),
        }
    }
    /// View of the current tab.
    fn view(&self) -> View {
        view_of(&self.cfg, &self.tab().loc)
    }
    fn pane_on(&self) -> bool {
        self.cfg.details_pane || self.cfg.preview_pane
    }
    /// Icon font at a pixel size (cached).
    fn glyph_font(&self, px: i32) -> HFONT {
        if px <= self.s(20) {
            return self.fonts.icon;
        }
        let mut c = self.glyph_fonts.borrow_mut();
        if let Some(&(_, f)) = c.iter().find(|(p, _)| *p == px) {
            return f;
        }
        let f = gfx::mkfont(px * 3 / 4, 400, gfx::icon_face());
        c.push((px, f));
        f
    }
    /// The icon font at `px` pixels, also below the size of the interface's own.
    fn glyph_font_exact(&self, px: i32) -> HFONT {
        let mut c = self.glyph_fonts.borrow_mut();
        // negative: apart from the sizes of `glyph_font`
        if let Some(&(_, f)) = c.iter().find(|(p, _)| *p == -px) {
            return f;
        }
        let f = gfx::mkfont(px, 400, gfx::icon_face());
        c.push((-px, f));
        f
    }
    fn drop_fonts(&mut self) {
        for (_, f) in self.glyph_fonts.borrow_mut().drain(..) {
            unsafe { DeleteObject(f) };
        }
        if self.mono != 0 {
            unsafe { DeleteObject(self.mono) };
            self.mono = 0;
        }
        if self.opt.under != 0 {
            unsafe { DeleteObject(self.opt.under) };
            self.opt.under = 0;
        }
    }
    fn tab(&self) -> &Tab {
        &self.tabs[self.cur]
    }
    fn tabm(&mut self) -> &mut Tab {
        &mut self.tabs[self.cur]
    }
    fn s(&self, v: i32) -> i32 {
        sc(v, self.dpi)
    }

    // ------------------------------------------------------------------ setup
    fn create(&mut self, hwnd: HWND) {
        self.hwnd = hwnd;
        self.dpi = dpi_of(hwnd);
        self.fonts = Fonts::new(self.dpi);
        self.opt.under = underlined(self.dpi);
        let t = gfx::theme();
        set_dark_titlebar(hwnd, t.dark);
        unsafe {
            self.brush_input = CreateSolidBrush(t.input);
            let mk = |id: usize| -> HWND {
                let e = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, id as isize, hinst(), std::ptr::null_mut());
                SetWindowSubclass(e, edit_proc, id, hwnd as usize);
                gfx::center_edit(e);
                e
            };
            self.addr = mk(ID_ADDR);
            self.search = mk(ID_SEARCH);
            ShowWindow(self.search, SW_SHOW);
            SHAutoComplete(self.addr, SHACF_FILESYSTEM | SHACF_URLALL);
            SendMessageW(self.search, EM_SETCUEBANNER, 1, wz(tr!("Search")).as_ptr() as isize);
            self.apply_fonts();
            crate::droptarget::register(hwnd);
            DragAcceptFiles(hwnd, 1);
            // Allow drops from lower integrity drag sources.
            ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, std::ptr::null_mut());
            ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
            ChangeWindowMessageFilterEx(hwnd, 0x0049 /*WM_COPYGLOBALDATA*/, MSGFLT_ALLOW, std::ptr::null_mut());
        }
        app::register(hwnd);
        self.pick_create();
        self.layout();
        let loc = self.tab().loc.clone();
        self.navigate(loc, false);
        self.refresh_sidebar();
        if self.test_menu.is_some() {
            unsafe { SetTimer(hwnd, T_TEST, 1500, std::ptr::null()) };
        }
        if self.pick.is_none() {
            crate::plugins::start_column_plugins();
        }
    }
    fn apply_fonts(&mut self) {
        unsafe {
            SendMessageW(self.addr, WM_SETFONT, self.fonts.ui as usize, 1);
            SendMessageW(self.search, WM_SETFONT, self.fonts.ui as usize, 1);
        }
    }
    /// Expand or collapse a tree node of the sidebar (plugin items and their folders).
    fn toggle_side_node(&mut self, i: usize) {
        let Some(Loc::Local(path)) = self.side[i].target.clone() else { return };
        let key = path.to_lowercase();
        if !self.side_data.open.remove(&key) {
            self.side_data.open.insert(key.clone());
            if !self.side_data.children.contains_key(&key) {
                sidebar::fetch_children(self.hwnd, WM_SIDECHILD, path);
            }
        }
        self.side = sidebar::build(&self.cfg, &self.side_data);
        invalidate(self.hwnd);
    }
    fn refresh_sidebar(&mut self) {
        self.side = sidebar::build(&self.cfg, &self.side_data);
        let targets: Vec<String> = self.cfg.sections.iter().flat_map(|s| s.items.iter().map(|i| i.target.clone())).collect();
        sidebar::fetch(self.hwnd, WM_SIDEDATA, targets);
        invalidate(self.hwnd);
    }

    fn layout(&mut self) {
        let r = client_rect(self.hwnd);
        let s = |v| sc(v, self.dpi);
        let tab_h = s(38);
        let nav_h = s(44);
        let cmd_h = s(42);
        let status_h = if self.pick.is_some() {
            self.pick_height()
        } else if self.cfg.status_bar {
            s(26)
        } else {
            0
        };
        self.r_tabs = gfx::rc(0, 0, r.right, tab_h);
        self.cap.layout(&self.r_tabs, self.dpi);
        self.r_nav = gfx::rc(0, tab_h, r.right, tab_h + nav_h);
        self.r_cmd = gfx::rc(0, self.r_nav.bottom, r.right, self.r_nav.bottom + cmd_h);
        self.r_status = gfx::rc(0, r.bottom - status_h, r.right, r.bottom);
        let top = self.r_cmd.bottom;
        let side_w = if self.cfg.nav_pane { s(self.cfg.sidebar_width).clamp(s(140), (r.right / 2).max(s(140))) } else { 0 };
        self.r_side = gfx::rc(0, top, side_w, self.r_status.top);
        let pane_w = if self.pane_on() { s(self.cfg.pane_width).clamp(s(160), ((r.right - side_w) / 2).max(s(160))) } else { 0 };
        self.r_pane = gfx::rc(r.right - pane_w, top, r.right, self.r_status.top);
        let list_right = if pane_w > 0 { self.r_pane.left - 1 } else { r.right };
        self.r_list = gfx::rc(if side_w > 0 { side_w + 1 } else { 0 }, top, list_right, self.r_status.top);
        let details = self.view() == View::Details;
        self.r_header = if details { gfx::rc(self.r_list.left, top, list_right, top + s(32)) } else { gfx::rc(self.r_list.left, top, list_right, top) };
        self.r_rows = gfx::rc(self.r_list.left, self.r_header.bottom, list_right, self.r_list.bottom);
        // nav row
        self.btns.clear();
        let mut x = s(8);
        let bw = s(36);
        let by = self.r_nav.top + s(4);
        for c in [Cmd::Back, Cmd::Forward, Cmd::Up, Cmd::Refresh] {
            self.btns.push((gfx::rcw(x, by, bw, nav_h - s(8)), c));
            x += bw + s(2);
        }
        let sw = s(300).min(r.right / 4).max(s(140));
        self.r_search = gfx::rc(r.right - s(10) - sw, self.r_nav.top + s(6), r.right - s(10), self.r_nav.bottom - s(6));
        self.r_addr = gfx::rc(x + s(8), self.r_nav.top + s(6), self.r_search.left - s(8), self.r_nav.bottom - s(6));
        // command row
        let mut cx = s(10);
        let cy = self.r_cmd.top + s(4);
        let ch = cmd_h - s(8);
        let wide = [(Cmd::New, 74), (Cmd::Cut, 36), (Cmd::Copy, 36), (Cmd::Paste, 36), (Cmd::Rename, 36), (Cmd::Delete, 36), (Cmd::Sort, 78), (Cmd::View, 78)];
        for (c, wv) in wide {
            if c == Cmd::Sort || c == Cmd::Cut {
                cx += s(10);
            }
            self.btns.push((gfx::rcw(cx, cy, s(wv), ch), c));
            cx += s(wv) + s(2);
        }
        let rx = r.right - s(10);
        self.btns.push((gfx::rc(rx - s(36), cy, rx, cy + ch), Cmd::More));
        self.btns.push((gfx::rc(rx - s(74), cy, rx - s(38), cy + ch), Cmd::Hidden));
        // child edits
        let ar = self.r_addr;
        let eh = s(22);
        unsafe {
            MoveWindow(self.addr, ar.left + s(10), (ar.top + ar.bottom - eh) / 2, gfx::width(&ar) - s(20), eh, 1);
            let sr = self.r_search;
            MoveWindow(self.search, sr.left + s(34), (sr.top + sr.bottom - eh) / 2, gfx::width(&sr) - s(44), eh, 1);
        }
        if self.pick.is_some() {
            let before = self.pick_height();
            self.pick_layout(self.r_status);
            // the app's controls may need another row than guessed
            if self.pick_height() != before {
                return self.layout();
            }
        }
        self.update_scroll();
    }

    // ------------------------------------------------------------------ list geometry
    fn geo(&self) -> Geo {
        let v = self.view();
        let flow = v.flow();
        let (cw96, ch96) = v.cell(self.cfg.compact_view);
        let rr = self.r_rows;
        let ch = self.s(ch96);
        let pad_x = if flow == Flow::Grid { self.s(8) } else { self.s(6) };
        let x0 = rr.left + pad_x;
        let y0 = rr.top + self.s(4);
        let tab = self.tab();
        let n = tab.view.len();
        match flow {
            Flow::Columns => {
                let cw = self.s(cw96);
                // Keep the horizontal scrollbar off the last row.
                let rows = list_rows(gfx::height(&rr) - self.s(4) - self.s(14), ch);
                let ncols = n.div_ceil(rows) as i32;
                Geo { flow, cw, ch, cols: 1, rows, x0, y0, tops: vec![(0, 0)], header_h: 0, extent: pad_x + ncols * cw + self.s(8) }
            }
            _ => {
                let (cw, cols) = if flow == Flow::Rows {
                    (gfx::width(&rr) - pad_x - self.s(14), 1)
                } else {
                    let cw = self.s(cw96);
                    (cw, grid_cols(gfx::width(&rr) - self.s(16), cw))
                };
                let header_h = self.s(36);
                let gs: Vec<(bool, usize)> = if tab.groups.is_empty() { vec![(false, n)] } else { tab.groups.iter().map(|g| (!g.title.is_empty(), g.len)).collect() };
                let (tops, h) = stack_groups(&gs, cols, ch, header_h, self.s(12));
                Geo { flow, cw, ch, cols, rows: 0, x0, y0, tops, header_h, extent: h + self.s(12) }
            }
        }
    }
    /// (start, len) of every group in the view.
    fn group_spans(&self) -> Vec<(usize, usize)> {
        let t = self.tab();
        if t.groups.is_empty() {
            vec![(0, t.view.len())]
        } else {
            t.groups.iter().map(|g| (g.start, g.len)).collect()
        }
    }
    /// Group index of view entry `vi` and its position inside the group.
    fn group_of(&self, vi: usize) -> (usize, usize) {
        for (gi, g) in self.tab().groups.iter().enumerate() {
            if vi >= g.start && vi < g.start + g.len {
                return (gi, vi - g.start);
            }
        }
        (0, vi)
    }
    fn rect_with(&self, g: &Geo, vi: usize) -> RECT {
        let sp = self.tab().scroll.pos;
        match g.flow {
            Flow::Columns => {
                let (c, r) = list_cell(vi, g.rows);
                let x = g.x0 + c as i32 * g.cw - sp;
                let y = g.y0 + r as i32 * g.ch;
                gfx::rcw(x, y, g.cw - self.s(6), g.ch)
            }
            Flow::Rows | Flow::Grid => {
                let (gi, local) = self.group_of(vi);
                let top = g.tops.get(gi).map(|t| t.1).unwrap_or(0);
                let (row, col) = (local / g.cols, local % g.cols);
                let x = g.x0 + col as i32 * g.cw;
                let y = g.y0 + top + row as i32 * g.ch - sp;
                if g.flow == Flow::Rows {
                    gfx::rcw(x, y, g.cw, g.ch)
                } else {
                    gfx::rcw(x, y, g.cw - self.s(4), g.ch - self.s(4))
                }
            }
        }
    }
    fn item_rect(&self, vi: usize) -> RECT {
        let g = self.geo();
        self.rect_with(&g, vi)
    }
    fn group_rect(&self, g: &Geo, gi: usize) -> RECT {
        let sp = self.tab().scroll.pos;
        let y = g.y0 + g.tops.get(gi).map(|t| t.0).unwrap_or(0) - sp;
        gfx::rc(g.x0, y, self.r_rows.right - self.s(14), y + g.header_h)
    }
    /// Range of view indexes that can be on screen.
    fn visible_range(&self) -> (usize, usize) {
        let g = self.geo();
        let n = self.tab().view.len();
        let sp = self.tab().scroll.pos;
        if g.flow == Flow::Columns {
            let c0 = (sp / g.cw.max(1)).max(0) as usize;
            let c1 = ((sp + gfx::width(&self.r_rows)) / g.cw.max(1)).max(0) as usize + 1;
            return ((c0 * g.rows).min(n), (c1 * g.rows).min(n));
        }
        let (mut first, mut last) = (n, 0);
        for (gi, (start, len)) in self.group_spans().into_iter().enumerate() {
            if len == 0 {
                continue;
            }
            let top = g.tops.get(gi).map(|t| t.1).unwrap_or(0);
            let a = self.r_rows.top - g.y0 - top + sp;
            let b = self.r_rows.bottom - g.y0 - top + sp;
            let rows = len.div_ceil(g.cols) as i32;
            if b <= 0 || a >= rows * g.ch {
                continue;
            }
            let r0 = (a / g.ch.max(1)).max(0) as usize;
            let r1 = (b / g.ch.max(1) + 1).min(rows) as usize;
            first = first.min(start + r0 * g.cols);
            last = last.max((start + r1 * g.cols).min(start + len));
        }
        let last = last.min(n);
        if first >= last {
            (0, 0)
        } else {
            (first, last)
        }
    }
    /// Thumbnail cache key (and real path) for an item, when it can have one.
    fn thumb_key(&self, it: &Item, loc: &Loc, box_px: i32) -> Option<(thumbs::Key, String)> {
        if it.kind != Kind::File {
            return None;
        }
        let p = it.path(loc)?;
        let ext = ext_of(&it.name_str());
        if !thumbs::eligible(&p, &ext, it.attrs) {
            return None;
        }
        Some((thumbs::Key::new(&p, it.mtime, it.size, box_px), p))
    }
    fn thumbs_on(&self) -> bool {
        self.view().thumbs() && self.cfg.show_thumbnails && !matches!(self.tab().loc, Loc::Ftp(..) | Loc::Archive(..))
    }
    fn update_scroll(&mut self) {
        let g = self.geo();
        let vw = if g.flow == Flow::Columns { gfx::width(&self.r_rows) } else { gfx::height(&self.r_rows) };
        self.tabm().scroll.set(g.extent, vw);
    }
    /// Scroll offset as (x, y): List scrolls sideways, the others vertically.
    fn scroll_xy(&self) -> (i32, i32) {
        let p = self.tab().scroll.pos;
        if self.view().flow() == Flow::Columns {
            (p, 0)
        } else {
            (0, p)
        }
    }
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        if !gfx::hit(&self.r_rows, x, y) {
            return None;
        }
        let g = self.geo();
        let n = self.tab().view.len();
        let sp = self.tab().scroll.pos;
        let vi = match g.flow {
            Flow::Columns => {
                let (xx, yy) = (x - g.x0 + sp, y - g.y0);
                if xx < 0 || yy < 0 {
                    return None;
                }
                let r = (yy / g.ch.max(1)) as usize;
                if r >= g.rows {
                    return None;
                }
                (xx / g.cw.max(1)) as usize * g.rows + r
            }
            _ => {
                let xx = x - g.x0;
                if xx < 0 {
                    return None;
                }
                let col = (xx / g.cw.max(1)) as usize;
                if col >= g.cols {
                    return None;
                }
                let mut found = None;
                for (gi, (start, len)) in self.group_spans().into_iter().enumerate() {
                    let top = g.tops.get(gi).map(|t| t.1).unwrap_or(0);
                    let yy = y - g.y0 - top + sp;
                    if yy < 0 || len == 0 {
                        continue;
                    }
                    let local = (yy / g.ch.max(1)) as usize * g.cols + col;
                    if local < len {
                        found = Some(start + local);
                        break;
                    }
                }
                found?
            }
        };
        if vi < n {
            let r = self.rect_with(&g, vi);
            if self.view() == View::Details {
                // In details view only the columns count, not the trailing space.
                let total: i32 = self.cfg.col_widths.iter().map(|&w| self.s(w)).sum();
                if x > r.left + total.max(self.s(200)) {
                    return None;
                }
            }
            if gfx::hit(&r, x, y) {
                return Some(vi);
            }
        }
        None
    }
    /// Group header under the point.
    fn group_at(&self, x: i32, y: i32) -> Option<usize> {
        if !gfx::hit(&self.r_rows, x, y) || self.tab().groups.iter().all(|g| g.title.is_empty()) {
            return None;
        }
        let g = self.geo();
        if g.flow == Flow::Columns {
            return None;
        }
        (0..self.tab().groups.len()).find(|&gi| !self.tab().groups[gi].title.is_empty() && gfx::hit(&self.group_rect(&g, gi), x, y))
    }
    /// Item check box of an entry drawn at `r` (Show > Item check boxes).
    fn cb_rect(&self, r: &RECT) -> Option<RECT> {
        if !self.cfg.item_checkboxes {
            return None;
        }
        let sz = self.s(16);
        Some(if self.view().inline_checkbox() {
            gfx::rcw(r.left + self.s(6), r.top + (gfx::height(r) - sz) / 2, sz, sz)
        } else {
            gfx::rcw(r.left + self.s(6), r.top + self.s(6), sz, sz)
        })
    }
    /// Space taken by an inline check box in front of the item.
    fn cb_indent(&self) -> i32 {
        if self.cfg.item_checkboxes && self.view().inline_checkbox() {
            self.s(24)
        } else {
            0
        }
    }
    fn columns(&self) -> [Col; 4] {
        self.columns_for(&self.tab().loc)
    }
    /// Top padding of the image in the big icon views.
    fn icon_top(&self) -> i32 {
        if self.view() == View::Medium {
            self.s(6)
        } else {
            self.s(8)
        }
    }
    /// Right column (dates, sizes) of the Content view.
    fn content_side(&self, r: &RECT) -> i32 {
        r.right - self.s(280).min(gfx::width(r) / 3)
    }
    /// Where the name is drawn (and the rename box goes).
    fn name_rect(&self, vi: usize) -> RECT {
        let r = self.item_rect(vi);
        let ind = self.cb_indent();
        let lh = self.s(22);
        let mid = r.top + (gfx::height(&r) - lh) / 2;
        match self.view() {
            View::Details => {
                let (_, r0) = self.col_x(0);
                gfx::rc(r.left + ind + self.s(32), r.top + self.s(3), r0 - self.s(4), r.bottom - self.s(3))
            }
            View::Small | View::List => gfx::rc(r.left + ind + self.s(24), mid, r.right, mid + lh),
            View::Tiles => gfx::rc(r.left + self.s(64), mid - self.s(10), r.right - self.s(4), mid - self.s(10) + lh),
            View::Content => {
                let y = r.top + self.s(8);
                gfx::rc(r.left + ind + self.s(68), y, self.content_side(&r) - self.s(8), y + lh)
            }
            v => {
                let y = r.top + self.icon_top() + self.s(v.icon_px()) + self.s(4);
                gfx::rc(r.left, y, r.right, y + self.s(24))
            }
        }
    }
    fn col_title(&self, c: Col) -> &str {
        let loc = &self.tab().loc;
        match c {
            Col::Plugin => self.plugin_col.as_ref().map(|(_, d)| d.title.as_str()).unwrap_or(tr!("Status")),
            Col::Name => tr!("Name"),
            Col::Info => match loc {
                Loc::Recycle => tr!("Original location"),
                Loc::Search(..) | Loc::Recent | Loc::Library(_) => tr!("Folder"),
                _ => tr!("Details"),
            },
            Col::Date => match loc {
                Loc::Recycle => tr!("Date deleted"),
                _ => tr!("Date modified"),
            },
            Col::Type => tr!("Type"),
            Col::Size => match loc {
                Loc::ThisPc | Loc::Network => tr!("Total size"),
                _ => tr!("Size"),
            },
            Col::Free => tr!("Free space"),
        }
    }
    fn col_x(&self, i: usize) -> (i32, i32) {
        let mut x = self.r_rows.left + self.s(6);
        for (k, &w) in self.cfg.col_widths.iter().enumerate() {
            let ww = self.s(w);
            if k == i {
                return (x, x + ww);
            }
            x += ww;
        }
        (x, x)
    }

    /// The buttons at the end of the status bar that switch between Details and thumbnails. The
    /// picker has its own panel there.
    fn status_views(&self) -> Vec<(RECT, View)> {
        if self.pick.is_some() || !self.cfg.status_bar {
            return Vec::new();
        }
        let (r, w, gap) = (self.r_status, self.s(28), self.s(2));
        let x = r.right - self.s(6) - 2 * w - gap;
        [View::Details, View::Large].into_iter().enumerate().map(|(i, v)| (gfx::rc(x + i as i32 * (w + gap), r.top + self.s(2), x + i as i32 * (w + gap) + w, r.bottom - self.s(1)), v)).collect()
    }

    // ------------------------------------------------------------------ hit testing
    fn hit_test(&self, x: i32, y: i32) -> Hit {
        if let Some(i) = self.pick_hit(x, y) {
            return Hit::Pick(i);
        }
        if let Some((_, v)) = self.status_views().into_iter().find(|(r, _)| gfx::hit(r, x, y)) {
            return Hit::StatusView(v);
        }
        if gfx::hit(&self.r_tabs, x, y) {
            for (i, (tr, cr)) in self.tab_rects.iter().enumerate() {
                if gfx::hit(cr, x, y) {
                    return Hit::TabClose(i);
                }
                if gfx::hit(tr, x, y) {
                    return Hit::Tab(i);
                }
            }
            if gfx::hit(&self.newtab_rect, x, y) {
                return Hit::NewTab;
            }
            return Hit::TabStrip;
        }
        for (r, c) in &self.btns {
            if gfx::hit(r, x, y) {
                return Hit::Btn(*c);
            }
        }
        if gfx::hit(&self.r_addr, x, y) {
            if !self.addr_editing {
                for (i, (r, _)) in self.crumb_rects.iter().enumerate() {
                    if gfx::hit(r, x, y) {
                        return Hit::Crumb(i);
                    }
                }
            }
            return Hit::Addr;
        }
        if gfx::hit(&self.r_search, x, y) {
            return Hit::Search;
        }
        let split = self.r_side.right;
        if self.cfg.nav_pane && y >= self.r_side.top && y < self.r_side.bottom && (x - split).abs() <= self.s(4) {
            return Hit::Split;
        }
        if self.pane_on() && y >= self.r_pane.top && y < self.r_pane.bottom {
            if (x - self.r_pane.left).abs() <= self.s(4) {
                return Hit::PaneSplit;
            }
            if gfx::hit(&self.r_pane, x, y) {
                return Hit::Pane;
            }
        }
        if gfx::hit(&self.r_side, x, y) {
            if x >= self.r_side.right - self.s(12) && self.side_scroll.visible() {
                return Hit::SideScroll;
            }
            let yy = y - self.r_side.top + self.side_scroll.pos;
            return match sidebar::hit(&self.side, yy, self.dpi) {
                Some(i) => Hit::Side(i),
                None => Hit::SideEmpty,
            };
        }
        if gfx::hit(&self.r_header, x, y) {
            for i in 0..4 {
                let (_, r) = self.col_x(i);
                if (x - r).abs() <= self.s(4) {
                    return Hit::HeaderEdge(i);
                }
            }
            for i in 0..4 {
                let (l, r) = self.col_x(i);
                if x >= l && x < r {
                    return Hit::Header(i);
                }
            }
            return Hit::None;
        }
        if gfx::hit(&self.r_rows, x, y) {
            if self.tab().scroll.visible() && gfx::hit(&self.list_track(), x, y) {
                return Hit::ListScroll;
            }
            if let Some(gi) = self.group_at(x, y) {
                return Hit::Group(gi);
            }
            return match self.row_at(x, y) {
                Some(i) => Hit::Row(i),
                None => Hit::ListEmpty,
            };
        }
        Hit::None
    }
    /// WM_NCHITTEST with the modern title bar: the empty part of the tab row
    /// drags the window, the caption buttons answer HTMIN/HTMAX/HTCLOSE (the
    /// latter shows Snap Layouts on Windows 11), a thin band resizes from the top.
    fn nc_hit_test(&self, hwnd: HWND, lp: LPARAM) -> LRESULT {
        let def = unsafe { DefWindowProcW(hwnd, WM_NCHITTEST, 0, lp) };
        if def != titlebar::HTCLIENT {
            return def;
        }
        let mut p = POINT { x: x_of(lp), y: y_of(lp) };
        unsafe { ScreenToClient(hwnd, &mut p) };
        let maxed = unsafe { IsZoomed(hwnd) } != 0;
        if !maxed && p.y >= 0 && p.y < titlebar::resize_band(self.dpi) {
            let corner = self.s(16);
            let w = client_rect(hwnd).right;
            return if p.x < corner {
                titlebar::HTTOPLEFT
            } else if p.x >= w - corner {
                titlebar::HTTOPRIGHT
            } else {
                titlebar::HTTOP
            };
        }
        match self.cap.hit(p.x, p.y) {
            Btn::None => {}
            b => return b.ht(),
        }
        if gfx::hit(&self.r_tabs, p.x, p.y) && self.hit_test(p.x, p.y) == Hit::TabStrip {
            return titlebar::HTCAPTION;
        }
        titlebar::HTCLIENT
    }
    fn invalidate_caption(&self) {
        let r = self.r_tabs;
        unsafe { InvalidateRect(self.hwnd, &r, 0) };
    }
    fn list_track(&self) -> RECT {
        if self.view().flow() == Flow::Columns {
            gfx::rc(self.r_rows.left, self.r_rows.bottom - self.s(12), self.r_rows.right, self.r_rows.bottom)
        } else {
            gfx::rc(self.r_rows.right - self.s(12), self.r_rows.top, self.r_rows.right, self.r_rows.bottom)
        }
    }
    fn horizontal(&self) -> bool {
        self.view().flow() == Flow::Columns
    }
    fn side_track(&self) -> RECT {
        gfx::rc(self.r_side.right - self.s(12), self.r_side.top, self.r_side.right, self.r_side.bottom)
    }

    // ------------------------------------------------------------------ navigation
    fn navigate(&mut self, loc: Loc, push: bool) {
        self.end_rename(false);
        if self.pick.is_some() && !self.pick_allow_folder(&loc) {
            return;
        }
        self.stop_hover();
        self.preview_close();
        // (a window that comes back with the session wasn't opened by anyone)
        let back = std::mem::take(&mut self.opt.restored);
        if self.pick.is_none() && !back && (self.tab().gen == 0 || (push && self.tab().loc != loc)) {
            if let Loc::Local(p) = &loc {
                crate::recent::folder(p);
            }
        }
        let hwnd = self.hwnd;
        let t = self.tabm();
        t.cancel.store(true, Ordering::Relaxed);
        if push && t.loc != loc {
            let old = t.loc.clone();
            t.back.push(old);
            t.fwd.clear();
            if t.back.len() > 100 {
                t.back.remove(0);
            }
        }
        t.loc = loc;
        crate::showfolder::window(hwnd, match &t.loc { Loc::Local(p) => Some(p.clone()), _ => None });
        t.items.clear();
        t.view.clear();
        t.groups.clear();
        t.sel.clear();
        t.focus = None;
        t.anchor = None;
        t.scroll.pos = 0;
        t.filter.clear();
        t.watcher = None;
        t.free = None;
        icons::cancel(hwnd);
        thumbs::cancel(hwnd);
        self.thumb_t0 = Some(Instant::now());
        self.thumb_n = 0;
        set_text(self.search, "");
        self.load(self.cur, false);
        self.sync_chrome();
    }
    fn load(&mut self, ti: usize, refresh: bool) {
        let hwnd = self.hwnd;
        let t = &mut self.tabs[ti];
        t.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        t.cancel = cancel.clone();
        t.gen += 1;
        t.loading = true;
        t.refreshing = refresh && !t.items.is_empty();
        t.incoming.clear();
        t.error = None;
        if !refresh {
            t.watcher = match &t.loc {
                Loc::Local(p) => Watcher::new(p, hwnd, WM_DIRCHG, t.id),
                _ => None,
            };
        }
        let loc = t.loc.clone();
        let gen = t.gen;
        let tab_id = t.id;
        std::thread::Builder::new()
            .name("list".into())
            .spawn(move || {
                com_init();
                let mut slow: Vec<String> = vec![];
                let r = vfs::list(&loc, &cancel, &mut |items| {
                    for it in &items {
                        if let (Some(e), Kind::Drive) = (&it.extra, it.kind) {
                            if let (true, Some(Loc::Local(root))) = (e.space_pending, &e.target) {
                                slow.push(root.clone());
                            }
                        }
                    }
                    post_box(hwnd, WM_BATCH, tab_id, Batch { gen, items, done: false, error: None, free: None });
                });
                // Network and optical drives: one thread each, so a drive that
                // doesn't answer never holds up the others (or the window).
                for root in slow {
                    std::thread::Builder::new()
                        .name("drive-space".into())
                        .spawn(move || {
                            let space = vfs::drive_space(&root);
                            post_box(hwnd, WM_DRIVESPACE, tab_id, (gen, root, space));
                        })
                        .ok();
                }
                let free = match &loc {
                    Loc::Local(p) => {
                        let (mut a, mut tt) = (0u64, 0u64);
                        if unsafe { GetDiskFreeSpaceExW(wz(p).as_ptr(), &mut a, &mut tt, std::ptr::null_mut()) } != 0 {
                            Some((a, tt))
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                post_box(hwnd, WM_BATCH, tab_id, Batch { gen, items: vec![], done: true, error: r.err(), free });
            })
            .ok();
        invalidate(hwnd);
    }
    fn refresh(&mut self, ti: usize) {
        if ti >= self.tabs.len() {
            return;
        }
        let t = &mut self.tabs[ti];
        t.keep_scroll = t.scroll.pos;
        let names: Vec<String> = t.selected().into_iter().map(|i| t.items[i].name_str()).collect();
        if t.pending_select.is_empty() {
            t.pending_select = names;
        }
        self.load(ti, true);
    }
    fn on_batch(&mut self, tab_id: usize, b: Batch) {
        let Some(ti) = self.tabs.iter().position(|t| t.id == tab_id) else { return };
        let cur = ti == self.cur;
        {
            let t = &mut self.tabs[ti];
            if b.gen != t.gen {
                return;
            }
            if t.refreshing {
                t.incoming.extend(b.items);
            } else {
                t.items.extend(b.items);
            }
            if b.done {
                t.loading = false;
                t.error = b.error;
                t.free = b.free;
                if t.refreshing {
                    // Drives still being measured keep the last known capacity.
                    let mut fresh = std::mem::take(&mut t.incoming);
                    for it in fresh.iter_mut().filter(|i| i.kind == Kind::Drive && i.extra.as_ref().is_some_and(|e| e.space_pending)) {
                        let key = it.extra.as_ref().and_then(|e| e.target.clone());
                        if let Some(old) = t.items.iter().find(|o| o.kind == Kind::Drive && o.extra.as_ref().and_then(|e| e.target.clone()) == key) {
                            if let Some(oe) = old.extra.as_ref().filter(|e| e.total > 0) {
                                let sp = Some((oe.free, oe.total));
                                vfs::set_drive_space(it, sp);
                            }
                        }
                    }
                    t.items = fresh;
                    t.refreshing = false;
                    t.scroll.pos = t.keep_scroll;
                }
            }
            if !t.refreshing {
                t.sel.resize(t.items.len(), false);
            }
        }
        if self.tabs[ti].refreshing {
            return;
        }
        self.rebuild_view(ti);
        if b.done && ti == self.cur {
            self.update_plugin_column();
        }
        if b.done {
            // Restore / apply pending selection.
            let pend = std::mem::take(&mut self.tabs[ti].pending_select);
            let init = if ti == self.cur { self.initial_select.take() } else { None };
            let names: Vec<String> = pend.into_iter().chain(init).collect();
            if !names.is_empty() {
                let t = &mut self.tabs[ti];
                t.clear_sel();
                let mut first = None;
                for (vi, &ii) in t.view.iter().enumerate() {
                    let n = t.items[ii as usize].name_str();
                    if names.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                        t.sel[ii as usize] = true;
                        if first.is_none() {
                            first = Some(vi);
                        }
                    }
                }
                if let Some(f) = first {
                    t.focus = Some(f);
                    t.anchor = Some(f);
                    if cur {
                        self.ensure_visible(f);
                    }
                    if std::mem::take(&mut self.tabs[ti].pending_rename) && cur {
                        self.begin_rename();
                    }
                }
            }
        }
        if cur {
            self.update_scroll();
            invalidate(self.hwnd);
        }
    }
    fn rebuild_view(&mut self, ti: usize) {
        let (show_hidden, show_system) = (self.cfg.show_hidden, self.cfg.show_system);
        let (col, asc) = (self.cfg.sort_col as usize, self.cfg.sort_asc);
        let cols = self.columns_for(&self.tabs[ti].loc);
        let view_flow = view_of(&self.cfg, &self.tabs[ti].loc).flow();
        let collapsed_keys: Vec<String> = self.cfg.collapsed_groups.split(',').map(|s| s.trim().to_string()).collect();
        let pick = self.pick.as_ref().map(|p| p.matcher());
        let plugin_text: std::collections::HashMap<String, String> = self.plugin_cells.iter().map(|(k, v)| (k.clone(), v.text.clone())).collect();
        let t = &mut self.tabs[ti];
        let filter = t.filter.to_lowercase();
        let mut view: Vec<u32> = (0..t.items.len() as u32)
            .filter(|&i| {
                let it = &t.items[i as usize];
                attrs_shown(it.attrs, show_hidden, show_system) && (filter.is_empty() || it.name_str().to_lowercase().contains(&filter)) && pick.as_ref().map_or(true, |m| m.shows(it))
            })
            .collect();
        let natural = matches!(t.loc, Loc::ThisPc | Loc::Network | Loc::Recent) && col == 0 && asc;
        if !natural {
            let items = &t.items;
            let c = cols[col.min(3)];
            let mixed = c == Col::Date && !self.cfg.date_folders_first;
            view.sort_by(|&a, &b| {
                let (x, y) = (&items[a as usize], &items[b as usize]);
                let (cx, cy) = (x.is_container(), y.is_container());
                if cx != cy && !mixed {
                    return cy.cmp(&cx);
                }
                let o = match c {
                    Col::Name => Ord::Equal,
                    Col::Info => x.info().to_lowercase().cmp(&y.info().to_lowercase()),
                    Col::Date => x.mtime.cmp(&y.mtime),
                    Col::Type if x.kind == Kind::File && y.kind == Kind::File => ext_of(&x.name_str()).cmp(&ext_of(&y.name_str())),
                    Col::Type => type_name(x).cmp(&type_name(y)),
                    Col::Size => x.size.cmp(&y.size),
                    Col::Free => x.extra.as_ref().map_or(0, |e| e.free).cmp(&y.extra.as_ref().map_or(0, |e| e.free)),
                    Col::Plugin => plugin_text.get(&x.name_str()).cmp(&plugin_text.get(&y.name_str())),
                };
                let o = if o == Ord::Equal { unsafe { StrCmpLogicalW(x.name.as_ptr(), y.name.as_ptr()).cmp(&0) } } else { o };
                if asc {
                    o
                } else {
                    o.reverse()
                }
            });
        }
        // This PC: Devices and drives / Network locations / Folders; Recent: folders / files (not
        // in List view, which has no group headers).
        if let Some((names, group)) = groups_of(&t.loc).filter(|_| view_flow != Flow::Columns) {
            let items = &t.items;
            view.sort_by_key(|&i| group(&items[i as usize])); // stable
            let mut groups = vec![];
            let mut kept = Vec::with_capacity(view.len());
            for (gk, &(key, title)) in names.iter().enumerate() {
                let title = crate::i18n::tr(title);
                let members: Vec<u32> = view.iter().copied().filter(|&i| group(&items[i as usize]) == gk).collect();
                if members.is_empty() && (gk != 0 || t.loc != Loc::ThisPc) {
                    continue;
                }
                let collapsed = collapsed_keys.iter().any(|k| k == key);
                let start = kept.len();
                if !collapsed {
                    kept.extend_from_slice(&members);
                }
                groups.push(Group { key, title, start, len: kept.len() - start, total: members.len(), collapsed });
            }
            view = kept;
            t.groups = groups;
        } else {
            t.groups = vec![Group { key: "", title: "", start: 0, len: view.len(), total: view.len(), collapsed: false }];
        }
        t.view = view;
        if t.sel.len() != t.items.len() {
            t.sel.resize(t.items.len(), false);
        }
        if let Some(f) = t.focus {
            if f >= t.view.len() {
                t.focus = if t.view.is_empty() { None } else { Some(t.view.len() - 1) };
            }
        }
    }
    fn columns_for(&self, loc: &Loc) -> [Col; 4] {
        if let (Loc::Local(p), Some((f, _))) = (loc, &self.plugin_col) {
            if p.eq_ignore_ascii_case(f) {
                return [Col::Name, Col::Plugin, Col::Date, Col::Size];
            }
        }
        match loc {
            Loc::Recycle | Loc::Search(..) | Loc::Recent | Loc::Library(_) => [Col::Name, Col::Info, Col::Date, Col::Size],
            Loc::ThisPc => [Col::Name, Col::Type, Col::Size, Col::Free],
            Loc::Network | Loc::Server(_) => [Col::Name, Col::Info, Col::Type, Col::Size],
            _ => [Col::Name, Col::Date, Col::Type, Col::Size],
        }
    }
    fn go_back(&mut self) {
        let t = self.tabm();
        if let Some(l) = t.back.pop() {
            let cur = t.loc.clone();
            t.fwd.push(cur.clone());
            // Select the folder we came from when going up/back.
            t.pending_select = vec![cur.title()];
            self.navigate(l, false);
        }
    }
    fn go_forward(&mut self) {
        let t = self.tabm();
        if let Some(l) = t.fwd.pop() {
            let cur = t.loc.clone();
            t.back.push(cur);
            self.navigate(l, false);
        }
    }
    fn go_up(&mut self) {
        let cur = self.tab().loc.clone();
        if let Some(p) = cur.parent() {
            let name = match &cur {
                Loc::Local(p) if p.len() <= 3 => vfs::Loc::Local(p.clone()).title(),
                _ => cur.title(),
            };
            self.tabm().pending_select = vec![name];
            self.navigate(p, true);
        }
    }
    fn sync_title(&self) {
        let loc = &self.tab().loc;
        let name = if self.cfg.title_full_path { loc.display() } else { loc.title() };
        set_text(self.hwnd, &tf!("{0} - Rusty Explorer", name));
    }
    fn sync_chrome(&mut self) {
        self.sync_title();
        if !self.addr_editing {
            set_text(self.addr, &self.tab().loc.display());
        }
        let f = self.tab().filter.clone();
        if get_text(self.search) != f && !self.tab().loc.is_search() {
            set_text(self.search, &f);
        }
        // The view (and with it the column header) can differ per location.
        self.layout();
        self.follow_folder();
        invalidate(self.hwnd);
    }

    // ------------------------------------------------------------------ tabs
    fn new_tab(&mut self, loc: Loc) {
        let id = self.next_tab;
        self.next_tab += 1;
        self.tabs.push(Tab::new(id, loc.clone()));
        self.cur = self.tabs.len() - 1;
        self.navigate(loc, false);
    }
    fn close_tab(&mut self, i: usize) {
        if self.tabs.len() == 1 {
            unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
            return;
        }
        self.end_rename(false);
        let t = self.tabs.remove(i);
        t.cancel.store(true, Ordering::Relaxed);
        if self.cur >= self.tabs.len() || self.cur > i {
            self.cur = self.cur.saturating_sub(1);
        }
        self.cur = self.cur.min(self.tabs.len() - 1);
        crate::showfolder::window(self.hwnd, match &self.tab().loc { Loc::Local(p) => Some(p.clone()), _ => None });
        self.load_late();
        self.sync_chrome();
    }
    /// The tabs of a window of the last session are read when they are first shown.
    fn load_late(&mut self) {
        if self.tab().gen == 0 {
            self.load(self.cur, false);
        }
    }
    fn switch_tab(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.cur {
            self.end_rename(true);
            self.stop_hover();
            self.cur = i;
            crate::showfolder::window(self.hwnd, match &self.tab().loc { Loc::Local(p) => Some(p.clone()), _ => None });
            self.load_late();
            self.sync_chrome();
            self.update_plugin_column();
        }
    }

    // ------------------------------------------------------------------ selection helpers
    fn selected_items(&self) -> Vec<Item> {
        let t = self.tab();
        t.selected().into_iter().map(|i| t.items[i].clone()).collect()
    }
    fn selected_eps(&self) -> Vec<Ep> {
        let loc = &self.tab().loc;
        self.selected_items().iter().filter_map(|it| it.target(loc).and_then(|l| l.ep())).collect()
    }
    fn selected_paths(&self) -> Vec<String> {
        let loc = &self.tab().loc;
        self.selected_items().iter().filter_map(|it| it.path(loc)).collect()
    }
    fn select_only(&mut self, vi: usize) {
        let t = self.tabm();
        t.clear_sel();
        if let Some(&ii) = t.view.get(vi) {
            t.sel[ii as usize] = true;
            t.focus = Some(vi);
            t.anchor = Some(vi);
        }
    }
    fn ensure_visible(&mut self, vi: usize) {
        self.update_scroll();
        let r = self.item_rect(vi);
        let sp = self.tab().scroll.pos;
        let (a, b) = if self.horizontal() {
            (r.left - self.r_rows.left + sp - self.s(6), r.right - self.r_rows.left + sp + self.s(6))
        } else {
            (r.top - self.r_rows.top + sp - self.s(4), r.bottom - self.r_rows.top + sp + self.s(4))
        };
        self.tabm().scroll.ensure_visible(a, b);
    }
    fn move_focus(&mut self, to: isize, shift: bool, ctrl: bool) {
        let n = self.tab().view.len();
        if n == 0 {
            return;
        }
        let to = to.clamp(0, n as isize - 1) as usize;
        let t = self.tabm();
        if shift {
            let a = t.anchor.unwrap_or(to);
            if !ctrl {
                t.clear_sel();
            }
            let (lo, hi) = (a.min(to), a.max(to));
            for vi in lo..=hi {
                let ii = t.view[vi] as usize;
                t.sel[ii] = true;
            }
            t.focus = Some(to);
        } else if ctrl {
            t.focus = Some(to);
        } else {
            t.clear_sel();
            let ii = t.view[to] as usize;
            t.sel[ii] = true;
            t.focus = Some(to);
            t.anchor = Some(to);
        }
        self.ensure_visible(to);
        invalidate(self.hwnd);
    }

    // ------------------------------------------------------------------ actions
    fn open_selected(&mut self, new_tab: bool) {
        if self.pick.is_some() {
            return self.pick_open_selected();
        }
        let loc = self.tab().loc.clone();
        let items = self.selected_items();
        if items.is_empty() {
            return;
        }
        let containers: Vec<&Item> = items.iter().filter(|i| i.is_container()).collect();
        if items.len() == 1 && containers.len() == 1 && !new_tab {
            if let Some(t) = items[0].target(&loc) {
                if loc == Loc::Recycle {
                    return;
                }
                self.enter(t);
            }
            return;
        }
        for it in &items {
            if it.is_container() {
                match it.target(&loc) {
                    Some(t) if self.cfg.own_window && !new_tab => open_window(t, None),
                    Some(t) => self.new_tab(t),
                    None => {}
                }
            } else {
                self.open_file_item(it, &loc);
            }
        }
    }
    /// Go into a folder that was opened in the list: here, or in a window of its own.
    fn enter(&mut self, loc: Loc) {
        if self.cfg.own_window && self.pick.is_none() {
            open_window(loc, None);
        } else {
            self.navigate(loc, true);
        }
    }
    fn open_file_item(&mut self, it: &Item, loc: &Loc) {
        if *loc == Loc::Recycle {
            dialogs::info(self.hwnd, tr!("Restore this item to open it."));
            return;
        }
        match it.target(loc) {
            Some(Loc::Local(p)) => {
                if ext_of(&p) == "lnk" {
                    if let Some(t) = fileops::resolve_lnk(&p) {
                        if is_dir(&t) {
                            self.enter(Loc::Local(t));
                            return;
                        }
                    }
                }
                if ext_of(&p) == "library-ms" {
                    self.enter(Loc::Library(p));
                    return;
                }
                if crate::openwith::zip_is_ours(&p) {
                    crate::recent::file(&p);
                    self.enter(Loc::Archive(p, String::new()));
                    return;
                }
                fileops::open_file(self.hwnd, &p);
            }
            Some(Loc::Ftp(id, p)) => open_ftp_file(self.hwnd, id, p),
            Some(Loc::Archive(file, p)) => open_archived_file(self.hwnd, file, p),
            _ => {}
        }
    }
    fn copy_sel(&mut self, cut: bool) {
        let eps = self.selected_eps();
        if cut && (self.tab().loc == Loc::ThisPc || eps.iter().any(|e| matches!(e, Ep::Local(p) if is_protected(p)))) {
            // drives and the folders of Windows stay where they are
            unsafe { MessageBeep(0) };
            return;
        }
        if cut {
            if self.in_archive() {
                return;
            }
            self.preview_drop();
        }
        if !eps.is_empty() {
            fileops::copy_to_clipboard(self.hwnd, &eps, cut);
        }
    }
    fn paste(&mut self, into: Option<Loc>) {
        let dest = into.unwrap_or_else(|| self.tab().loc.clone());
        let Some(ep) = dest.ep().filter(|_| dest.writable()) else {
            unsafe { MessageBeep(0) };
            return;
        };
        if let Some((srcs, cut)) = fileops::clipboard_sources(self.hwnd) {
            transfer::start(if cut { Op::Move } else { Op::Copy }, srcs, Some(ep), Policy::Ask);
            if cut {
                fileops::clear_cut(self.hwnd);
            }
        }
    }
    /// Whether something selected is a file inside an archive, and say so. One that a search found has
    /// the archive's path, which must not be moved, renamed or deleted in its place.
    fn in_archive(&self) -> bool {
        if matches!(self.tab().loc, Loc::Archive(..)) {
            dialogs::info(self.hwnd, tr!("Files inside an archive can't be changed here. Extract them first."));
            return true;
        }
        let any = self.selected_items().iter().any(crate::search::in_archive);
        if any {
            dialogs::info(self.hwnd, tr!("This file is inside an archive. Open the archive to change it."));
        }
        any
    }
    fn delete_sel(&mut self, permanent: bool) {
        let hwnd = self.hwnd;
        let loc = self.tab().loc.clone();
        let items = self.selected_items();
        if items.is_empty() || self.in_archive() {
            return;
        }
        self.preview_drop();
        match loc {
            Loc::Recent => {
                let what = if items.len() == 1 { format!("\"{}\"", items[0].name_str()) } else { tf!("these {0} items", items.len()) };
                if dialogs::confirm(hwnd, tr!("Remove from Recent"), &tf!("Remove {0} from Recent? Nothing is deleted from your PC.", what)) {
                    crate::recent::forget(items.iter().filter_map(|i| i.path(&loc)).collect());
                }
                return;
            }
            Loc::Recycle => {
                if dialogs::confirm(hwnd, tr!("Delete permanently"), &tf!("Permanently delete {0} item(s)? This can't be undone.", items.len())) {
                    std::thread::spawn(move || vfs::recycle_purge(&items));
                }
                return;
            }
            Loc::Network => {
                for it in &items {
                    self.remove_network_item(it);
                }
                return;
            }
            Loc::ThisPc => {
                // Never delete through a drive or a server: only remove network places.
                for it in items.iter().filter(|i| pc_group(i) == 1) {
                    self.remove_network_item(it);
                }
                return;
            }
            _ => {}
        }
        let eps = self.selected_eps();
        if eps.is_empty() {
            return;
        }
        if let Some(e) = eps.iter().find(|e| matches!(e, Ep::Local(p) if is_protected(p))) {
            dialogs::error(hwnd, &transfer::refusal(&e.loc().display()));
            return;
        }
        let all_local = eps.iter().all(|e| matches!(e, Ep::Local(_)));
        if all_local && !permanent {
            let paths = eps.iter().filter_map(|e| if let Ep::Local(p) = e { Some(p.clone()) } else { None }).collect();
            transfer::recycle(paths, hwnd);
            return;
        }
        let what = if eps.len() == 1 { format!("\"{}\"", eps[0].name()) } else { tf!("these {0} items", eps.len()) };
        if !self.cfg.confirm_delete || dialogs::confirm(hwnd, tr!("Delete permanently"), &tf!("Are you sure you want to permanently delete {0}?", what)) {
            transfer::start(Op::Delete, eps, None, Policy::Ask);
        }
    }
    fn remove_network_item(&mut self, it: &Item) {
        let target = it.extra.as_ref().and_then(|e| e.target.clone());
        match it.kind {
            Kind::Drive => {
                if let Some(Loc::Local(p)) = target {
                    if dialogs::confirm(self.hwnd, tr!("Disconnect"), &tf!("Disconnect network drive {0}?", &p[..2])) {
                        if let Err(e) = vfs::disconnect_drive(&p[..2], true) {
                            dialogs::error(self.hwnd, &e);
                        }
                    }
                }
            }
            Kind::NetLoc => {
                let name = it.name_str();
                config::update(|c| c.netlocs.retain(|n| n.name != name));
            }
            Kind::FtpServer => {
                if let Some(Loc::Ftp(id, _)) = target {
                    config::update(|c| c.ftp.retain(|f| f.id != id));
                }
            }
            _ => {}
        }
        let key = self.tab().loc.key();
        app::location_changed(&key);
    }
    fn new_folder(&mut self) {
        let loc = self.tab().loc.clone();
        if !loc.writable() {
            return;
        }
        let names: Vec<String> = self.tab().items.iter().map(|i| i.name_str()).collect();
        let name = vfs::unique_name(tr!("New folder"), &names);
        match vfs::make_dir(&loc, &name) {
            Ok(created) => {
                if let Loc::Local(path) = created { crate::undo::created(path); }
                let t = self.tabm();
                t.pending_select = vec![name];
                t.pending_rename = true;
                let c = self.cur;
                self.refresh(c);
            }
            Err(e) => dialogs::error(self.hwnd, &e),
        }
    }
    fn new_text(&mut self) {
        let Loc::Local(p) = self.tab().loc.clone() else { return };
        let names: Vec<String> = self.tab().items.iter().map(|i| i.name_str()).collect();
        match fileops::new_text_file(&p, &names) {
            Ok(full) => {
                let t = self.tabm();
                t.pending_select = vec![file_name(&full).to_string()];
                t.pending_rename = true;
                let c = self.cur;
                self.refresh(c);
            }
            Err(e) => dialogs::error(self.hwnd, &e),
        }
    }
    fn begin_rename(&mut self) {
        self.end_rename(false);
        let Some(vi) = self.tab().focus else { return };
        let Some(&ii) = self.tab().view.get(vi) else { return };
        let ii = ii as usize;
        let loc = self.tab().loc.clone();
        let drive = self.drive_to_name(ii);
        self.stop_hover();
        self.preview_drop();
        if drive.is_none() && (!loc.writable() || self.tab().items[ii].kind == Kind::Drive || crate::search::in_archive(&self.tab().items[ii])) {
            return;
        }
        if self.tab().items[ii].path(&loc).is_some_and(|p| drive.is_none() && is_protected(&p)) {
            dialogs::error(self.hwnd, &transfer::refusal(&self.tab().items[ii].name_str()));
            return;
        }
        self.ensure_visible(vi);
        let nr = self.name_rect(vi);
        let name = drive.map(|d| vfs::volume_name(&d)).unwrap_or_else(|| self.tab().items[ii].name_str());
        let (x, y, w, h) = (nr.left, nr.top, gfx::width(&nr), gfx::height(&nr));
        unsafe {
            let e = CreateWindowExW(0, wz("EDIT").as_ptr(), wz(&name).as_ptr(), WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL, x, y, w, h, self.hwnd, ID_RENAME as isize, hinst(), std::ptr::null_mut());
            SendMessageW(e, WM_SETFONT, self.fonts.ui as usize, 1);
            SetWindowSubclass(e, edit_proc, ID_RENAME, self.hwnd as usize);
            gfx::center_edit(e);
            let stem = if self.tab().items[ii].is_container() { name.encode_utf16().count() } else { split_ext(&name).0.encode_utf16().count() };
            SendMessageW(e, EM_SETSEL, 0, stem as isize);
            SetFocus(e);
            self.rename = Some((e, ii));
        }
    }
    /// The root of the drive item `ii` is, when its name can be changed.
    fn drive_to_name(&self, ii: usize) -> Option<String> {
        let it = self.tab().items.get(ii).filter(|i| i.kind == Kind::Drive)?;
        it.path(&self.tab().loc).filter(|p| vfs::can_name(p))
    }
    fn end_rename(&mut self, commit: bool) {
        let Some((e, ii)) = self.rename.take() else { return };
        let text = get_text(e).trim().to_string();
        unsafe { DestroyWindow(e) };
        unsafe { SetFocus(self.hwnd) };
        if !commit || ii >= self.tab().items.len() {
            return;
        }
        if let Some(root) = self.drive_to_name(ii) {
            if text != vfs::volume_name(&root) {
                let (hwnd, key) = (self.hwnd, self.tab().loc.key());
                // may ask for an administrator
                std::thread::spawn(move || {
                    if let Err(e) = crate::cpanel::name_drive(&root, &text) {
                        post_box(hwnd, WM_ERROR, 0, e);
                    }
                    app::location_changed(&key);
                });
            }
            return;
        }
        let item = self.tab().items[ii].clone();
        if text.is_empty() || text == item.name_str() {
            return;
        }
        let loc = self.tab().loc.clone();
        let hwnd = self.hwnd;
        let selected = self.selected_items();
        if selected.len() > 1 && matches!(loc, Loc::Local(_)) {
            if selected.iter().filter_map(|it| it.path(&loc)).any(|p| is_protected(&p)) {
                dialogs::error(hwnd, &transfer::refusal(&text));
                return;
            }
            let base = crate::undo::base_name(&text, &item.name_str());
            let key = loc.key();
            let hold = crate::undo::hold();
            std::thread::spawn(move || {
                let _hold = hold;
                let mut done = Vec::new();
                for (i, it) in selected.into_iter().enumerate() {
                    let Some(Loc::Local(from)) = it.target(&loc) else { continue };
                    let name = if is_dir(&from) { format!("{text} ({})", i + 1) }
                        else { format!("{base} ({}){}", i + 1, split_ext(file_name(&from)).1) };
                    match vfs::rename(&loc, &it, &name) {
                        Ok(()) => {
                            if let Some(parent) = parent_path(&from) { done.push((from, join_path(&parent, &name))); }
                        }
                        Err(e) => { post_box(hwnd, WM_ERROR, 0, e); }
                    };
                }
                crate::undo::renamed_many(done);
                app::location_changed(&key);
            });
            return;
        }
        match &loc {
            Loc::Ftp(..) => {
                let key = loc.key();
                std::thread::spawn(move || {
                    if let Err(e) = vfs::rename(&loc, &item, &text) {
                        post_box(hwnd, WM_ERROR, 0, e);
                    }
                    app::location_changed(&key);
                });
            }
            _ => match vfs::rename(&loc, &item, &text) {
                Ok(()) => {
                    if let Some(Loc::Local(from)) = item.target(&loc) {
                        if let Some(parent) = parent_path(&from) { crate::undo::renamed(from, join_path(&parent, &text)); }
                    }
                    self.tabm().pending_select = vec![text];
                    let c = self.cur;
                    self.refresh(c);
                }
                Err(e) => dialogs::error(hwnd, &e),
            },
        }
    }
    fn select_all(&mut self) {
        let t = self.tabm();
        for &i in &t.view {
            t.sel[i as usize] = true;
        }
        invalidate(self.hwnd);
    }
    /// Change the view of the current location kind (folders, This PC, network).
    fn set_view(&mut self, v: View) {
        let m = v.to_u8();
        match self.tab().loc {
            Loc::ThisPc => config::update(|c| c.view_thispc = m),
            Loc::Network | Loc::Server(_) => config::update(|c| c.view_network = m),
            _ => config::update(|c| c.view_mode = m),
        }
    }
    /// Ctrl+wheel: one step towards bigger (`bigger`) or smaller items, in the
    /// order of the View menu.
    fn step_view(&mut self, bigger: bool) {
        let i = View::ORDER.iter().position(|v| *v == self.view()).unwrap_or(5);
        let ni = if bigger { i.saturating_sub(1) } else { (i + 1).min(View::ORDER.len() - 1) };
        if ni != i {
            self.set_view(View::ORDER[ni]);
        }
    }
    /// Apply a choice from the View menu. Returns false for other ids.
    fn view_menu_choice(&mut self, id: usize) -> bool {
        let flip = |f: fn(&mut Config) -> &mut bool| config::update(|c| *f(c) = !*f(c));
        match id {
            VM_VIEW0..=208 => self.set_view(View::ORDER[id - VM_VIEW0]),
            VM_DETAILS_PANE => config::update(|c| {
                c.details_pane = !c.details_pane;
                c.preview_pane &= !c.details_pane;
            }),
            VM_PREVIEW_PANE => config::update(|c| {
                c.preview_pane = !c.preview_pane;
                c.details_pane &= !c.preview_pane;
            }),
            VM_NAV_PANE => flip(|c| &mut c.nav_pane),
            VM_COMPACT => flip(|c| &mut c.compact_view),
            VM_CHECKBOXES => flip(|c| &mut c.item_checkboxes),
            VM_EXT => flip(|c| &mut c.show_ext),
            VM_HIDDEN => flip(|c| &mut c.show_hidden),
            VM_THUMBS => flip(|c| &mut c.show_thumbnails),
            _ => return false,
        }
        true
    }
    fn sorted_by_date(&self) -> bool {
        self.columns()[(self.cfg.sort_col as usize).min(3)] == Col::Date
    }
    fn set_sort(&mut self, col: u8) {
        let (cur, asc) = (self.cfg.sort_col, self.cfg.sort_asc);
        config::update(|c| {
            if cur == col {
                c.sort_asc = !asc;
            } else {
                c.sort_col = col;
                c.sort_asc = true;
            }
        });
    }
    fn do_search(&mut self) {
        let q = get_text(self.search).trim().to_string();
        let cur = self.tab().loc.clone();
        let base = match &cur {
            Loc::Search(b, _) => (**b).clone(),
            l => l.clone(),
        };
        if q.is_empty() {
            if cur.is_search() {
                self.navigate(base, true);
            }
            return;
        }
        if !matches!(base, Loc::Local(_) | Loc::Ftp(..)) {
            unsafe { MessageBeep(0) };
            return;
        }
        self.navigate(Loc::Search(Box::new(base), q.clone()), true);
        set_text(self.search, &q);
    }

    // ------------------------------------------------------------------ menus
    fn command(&mut self, c: Cmd, anchor: RECT) {
        let mut pt = POINT { x: anchor.left, y: anchor.bottom };
        unsafe { ClientToScreen(self.hwnd, &mut pt) };
        match c {
            Cmd::Back => self.go_back(),
            Cmd::Forward => self.go_forward(),
            Cmd::Up => self.go_up(),
            Cmd::Refresh => {
                let i = self.cur;
                self.refresh(i);
            }
            Cmd::Cut => self.copy_sel(true),
            Cmd::Copy => self.copy_sel(false),
            Cmd::Paste => self.paste(None),
            Cmd::Rename => self.begin_rename(),
            Cmd::Delete => self.delete_sel(key_down(VK_SHIFT)),
            Cmd::Hidden => {
                let v = !self.cfg.show_hidden;
                config::update(|c| c.show_hidden = v);
            }
            Cmd::New => {
                let m = Menu::new();
                let w = self.tab().loc.writable();
                let local = self.tab().loc.local().is_some();
                m.item_if(1, tr!("Folder"), w).item_if(2, tr!("Text document"), local).sep().item(3, tr!("Tab")).item(4, tr!("Window"));
                match m.show(self.hwnd, pt.x, pt.y) {
                    1 => self.new_folder(),
                    2 => self.new_text(),
                    3 => {
                        let l = self.tab().loc.clone();
                        self.new_tab(l)
                    }
                    4 => open_window(self.tab().loc.clone(), None),
                    _ => {}
                }
            }
            Cmd::Sort => {
                let cols = self.columns();
                let m = Menu::new();
                for (i, c) in cols.iter().enumerate() {
                    m.check(10 + i, self.col_title(*c), self.cfg.sort_col as usize == i);
                }
                m.sep().check(20, tr!("Ascending"), self.cfg.sort_asc).check(21, tr!("Descending"), !self.cfg.sort_asc);
                if self.sorted_by_date() {
                    m.sep().check(22, tr!("Folders first"), self.cfg.date_folders_first);
                }
                match m.show(self.hwnd, pt.x, pt.y) {
                    id @ 10..=13 => {
                        let col = (id - 10) as u8;
                        config::update(|c| c.sort_col = col);
                    }
                    20 => config::update(|c| c.sort_asc = true),
                    21 => config::update(|c| c.sort_asc = false),
                    22 => config::update(|c| c.date_folders_first = !c.date_folders_first),
                    _ => {}
                }
            }
            Cmd::View => {
                let (m, bmps) = build_view_menu(&self.cfg, self.view());
                let id = m.show(self.hwnd, pt.x, pt.y);
                drop(m);
                free_bitmaps(bmps);
                self.view_menu_choice(id);
            }
            Cmd::More => {
                let m = Menu::new();
                let (undo, redo) = crate::undo::labels();
                if let Some(label) = undo { m.item(30, &label); }
                if let Some(label) = redo { m.item(31, &label); }
                m.sep();
                m.item(1, tr!("Map network drive...")).item(2, tr!("Disconnect network drive...")).item(3, tr!("Add a network location...")).item(4, tr!("Add an FTP server...")).sep();
                m.item(5, tr!("Pin current folder to sidebar")).item(6, tr!("Copy path")).item_if(7, tr!("Open in Terminal"), self.tab().loc.local().is_some()).sep();
                m.item(8, tr!("Select all")).item(9, tr!("Invert selection")).sep();
                m.check(11, tr!("Modern title bar"), self.cfg.modern_titlebar).item(12, tr!("Options")).item(10, tr!("Settings..."));
                match m.show(self.hwnd, pt.x, pt.y) {
                    1 => map_drive_dialog(self.hwnd, None),
                    30 => crate::undo::run(self.hwnd, true),
                    31 => crate::undo::run(self.hwnd, false),
                    2 => disconnect_dialog(self.hwnd),
                    3 => add_netloc_dialog(self.hwnd, None),
                    4 => ftp_dialog(self.hwnd, None),
                    5 => {
                        let l = self.tab().loc.clone();
                        pin_to_sidebar(&[l], None)
                    }
                    6 => fileops::set_clipboard_text(self.hwnd, &self.tab().loc.display()),
                    7 => {
                        if let Some(p) = self.tab().loc.local() {
                            fileops::terminal_here(self.hwnd, p)
                        }
                    }
                    8 => self.select_all(),
                    9 => {
                        let t = self.tabm();
                        for &i in &t.view {
                            t.sel[i as usize] = !t.sel[i as usize];
                        }
                        invalidate(self.hwnd);
                    }
                    10 => crate::cpanel::open_own("File Explorer"),
                    12 => crate::cpanel::open_own("Folder Options"),
                    11 => {
                        let v = !self.cfg.modern_titlebar;
                        config::update(|c| c.modern_titlebar = v)
                    }
                    _ => {}
                }
            }
        }
        invalidate(self.hwnd);
    }

    fn item_menu(&mut self, sx: i32, sy: i32) {
        let hwnd = self.hwnd;
        let loc = self.tab().loc.clone();
        let items = self.selected_items();
        if items.is_empty() {
            return;
        }
        let single = items.len() == 1;
        let it0 = items[0].clone();
        let all_containers = items.iter().all(|i| i.is_container());
        // Recycle bin
        if loc == Loc::Recycle {
            let m = Menu::new();
            m.item(1, tr!("Restore")).item(2, tr!("Delete permanently"));
            match m.show(hwnd, sx, sy) {
                1 => {
                    let errs = vfs::recycle_restore(&items);
                    if !errs.is_empty() {
                        dialogs::error(hwnd, &errs.join("\n"));
                    }
                }
                2 => self.delete_sel(true),
                _ => {}
            }
            return;
        }
        // Network places / FTP servers / shares
        let pc_place = loc == Loc::ThisPc && matches!(it0.kind, Kind::NetLoc | Kind::FtpServer);
        if (matches!(loc, Loc::Network | Loc::Server(_)) || pc_place) && single {
            let target = it0.target(&loc);
            let m = Menu::new();
            m.item(1, tr!("Open")).item(2, tr!("Open in new tab")).item(3, tr!("Open in new window")).sep().item(4, tr!("Pin to sidebar"));
            match it0.kind {
                Kind::Drive => {
                    m.item(5, tr!("Disconnect"));
                }
                Kind::NetLoc => {
                    m.item(5, tr!("Remove"));
                }
                Kind::FtpServer => {
                    m.item(6, tr!("Edit server...")).item(5, tr!("Remove"));
                }
                Kind::Share => {
                    m.item(7, tr!("Map network drive...")).item(8, tr!("Add as network location"));
                }
                _ => {}
            }
            match m.show(hwnd, sx, sy) {
                1 => self.open_selected(false),
                2 => {
                    if let Some(t) = target {
                        self.new_tab(t)
                    }
                }
                3 => {
                    if let Some(t) = target {
                        open_window(t, None)
                    }
                }
                4 => {
                    if let Some(t) = target {
                        pin_to_sidebar(&[t], Some(it0.name_str()))
                    }
                }
                5 => self.remove_network_item(&it0),
                6 => {
                    if let Some(Loc::Ftp(id, _)) = target {
                        ftp_dialog(hwnd, Some(id))
                    }
                }
                7 => {
                    if let Some(Loc::Local(p)) = target {
                        map_drive_dialog(hwnd, Some(p))
                    }
                }
                8 => {
                    if let Some(t) = target {
                        let name = it0.name_str();
                        config::update(|c| c.netlocs.push(config::NetLocation { name, path: t.key() }));
                    }
                }
                _ => {}
            }
            return;
        }
        // In an archive
        if let Loc::Archive(file, _) = &loc {
            let m = Menu::new();
            m.item(1, tr!("Open"));
            if single && it0.is_container() {
                m.item(2, tr!("Open in new tab"));
            }
            m.sep().item(3, tr!("Copy")).item(4, tr!("Copy path")).sep().item(5, tr!("Extract all"));
            match m.show(hwnd, sx, sy) {
                1 => self.open_selected(false),
                2 => self.open_selected(true),
                3 => self.copy_sel(false),
                4 => {
                    let s: Vec<String> = items.iter().filter_map(|i| i.target(&loc)).map(|l| l.display()).collect();
                    fileops::set_clipboard_text(hwnd, &s.join("\r\n"));
                }
                5 => crate::ctxmenu::extract_zip(hwnd, file),
                _ => {}
            }
            return;
        }
        // FTP items
        if let Loc::Ftp(..) | Loc::Search(..) = loc {
            if items.iter().any(|i| matches!(i.target(&loc), Some(Loc::Ftp(..)))) {
                let m = Menu::new();
                m.item(1, tr!("Open"));
                if single && it0.is_container() {
                    m.item(2, tr!("Open in new tab"));
                }
                m.item(3, tr!("Download to Downloads")).sep().item(4, tr!("Cut")).item(5, tr!("Copy")).sep().item_if(6, tr!("Rename"), single).item(7, tr!("Delete")).sep().item(8, tr!("Copy address"));
                if single && it0.is_container() {
                    m.item(9, tr!("Pin to sidebar"));
                }
                match m.show(hwnd, sx, sy) {
                    1 => self.open_selected(false),
                    2 => self.open_selected(true),
                    3 => {
                        if let Some(d) = known_folder(&folders::DOWNLOADS) {
                            transfer::start(Op::Copy, self.selected_eps(), Some(Ep::Local(d)), Policy::Ask);
                        }
                    }
                    4 => self.copy_sel(true),
                    5 => self.copy_sel(false),
                    6 => self.begin_rename(),
                    7 => self.delete_sel(true),
                    8 => {
                        let s: Vec<String> = items.iter().filter_map(|i| i.target(&loc)).map(|l| l.display()).collect();
                        fileops::set_clipboard_text(hwnd, &s.join("\r\n"));
                    }
                    9 => {
                        if let Some(t) = it0.target(&loc) {
                            pin_to_sidebar(&[t], None)
                        }
                    }
                    _ => {}
                }
                return;
            }
        }
        // Local items: native shell menu + our extras.
        let paths = self.selected_paths();
        if paths.is_empty() {
            return;
        }
        // Inside an archive: the full menus would cut, delete or rename the archive itself.
        if items.iter().any(crate::search::in_archive) {
            let m = Menu::new();
            m.item(1, tr!("Open archive"));
            if single {
                m.item(2, tr!("Open archive location"));
            }
            match m.show(hwnd, sx, sy) {
                1 => self.open_selected(false),
                2 => {
                    if let Some(par) = parent_path(&paths[0]) {
                        self.tabm().pending_select = vec![file_name(&paths[0]).to_string()];
                        self.navigate(Loc::Local(par), true);
                    }
                }
                _ => {}
            }
            return;
        }
        let in_search = loc.is_search() || matches!(loc, Loc::Recent | Loc::Library(_));
        if !crate::ctxmenu::classic() {
            // Rusty Explorer's own menu (Shift or the classic setting: native menu below).
            use crate::ctxmenu::{Ctx, Picked};
            let sel: Vec<(String, bool)> = items.iter().filter_map(|i| i.path(&loc).map(|p| (p, i.is_container()))).collect();
            let dir = if in_search { parent_path(&paths[0]) } else { loc.local().map(|d| d.to_string()) }.unwrap_or_default();
            let mut ctx = Ctx::items(sel, &dir);
            ctx.in_search = in_search;
            match crate::ctxmenu::show(hwnd, sx, sy, &ctx) {
                Picked::Host("open") => self.open_selected(false),
                Picked::Host("open_new_tab") => self.open_selected(true),
                Picked::Host("open_new_window") => {
                    for p in paths.iter().filter(|p| is_dir(p)) {
                        open_window(Loc::Local(p.clone()), None);
                    }
                }
                Picked::Host("open_location") => {
                    if let Some(par) = parent_path(&paths[0]) {
                        self.tabm().pending_select = vec![file_name(&paths[0]).to_string()];
                        self.navigate(Loc::Local(par), true);
                    }
                }
                Picked::Host("rename") => self.begin_rename(),
                Picked::Host("delete") => self.delete_sel(key_down(VK_SHIFT)),
                Picked::Created(p, rename) => self.select_created(&p, rename),
                _ => {}
            }
            return;
        }
        let ours = |m: &Menu| {
            if single && crate::eject::offered(&paths[0]) { m.item(0x8006, tr!("Eject")); }
            if all_containers {
                m.item(0x8001, tr!("Open in new tab")).item(0x8002, tr!("Open in new window")).item(0x8003, tr!("Pin to sidebar"));
            }
            if in_search && single {
                m.item(0x8004, tr!("Open file location"));
            }
            m.item(0x8005, tr!("Copy as path"));
            m.sep();
        };
        match fileops::shell_menu(hwnd, &paths, sx, sy, &ours, all_containers) {
            CtxResult::Ours(0x8001) => self.open_selected(true),
            CtxResult::Ours(0x8002) => {
                for p in &paths {
                    open_window(Loc::Local(p.clone()), None);
                }
            }
            CtxResult::Ours(0x8003) => {
                let locs: Vec<Loc> = paths.iter().map(|p| Loc::Local(p.clone())).collect();
                pin_to_sidebar(&locs, None);
            }
            CtxResult::Ours(0x8004) => {
                if let Some(par) = parent_path(&paths[0]) {
                    self.tabm().pending_select = vec![file_name(&paths[0]).to_string()];
                    self.navigate(Loc::Local(par), true);
                }
            }
            CtxResult::Ours(0x8005) => {
                let s: Vec<String> = paths.iter().map(|p| format!("\"{p}\"")).collect();
                fileops::set_clipboard_text(hwnd, &s.join("\r\n"));
            }
            CtxResult::Ours(0x8006) => crate::eject::eject(&paths[0]),
            CtxResult::Verb(v) => match v.as_str() {
                "open" | "explore" => self.open_selected(false),
                "opennewwindow" | "opennewprocess" => {
                    for p in &paths {
                        open_window(Loc::Local(p.clone()), None);
                    }
                }
                "opennewtab" => self.open_selected(true),
                "rename" => self.begin_rename(),
                "delete" => self.delete_sel(key_down(VK_SHIFT)),
                "cut" => self.copy_sel(true),
                "copy" => self.copy_sel(false),
                "paste" => {
                    let t = it0.target(&loc);
                    self.paste(t);
                }
                "link" => {
                    // Let the shell create the shortcut.
                    fileops::shell_menu(hwnd, &paths, sx, sy, &|_| {}, false);
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Select (and optionally rename) an item a context menu command created.
    fn select_created(&mut self, path: &str, rename: bool) {
        crate::undo::created(path.to_string());
        let here = self.tab().loc.local().is_some_and(|d| parent_path(path).is_some_and(|p| same_path(&p, d)));
        if here {
            let t = self.tabm();
            t.pending_select = vec![file_name(path).to_string()];
            t.pending_rename = rename;
            let c = self.cur;
            self.refresh(c);
        }
    }
    /// Rusty Explorer's own background menu; returns the matching classic menu id.
    fn ctx_background(&mut self, dir: &str, sx: i32, sy: i32) -> usize {
        use crate::ctxmenu::{Ctx, HostItem, Picked};
        let mut ctx = Ctx::background(dir, false);
        // Same ids as the toolbar's View menu (handled by view_menu_choice).
        let cur = self.view();
        ctx.view = View::ORDER.iter().enumerate().map(|(i, v)| HostItem::new((VM_VIEW0 + i) as u32, v.label(), *v == cur)).collect();
        ctx.view.extend([
            HostItem::sep(),
            HostItem::new(VM_DETAILS_PANE as u32, tr!("Details pane"), self.cfg.details_pane),
            HostItem::new(VM_PREVIEW_PANE as u32, tr!("Preview pane"), self.cfg.preview_pane),
            HostItem::sep(),
            HostItem::new(VM_HIDDEN as u32, tr!("Hidden items"), self.cfg.show_hidden),
            HostItem::new(VM_EXT as u32, tr!("File name extensions"), self.cfg.show_ext),
            HostItem::new(VM_THUMBS as u32, tr!("Thumbnails"), self.cfg.show_thumbnails),
        ]);
        ctx.sort = self.columns().iter().enumerate().map(|(i, c)| HostItem::new(110 + i as u32, self.col_title(*c), self.cfg.sort_col as usize == i)).collect();
        ctx.sort.extend([HostItem::sep(), HostItem::new(120, tr!("Ascending"), self.cfg.sort_asc), HostItem::new(121, tr!("Descending"), !self.cfg.sort_asc)]);
        if self.sorted_by_date() {
            ctx.sort.extend([HostItem::sep(), HostItem::new(122, tr!("Folders first"), self.cfg.date_folders_first)]);
        }
        match crate::ctxmenu::show(self.hwnd, sx, sy, &ctx) {
            Picked::HostItem(i) => i as usize,
            Picked::Host("refresh") => 1,
            Picked::Host("undo") => 30,
            Picked::Host("redo") => 31,
            Picked::Host("new_folder") => 3,
            Picked::Host("select_all") => 8,
            Picked::Created(p, rename) => {
                self.select_created(&p, rename);
                0
            }
            _ => 0,
        }
    }

    fn background_menu(&mut self, sx: i32, sy: i32) {
        let hwnd = self.hwnd;
        let loc = self.tab().loc.clone();
        let ours = if loc.is_search() || crate::ctxmenu::classic() { None } else { loc.local().map(|d| d.to_string()) };
        let m = Menu::new();
        let (view, bmps) = build_view_menu(&self.cfg, self.view());
        m.sub(tr!("View"), view);
        let sort = Menu::new();
        for (i, c) in self.columns().iter().enumerate() {
            sort.check(110 + i, self.col_title(*c), self.cfg.sort_col as usize == i);
        }
        sort.sep().check(120, tr!("Ascending"), self.cfg.sort_asc).check(121, tr!("Descending"), !self.cfg.sort_asc);
        if self.sorted_by_date() {
            sort.sep().check(122, tr!("Folders first"), self.cfg.date_folders_first);
        }
        m.sub(tr!("Sort by"), sort);
        m.item(1, tr!("Refresh")).sep();
        let (undo, redo) = crate::undo::labels();
        if let Some(label) = undo { m.item(30, &label); }
        if let Some(label) = redo { m.item(31, &label); }
        m.sep();
        if loc.writable() {
            m.item_if(2, tr!("Paste"), fileops::can_paste());
            let new = Menu::new();
            new.item(3, tr!("Folder"));
            if loc.local().is_some() {
                new.item(4, tr!("Text document"));
            }
            m.sub(tr!("New"), new);
            m.sep();
        }
        match loc {
            Loc::Network | Loc::ThisPc => {
                m.item(10, tr!("Map network drive...")).item(11, tr!("Disconnect network drive...")).item(12, tr!("Add a network location...")).item(13, tr!("Add an FTP server...")).sep();
            }
            Loc::Recycle => {
                m.item(14, tr!("Empty Recycle Bin")).item(15, tr!("Restore all items")).sep();
            }
            Loc::Archive(..) => {
                m.item(16, tr!("Extract all")).sep();
            }
            _ => {}
        }
        if loc.local().is_some() {
            m.item(5, tr!("Open in Terminal"));
        }
        m.item(6, tr!("Copy path")).item(7, tr!("Pin current folder to sidebar")).item(8, tr!("Select all"));
        if loc.local().is_some() || loc == Loc::ThisPc {
            m.sep().item(9, tr!("Properties"));
        }
        let choice = match ours {
            Some(d) => self.ctx_background(&d, sx, sy),
            None => m.show(hwnd, sx, sy),
        };
        drop(m);
        free_bitmaps(bmps);
        if self.view_menu_choice(choice) {
            return;
        }
        match choice {
            id @ 110..=113 => {
                let col = (id - 110) as u8;
                config::update(|c| c.sort_col = col)
            }
            120 => config::update(|c| c.sort_asc = true),
            121 => config::update(|c| c.sort_asc = false),
            122 => config::update(|c| c.date_folders_first = !c.date_folders_first),
            1 => {
                let c = self.cur;
                self.refresh(c);
            }
            30 => crate::undo::run(hwnd, true),
            31 => crate::undo::run(hwnd, false),
            2 => self.paste(None),
            3 => self.new_folder(),
            4 => self.new_text(),
            5 => {
                if let Some(p) = loc.local() {
                    fileops::terminal_here(hwnd, p)
                }
            }
            6 => fileops::set_clipboard_text(hwnd, &loc.display()),
            7 => pin_to_sidebar(&[loc.clone()], None),
            8 => self.select_all(),
            9 => {
                if let Some(p) = loc.local() {
                    fileops::properties(hwnd, p)
                } else {
                    fileops::pc_properties()
                }
            }
            10 => map_drive_dialog(hwnd, None),
            11 => disconnect_dialog(hwnd),
            12 => add_netloc_dialog(hwnd, None),
            13 => ftp_dialog(hwnd, None),
            14 => {
                let (n, _) = vfs::recycle_count();
                if n > 0 && dialogs::confirm(hwnd, tr!("Empty Recycle Bin"), &tf!("Permanently delete all {0} item(s) in the Recycle Bin?", n)) {
                    crate::recycle::empty();
                }
            }
            15 => {
                let all = self.tab().items.clone();
                std::thread::spawn(move || {
                    vfs::recycle_restore(&all);
                });
            }
            16 => {
                if let Loc::Archive(file, _) = &loc {
                    crate::ctxmenu::extract_zip(hwnd, file);
                }
            }
            _ => {}
        }
    }

    fn sidebar_menu(&mut self, idx: Option<usize>, sx: i32, sy: i32) {
        let hwnd = self.hwnd;
        let cfg = self.cfg.clone();
        let Some(i) = idx else {
            let m = Menu::new();
            m.item(1, tr!("New section...")).sep();
            for (si, s) in cfg.sections.iter().enumerate() {
                m.check(100 + si, &s.title, s.visible);
            }
            m.sep().item(2, tr!("Reset sidebar to defaults"));
            match m.show(hwnd, sx, sy) {
                1 => new_section_dialog(hwnd),
                2 => {
                    if dialogs::confirm(hwnd, tr!("Reset sidebar"), tr!("Restore the default sidebar sections and items?")) {
                        config::update(|c| c.sections = Config::default().sections);
                    }
                }
                id @ 100..=199 => {
                    let si = id - 100;
                    config::update(|c| {
                        if let Some(s) = c.sections.get_mut(si) {
                            s.visible = !s.visible;
                        }
                    });
                }
                _ => {}
            }
            return;
        };
        let e = self.side[i].clone();
        if e.header && cfg.sections.get(e.section).is_none() {
            return self.part_menu(e.section, e.collapsed, sx, sy);
        }
        // (what Folder Options adds isn't in a section)
        let none = SidebarSection { title: String::new(), kind: SectionKind::Drives, collapsed: false, visible: true, items: vec![] };
        let sec = cfg.sections.get(e.section).unwrap_or(&none);
        let custom = sec.kind == SectionKind::Custom;
        if e.header {
            let m = Menu::new();
            if custom {
                m.item(1, tr!("Add item...")).item(2, tr!("Add current folder here")).sep();
            } else if sec.kind == SectionKind::Network {
                m.item(20, tr!("Map network drive...")).item(21, tr!("Add a network location...")).item(22, tr!("Add an FTP server...")).sep();
            }
            m.item(3, if e.collapsed { tr!("Expand") } else { tr!("Collapse") }).item(4, tr!("Rename section..."));
            m.item_if(5, tr!("Move section up"), e.section > 0).item_if(6, tr!("Move section down"), e.section + 1 < cfg.sections.len());
            m.item(7, tr!("Hide section"));
            if custom {
                m.item(8, tr!("Delete section"));
            }
            m.sep().item(9, tr!("New section..."));
            let si = e.section;
            match m.show(hwnd, sx, sy) {
                1 => add_item_dialog(hwnd, si),
                2 => {
                    let l = self.tab().loc.clone();
                    pin_to_sidebar(&[l], None);
                }
                3 => config::update(|c| c.sections[si].collapsed = !c.sections[si].collapsed),
                4 => {
                    if let Some(t) = dialogs::prompt(hwnd, tr!("Rename section"), tr!("Section name"), &sec.title) {
                        if !t.trim().is_empty() {
                            config::update(|c| c.sections[si].title = t.trim().to_string());
                        }
                    }
                }
                5 => config::update(|c| c.sections.swap(si, si - 1)),
                6 => config::update(|c| c.sections.swap(si, si + 1)),
                7 => config::update(|c| c.sections[si].visible = false),
                8 => {
                    if dialogs::confirm(hwnd, tr!("Delete section"), &tf!("Delete the section \"{0}\" and its items?", sec.title)) {
                        config::update(|c| {
                            c.sections.remove(si);
                        });
                    }
                }
                9 => new_section_dialog(hwnd),
                20 => map_drive_dialog(hwnd, None),
                21 => add_netloc_dialog(hwnd, None),
                22 => ftp_dialog(hwnd, None),
                _ => {}
            }
            return;
        }
        let m = Menu::new();
        m.item(1, tr!("Open")).item(2, tr!("Open in new tab")).item(3, tr!("Open in new window")).sep();
        if let Some(ci) = e.custom {
            m.item(4, tr!("Rename...")).item(5, tr!("Change location...")).item(6, tr!("Remove from sidebar"));
            m.item_if(7, tr!("Move up"), ci > 0).item_if(8, tr!("Move down"), ci + 1 < sec.items.len());
            let mv = Menu::new();
            let mut any = false;
            for (si, s) in cfg.sections.iter().enumerate() {
                if s.kind == SectionKind::Custom && si != e.section {
                    mv.item(200 + si, &s.title);
                    any = true;
                }
            }
            if any {
                m.sub(tr!("Move to section"), mv);
            }
        } else {
            m.item(9, tr!("Pin to a section"));
        }
        match &e.extra {
            sidebar::Extra::Mapped(_) => {
                m.sep().item(10, tr!("Disconnect"));
            }
            sidebar::Extra::NetLoc(_) => {
                m.sep().item(11, tr!("Edit...")).item(12, tr!("Remove"));
            }
            sidebar::Extra::Ftp(_) => {
                m.sep().item(13, tr!("Edit server...")).item(14, tr!("Remove server"));
            }
            _ => {}
        }
        if let Some(Loc::Local(p)) = &e.target {
            m.sep().item(15, tr!("Open in Terminal")).item(16, tr!("Properties"));
            if crate::eject::offered(p) { m.item(17, tr!("Eject")); }
            let _ = p;
        }
        if e.target == Some(Loc::ThisPc) {
            m.sep().item(16, tr!("Properties"));
        }
        let si = e.section;
        let target = e.target.clone();
        match m.show(hwnd, sx, sy) {
            1 => {
                if let Some(t) = target {
                    self.navigate(t, true)
                }
            }
            2 => {
                if let Some(t) = target {
                    self.new_tab(t)
                }
            }
            3 => {
                if let Some(t) = target {
                    open_window(t, None)
                }
            }
            17 => if let Some(Loc::Local(p)) = &target { crate::eject::eject(p); },
            4 => {
                let ci = e.custom.unwrap();
                if let Some(t) = dialogs::prompt(hwnd, tr!("Rename"), tr!("Label"), &e.label) {
                    if !t.trim().is_empty() {
                        config::update(|c| c.sections[si].items[ci].label = t.trim().to_string());
                    }
                }
            }
            5 => {
                let ci = e.custom.unwrap();
                let cur = cfg.sections[si].items[ci].target.clone();
                if let Some(t) = dialogs::form(hwnd, tr!("Change location"), "", vec![Field::path("Folder, drive, \\\\server\\share or ftp:// address", &cur)], tr!("Save")) {
                    let v = t[0].text();
                    if Loc::parse(&v).is_some() {
                        config::update(|c| c.sections[si].items[ci].target = v.trim().to_string());
                    }
                }
            }
            6 => {
                let ci = e.custom.unwrap();
                config::update(|c| {
                    c.sections[si].items.remove(ci);
                });
            }
            7 => {
                let ci = e.custom.unwrap();
                config::update(|c| c.sections[si].items.swap(ci, ci - 1));
            }
            8 => {
                let ci = e.custom.unwrap();
                config::update(|c| c.sections[si].items.swap(ci, ci + 1));
            }
            id @ 200..=299 => {
                let ci = e.custom.unwrap();
                let to = id - 200;
                config::update(|c| {
                    let it = c.sections[si].items.remove(ci);
                    c.sections[to].items.push(it);
                });
            }
            9 => {
                if let Some(t) = target {
                    pin_to_sidebar(&[t], Some(e.label.clone()))
                }
            }
            10 => {
                if let sidebar::Extra::Mapped(l) = &e.extra {
                    if let Err(er) = vfs::disconnect_drive(l, true) {
                        dialogs::error(hwnd, &er);
                    }
                }
            }
            11 => {
                if let sidebar::Extra::NetLoc(ni) = e.extra {
                    add_netloc_dialog(hwnd, Some(ni))
                }
            }
            12 => {
                if let sidebar::Extra::NetLoc(ni) = e.extra {
                    config::update(|c| {
                        if ni < c.netlocs.len() {
                            c.netlocs.remove(ni);
                        }
                    })
                }
            }
            13 => {
                if let sidebar::Extra::Ftp(id) = &e.extra {
                    ftp_dialog(hwnd, Some(id.clone()))
                }
            }
            14 => {
                if let sidebar::Extra::Ftp(id) = &e.extra {
                    let id = id.clone();
                    config::update(|c| c.ftp.retain(|f| f.id != id));
                }
            }
            15 => {
                if let Some(Loc::Local(p)) = &target {
                    fileops::terminal_here(hwnd, p)
                }
            }
            16 => match &target {
                Some(Loc::Local(p)) => fileops::properties(hwnd, p),
                Some(Loc::ThisPc) => fileops::pc_properties(),
                _ => {}
            },
            _ => {}
        }
    }

    // ------------------------------------------------------------------ drag & drop
    fn drop_target_at(&self, x: i32, y: i32) -> (Option<Loc>, Option<usize>) {
        // Returns (destination, custom section to pin into)
        if gfx::hit(&self.r_side, x, y) {
            let yy = y - self.r_side.top + self.side_scroll.pos;
            match sidebar::hit(&self.side, yy, self.dpi) {
                Some(i) => {
                    let e = &self.side[i];
                    if e.header {
                        let custom = self.cfg.sections.get(e.section).is_some_and(|s| s.kind == SectionKind::Custom);
                        return (None, if custom { Some(e.section) } else { None });
                    }
                    return (e.target.clone(), None);
                }
                None => {
                    let last = self.cfg.sections.iter().rposition(|s| s.kind == SectionKind::Custom && s.visible);
                    return (None, last);
                }
            }
        }
        if gfx::hit(&self.r_rows, x, y) {
            let loc = &self.tab().loc;
            if let Some(vi) = self.row_at(x, y) {
                let it = &self.tab().items[self.tab().view[vi] as usize];
                if it.is_container() {
                    return (it.target(loc), None);
                }
            }
            return (Some(loc.clone()), None);
        }
        (None, None)
    }
    fn handle_drop(&mut self, eps: Vec<Ep>, x: i32, y: i32) -> Option<Arc<transfer::Job>> {
        if eps.is_empty() {
            return None;
        }
        let (dest, pin) = self.drop_target_at(x, y);
        if let Some(si) = pin {
            let locs: Vec<Loc> = eps.iter().map(|e| e.loc()).filter(|l| !matches!(l, Loc::Local(p) if !is_dir(p))).collect();
            if !locs.is_empty() {
                pin_into_section(si, &locs);
            }
            return None;
        }
        let dest = dest?;
        let Some(dep) = dest.ep().filter(|_| dest.writable()) else {
            unsafe { MessageBeep(0) };
            return None;
        };
        if eps.iter().any(|e| *e == dep) {
            return None;
        }
        if !key_down(VK_CONTROL) && crate::ctxmenu::link_drives(self.hwnd, &eps, &dep) {
            return None;
        }
        let op = if key_down(VK_CONTROL) {
            Op::Copy
        } else if key_down(VK_SHIFT) {
            Op::Move
        } else {
            match (&eps[0], &dep) {
                (Ep::Local(a), Ep::Local(b)) if volume_of(a) == volume_of(b) => Op::Move,
                _ => Op::Copy,
            }
        };
        Some(transfer::start(op, eps, Some(dep), Policy::Ask))
    }
    fn start_drag(&mut self) {
        let eps = self.selected_eps();
        // (a file inside an archive: the whole archive would be moved)
        if eps.is_empty() || self.selected_items().iter().any(crate::search::in_archive) {
            return;
        }
        if eps.iter().all(|e| matches!(e, Ep::Local(_))) {
            let paths: Vec<String> = eps.iter().filter_map(|e| if let Ep::Local(p) = e { Some(p.clone()) } else { None }).collect();
            unsafe { ReleaseCapture() };
            self.mouse = Mouse::Idle;
            fileops::drag_files(self.hwnd, &paths);
        } else {
            self.mouse = Mouse::InternalDrag { eps };
            unsafe { SetCursor(LoadCursorW(0, IDC_HAND)) };
        }
    }

    // ------------------------------------------------------------------ painting
    fn on_paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = zeroed();
            let wdc = BeginPaint(self.hwnd, &mut ps);
            let r = client_rect(self.hwnd);
            let dc = self.bb.prepare(wdc, r.right.max(1), r.bottom.max(1));
            // The back buffer keeps its content between paints, so only the
            // invalid part needs to be redrawn (thumbnail cells arrive one by one).
            let saved = SaveDC(dc);
            IntersectClipRect(dc, ps.rcPaint.left, ps.rcPaint.top, ps.rcPaint.right, ps.rcPaint.bottom);
            self.paint_rc = ps.rcPaint;
            self.draw(dc, &r);
            RestoreDC(dc, saved);
            self.bb.present(wdc, &ps.rcPaint);
            EndPaint(self.hwnd, &ps);
        }
        self.preview_sync();
    }
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        self.draw_tabs(dc, r, &t);
        self.draw_nav(dc, r, &t);
        self.draw_cmd(dc, &t);
        if self.cfg.nav_pane {
            self.draw_sidebar(dc, &t);
        }
        self.draw_list(dc, &t);
        if self.pane_on() {
            self.draw_pane(dc, &t);
        }
        if self.pick.is_some() {
            self.draw_pick(dc, &t);
        } else if self.cfg.status_bar {
            self.draw_status(dc, &t);
        }
    }
    fn draw_sidebar(&mut self, dc: HDC, t: &Theme) {
        let t = *t;
        unsafe {
            let s = SaveDC(dc);
            IntersectClipRect(dc, self.r_side.left, self.r_side.top, self.r_side.right, self.r_side.bottom);
            let content = sidebar::content_height(&self.side, self.dpi);
            self.side_scroll.set(content, gfx::height(&self.r_side));
            let cur_key = self.tab().loc.key();
            let hover = if let Hit::Side(i) = self.hover { Some(i) } else { None };
            let drop = match &self.mouse {
                Mouse::SideDrag { over, .. } => *over,
                _ => self.drop_hint,
            };
            sidebar::draw(dc, &self.r_side, &self.side, self.side_scroll.pos, &cur_key, hover, drop, &self.fonts, &t);
            self.side_scroll.draw(dc, &self.side_track(), &t, self.dpi);
            RestoreDC(dc, s);
        }
        gfx::vline(dc, self.r_side.right, self.r_side.top, self.r_side.bottom, t.border);
    }
    fn draw_tabs(&mut self, dc: HDC, r: &RECT, t: &Theme) {
        let s = |v| sc(v, self.dpi);
        gfx::fill(dc, &self.r_tabs, t.sidebar);
        let modern = self.cfg.modern_titlebar;
        let n = self.tabs.len() as i32;
        // In the modern title bar the caption buttons and a strip of empty
        // space (to drag the window) stay free at the right.
        let avail = if modern { r.right - Caption::width(self.dpi) - s(110) } else { r.right - s(60) };
        let tw = (avail / n.max(1)).min(s(240)).max(s(60));
        let mut x = s(8);
        self.tab_rects.clear();
        // Inactive windows dim their title row like the system caption does.
        let win_active = self.cap.active || !modern;
        let text_col = if win_active { t.text } else { t.dim };
        let saved = unsafe { SaveDC(dc) };
        if modern {
            let a = self.cap.area();
            unsafe { IntersectClipRect(dc, 0, 0, a.left, self.r_tabs.bottom) };
        }
        for (i, tab) in self.tabs.iter().enumerate() {
            let tr = gfx::rc(x, s(6), x + tw - s(2), self.r_tabs.bottom);
            let active = i == self.cur;
            let hot = self.hover == Hit::Tab(i) || self.hover == Hit::TabClose(i);
            if active {
                gfx::round_fill(dc, &gfx::rc(tr.left, tr.top, tr.right, tr.bottom + s(8)), s(6), t.surface);
            } else if hot {
                gfx::round_fill(dc, &gfx::inflate(&tr, 0, -s(3)), s(6), t.hover);
            }
            let glyph = match tab.loc {
                Loc::ThisPc => g::PC,
                Loc::Network | Loc::Server(_) => g::NETWORK,
                Loc::Recycle => g::RECYCLE,
                Loc::Ftp(..) => g::GLOBE,
                Loc::Search(..) => g::SEARCH,
                Loc::Recent => sidebar::RECENT_GLYPH,
                Loc::Library(_) => sidebar::LIBRARY_GLYPH,
                _ => g::FOLDER,
            };
            let gr = gfx::rcw(tr.left + s(8), tr.top, s(18), gfx::height(&tr));
            let icon = if glyph == g::FOLDER { folder_icon(&tab.loc) } else { self.side_data.icons.get(&tab.loc.key()).copied().unwrap_or(-1) };
            if icon >= 0 {
                icons::draw_centered(dc, icon, &gr, icons::Size::Small);
            } else {
                gfx::glyph(dc, self.fonts.icon_sm, glyph, &gr, if active && win_active { t.accent } else { t.dim });
            }
            let cr = gfx::rcw(tr.right - s(28), tr.top + (gfx::height(&tr) - s(22)) / 2, s(22), s(22));
            let lr = gfx::rc(gr.right + s(6), tr.top, cr.left - s(2), tr.bottom);
            let title = if tab.loading && !tab.refreshing { format!("{} …", tab.loc.title()) } else { tab.loc.title() };
            gfx::label(dc, &title, &lr, if active { text_col } else { t.dim }, self.fonts.ui);
            if active || hot {
                if self.hover == Hit::TabClose(i) {
                    gfx::round_fill(dc, &cr, s(4), t.press);
                }
                gfx::glyph(dc, self.fonts.icon_sm, g::CLOSE, &cr, t.dim);
            }
            self.tab_rects.push((tr, cr));
            x += tw;
        }
        self.newtab_rect = gfx::rcw(x + s(4), s(8), s(30), s(26));
        if self.hover == Hit::NewTab {
            gfx::round_fill(dc, &self.newtab_rect, s(4), t.hover);
        }
        gfx::glyph(dc, self.fonts.icon_sm, g::ADD, &self.newtab_rect, text_col);
        unsafe { RestoreDC(dc, saved) };
        if modern {
            let maxed = unsafe { IsZoomed(self.hwnd) } != 0;
            self.cap.draw(dc, t, maxed);
        }
    }
    fn draw_button(&self, dc: HDC, r: &RECT, c: Cmd, t: &Theme) {
        let s = |v| sc(v, self.dpi);
        let tab = self.tab();
        let has_sel = !tab.selected().is_empty();
        let writable = tab.loc.writable();
        // a folder of Windows (looked up only for one, this runs with every paint)
        let fixed = matches!(tab.selected()[..], [i] if tab.items.get(i as usize).and_then(|it| it.path(&tab.loc)).is_some_and(|p| is_protected(&p)));
        let enabled = match c {
            Cmd::Back => !tab.back.is_empty(),
            Cmd::Forward => !tab.fwd.is_empty(),
            Cmd::Up => tab.loc.parent().is_some(),
            Cmd::Cut | Cmd::Delete => has_sel && !matches!(tab.loc, Loc::ThisPc | Loc::Archive(..)) && !fixed,
            Cmd::Copy => has_sel,
            Cmd::Rename => has_sel && ((writable && !fixed) || tab.focus.and_then(|vi| tab.view.get(vi)).is_some_and(|&ii| self.drive_to_name(ii as usize).is_some())),
            Cmd::Paste => writable,
            _ => true,
        };
        let hot = self.hover == Hit::Btn(c) && enabled;
        let active = c == Cmd::Hidden && self.cfg.show_hidden;
        if hot || active {
            gfx::round_fill(dc, r, s(4), if active && !hot { t.sel } else { t.hover });
        }
        let col = if enabled { t.text } else { blend_dim(t) };
        let (glyph, label) = match c {
            Cmd::Back => (g::BACK, ""),
            Cmd::Forward => (g::FORWARD, ""),
            Cmd::Up => (g::UP, ""),
            Cmd::Refresh => (g::REFRESH, ""),
            Cmd::New => (g::ADD, tr!("New")),
            Cmd::Cut => (g::CUT, ""),
            Cmd::Copy => (g::COPY, ""),
            Cmd::Paste => (g::PASTE, ""),
            Cmd::Rename => (g::RENAME, ""),
            Cmd::Delete => (g::DELETE, ""),
            Cmd::Sort => (g::SORT, tr!("Sort")),
            Cmd::View => (self.view().glyph(), tr!("View")),
            Cmd::Hidden => (g::EYE, ""),
            Cmd::More => (g::MORE, ""),
        };
        if label.is_empty() {
            gfx::glyph(dc, self.fonts.icon, glyph, r, col);
        } else {
            let gr = gfx::rcw(r.left + s(4), r.top, s(26), gfx::height(r));
            gfx::glyph(dc, self.fonts.icon, glyph, &gr, if c == Cmd::New { t.accent } else { col });
            let lr = gfx::rc(gr.right + s(2), r.top, r.right - s(4), r.bottom);
            gfx::label(dc, label, &lr, col, self.fonts.ui);
        }
    }
    fn draw_nav(&mut self, dc: HDC, r: &RECT, t: &Theme) {
        let s = |v| sc(v, self.dpi);
        gfx::fill(dc, &gfx::rc(0, self.r_nav.top, r.right, self.r_cmd.bottom), t.surface);
        for (br, c) in self.btns.clone() {
            if br.top >= self.r_nav.top && br.bottom <= self.r_nav.bottom {
                self.draw_button(dc, &br, c, t);
            }
        }
        // address box
        let ar = self.r_addr;
        gfx::round_fill(dc, &ar, s(5), t.input);
        gfx::round_frame(dc, &ar, s(5), if self.addr_editing { t.accent } else { t.border });
        self.crumb_rects.clear();
        if !self.addr_editing {
            let crumbs = self.tab().loc.crumbs();
            let font = self.fonts.ui;
            let sep_w = s(20);
            let widths: Vec<i32> = crumbs.iter().map(|(l, _)| gfx::measure(dc, font, l) + s(14)).collect();
            let avail = gfx::width(&ar) - s(16);
            // Drop crumbs from the left until they fit.
            let mut start = 0;
            while start + 1 < crumbs.len() && widths[start..].iter().sum::<i32>() + sep_w * (crumbs.len() - start) as i32 > avail {
                start += 1;
            }
            let mut x = ar.left + s(6);
            if start > 0 {
                let er = gfx::rcw(x, ar.top, s(20), gfx::height(&ar));
                gfx::text(dc, "…", &er, t.dim, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER);
                x = er.right;
            }
            for (i, (label, loc)) in crumbs.iter().enumerate().skip(start) {
                if i > start || start > 0 {
                    let sr = gfx::rcw(x, ar.top, sep_w, gfx::height(&ar));
                    gfx::glyph(dc, self.fonts.icon_sm, g::CHEVRON_RIGHT, &sr, t.dim);
                    x += sep_w;
                }
                let w = widths[i].min(ar.right - s(6) - x);
                if w <= 0 {
                    break;
                }
                let cr = gfx::rcw(x, ar.top + s(4), w, gfx::height(&ar) - s(8));
                if self.hover == Hit::Crumb(self.crumb_rects.len()) {
                    gfx::round_fill(dc, &cr, s(4), t.hover);
                }
                gfx::text(dc, label, &cr, t.text, font, DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_END_ELLIPSIS);
                self.crumb_rects.push((cr, loc.clone()));
                x += w;
            }
        }
        // search box
        let sr = self.r_search;
        gfx::round_fill(dc, &sr, s(5), t.input);
        let focused = unsafe { GetFocus() } == self.search;
        gfx::round_frame(dc, &sr, s(5), if focused { t.accent } else { t.border });
        gfx::glyph(dc, self.fonts.icon_sm, g::SEARCH, &gfx::rcw(sr.left + s(6), sr.top, s(24), gfx::height(&sr)), t.dim);
        gfx::hline(dc, 0, r.right, self.r_nav.bottom, t.border);
    }
    fn draw_cmd(&mut self, dc: HDC, t: &Theme) {
        for (br, c) in self.btns.clone() {
            if br.top >= self.r_cmd.top {
                self.draw_button(dc, &br, c, t);
            }
        }
        // separators
        let s = |v| sc(v, self.dpi);
        for c in [Cmd::Cut, Cmd::Sort] {
            if let Some((br, _)) = self.btns.iter().find(|(_, x)| *x == c) {
                gfx::vline(dc, br.left - s(6), br.top + s(6), br.bottom - s(6), t.border);
            }
        }
        gfx::hline(dc, 0, self.r_cmd.right, self.r_cmd.bottom - 1, t.border);
    }
    fn draw_status(&self, dc: HDC, t: &Theme) {
        let s = |v| sc(v, self.dpi);
        let r = self.r_status;
        gfx::fill(dc, &r, t.surface);
        gfx::hline(dc, r.left, r.right, r.top, t.border);
        let tab = self.tab();
        let sel = tab.selected();
        // Items in collapsed groups still count as shown.
        let shown = tab.view.len() + tab.groups.iter().filter(|g| g.collapsed).map(|g| g.total).sum::<usize>();
        let mut txt = tf!("{0} items", fmt_count(shown as u64));
        if shown < tab.items.len() && !tab.loading {
            txt.push_str(&tf!(" ({0} hidden or filtered)", fmt_count((tab.items.len() - shown) as u64)));
        }
        if !sel.is_empty() {
            let size: u64 = sel.iter().map(|&i| &tab.items[i]).filter(|i| i.kind == Kind::File).map(|i| i.size).sum();
            txt.push_str(&tf!("    {0} selected", fmt_count(sel.len() as u64)));
            if size > 0 {
                txt.push_str(&format!("  {}", fmt_size(size)));
            }
        }
        let lr = gfx::rc(r.left + s(12), r.top, r.right / 2, r.bottom);
        gfx::label(dc, &txt, &lr, t.dim, self.fonts.small);
        let right = if tab.loading {
            if tab.loc.is_search() {
                tf!("Searching… {0} found", fmt_count(tab.items.len() as u64))
            } else {
                tr!("Loading…").to_string()
            }
        } else if let Some((free, total)) = tab.free {
            tf!("{0} free of {1}", fmt_size(free), fmt_size(total))
        } else {
            String::new()
        };
        let views = self.status_views();
        for (br, v) in &views {
            let active = self.view() == *v;
            let hot = self.hover == Hit::StatusView(*v);
            if hot || active {
                gfx::round_fill(dc, br, s(4), if active { t.sel } else { t.hover });
            }
            // lines and squares: the menu's own Details icon looks like squares at this size
            let icon = if *v == View::Details { g::LIST } else { v.glyph() };
            gfx::glyph(dc, self.fonts.icon, icon, br, if hot || active { t.text } else { t.dim });
        }
        let end = views.first().map_or(r.right, |(b, _)| b.left);
        let rr = gfx::rc(r.right / 2, r.top, end - s(12), r.bottom);
        gfx::text(dc, &right, &rr, t.dim, self.fonts.small, DT_SINGLELINE | DT_VCENTER | DT_RIGHT);
    }
    fn display_name(&self, it: &Item) -> Vec<u16> {
        if !self.cfg.show_ext && it.kind == Kind::File {
            let n = it.name_str();
            let (stem, ext) = split_ext(&n);
            if !ext.is_empty() {
                return w(stem);
            }
        }
        it.wname().to_vec()
    }
    fn item_icon(&mut self, ii: usize) -> (i32, char) {
        let loc = self.tab().loc.clone();
        let hwnd = self.hwnd;
        let tid = self.tab().id;
        let it = &mut self.tabs[self.cur].items[ii];
        if it.icon >= 0 {
            return (it.icon, it.glyph);
        }
        if it.glyph != '\0' && it.icon == -1 {
            return (-1, it.glyph);
        }
        match it.kind {
            Kind::Dir => {
                it.icon = icons::ext_info("", true).0;
                (it.icon, '\0')
            }
            Kind::File => {
                let name = it.name_str();
                let ext = ext_of(&name);
                let base = icons::ext_info(&ext, false).0;
                if icons::needs_own_icon(&ext) && !crate::cloudfiles::online_only(it.attrs) {
                    if let Some(p) = it.path(&loc) {
                        if let Some(i) = icons::cached_path_icon(&p) {
                            it.icon = i;
                            return (i, '\0');
                        }
                        if it.icon != -2 {
                            it.icon = -2;
                            icons::request(icons::IconJob { hwnd, msg: WM_ICON, tag: tid, path: p });
                        }
                    }
                    return (base, '\0');
                }
                it.icon = base;
                (base, '\0')
            }
            _ => (-1, if it.glyph == '\0' { g::FOLDER } else { it.glyph }),
        }
    }
    fn cell_text(&self, it: &Item, c: Col) -> String {
        match c {
            Col::Name => it.name_str(),
            Col::Info => it.info().to_string(),
            Col::Date => fmt_time(it.mtime),
            Col::Type => type_name(it),
            Col::Size => match it.kind {
                Kind::File => fmt_kb(it.size),
                Kind::Drive if it.size > 0 => fmt_size(it.size),
                _ => String::new(),
            },
            Col::Free => match &it.extra {
                Some(e) if it.kind == Kind::Drive && e.total > 0 => fmt_size(e.free),
                _ => String::new(),
            },
            Col::Plugin => self.plugin_cells.get(&it.name_str()).map(|c| c.text.clone()).unwrap_or_default(),
        }
    }
    /// Which plugin column applies to the current folder; start reading its values.
    fn update_plugin_column(&mut self) {
        let folder = match &self.tab().loc {
            Loc::Local(p) => Some(p.clone()),
            _ => None,
        };
        let col = folder.as_ref().and_then(|f| crate::plugins::column_for(f).map(|c| (f.clone(), c)));
        let changed = col.as_ref().map(|(f, c)| (f.to_lowercase(), c.plugin.clone())) != self.plugin_col.as_ref().map(|(f, c)| (f.to_lowercase(), c.plugin.clone()));
        if changed {
            self.plugin_cells.clear();
            self.plugin_col = col;
            unsafe {
                if self.plugin_col.is_some() {
                    SetTimer(self.hwnd, T_PLUGINCOL, 4000, std::ptr::null());
                } else {
                    KillTimer(self.hwnd, T_PLUGINCOL);
                }
            }
        }
        self.fetch_plugin_cells();
    }
    fn fetch_plugin_cells(&mut self) {
        let Some((folder, def)) = self.plugin_col.clone() else { return };
        if self.plugin_cells_busy || self.tab().loading {
            return;
        }
        let names: Vec<String> = self.tab().items.iter().map(|i| i.name_str()).collect();
        if names.is_empty() {
            return;
        }
        self.plugin_cells_busy = true;
        let hwnd = self.hwnd;
        std::thread::spawn(move || {
            let mut all = std::collections::HashMap::new();
            for chunk in names.chunks(500) {
                all.extend(crate::plugins::column_values(&def, &folder, chunk));
            }
            post_box(hwnd, WM_PLUGINCELLS, 0, (folder, all));
        });
    }
    /// Draw an item image: its thumbnail when there is one, else its icon at `px`.
    fn draw_image(&self, dc: HDC, it: &Item, icon: (i32, char), ir: &RECT, px: i32, bottom: bool, thumbs_on: bool, loc: &Loc, wanted: &mut Vec<(thumbs::Key, String)>, t: &Theme) {
        if thumbs_on {
            if let Some((k, p)) = self.thumb_key(it, loc, px) {
                match thumbs::lookup(&k) {
                    thumbs::Look::Ready(th) => {
                        thumbs::draw_in(dc, &th, ir, bottom);
                        if self.cfg.thumb_type_icon && it.kind == Kind::File {
                            type_badge(dc, &th, ir, bottom, icons::ext_info(&ext_of(&it.name_str()), false).0, self.dpi);
                        }
                        return;
                    }
                    thumbs::Look::Failed => {}
                    thumbs::Look::Missing => wanted.push((k, p)),
                }
            }
        }
        self.draw_icon_px(dc, icon, ir, px, t);
        self.cloud_badge(dc, it, ir, t);
    }
    /// A small cloud on the icon of a file whose content is only online.
    fn cloud_badge(&self, dc: HDC, it: &Item, ir: &RECT, t: &Theme) {
        if it.kind != Kind::File || !crate::cloudfiles::online_only(it.attrs) {
            return;
        }
        let side = (gfx::width(ir) / 3).clamp(self.s(11), self.s(22));
        let r = gfx::rc(ir.left, ir.bottom - side, ir.left + side, ir.bottom);
        gfx::round_fill(dc, &r, side / 2, t.bg);
        gfx::glyph(dc, self.glyph_font_exact(side * 4 / 5), g::CLOUD, &r, t.accent);
    }
    /// A system image list icon (or a glyph) centred in `ir` at about `px` pixels.
    fn draw_icon_px(&self, dc: HDC, (icon, glyph): (i32, char), ir: &RECT, px: i32, t: &Theme) {
        if icon >= 0 {
            let im = icons::images();
            if px <= im.small_px {
                icons::draw_centered(dc, icon, ir, icons::Size::Small);
            } else if px == im.large_px {
                icons::draw_centered(dc, icon, ir, icons::Size::Large);
            } else if px == im.xl_px {
                icons::draw_centered(dc, icon, ir, icons::Size::Xl);
            } else {
                match thumbs::icon_image(icon, px) {
                    Some(img) => thumbs::draw_in(dc, &img, ir, false),
                    None => icons::draw_centered(dc, icon, ir, icons::Size::Xl),
                }
            }
        } else {
            gfx::glyph(dc, self.glyph_font(px), glyph, ir, t.accent);
        }
    }
    /// Explorer's drive capacity bar: accent fill, red when almost full.
    fn draw_capacity(&self, dc: HDC, r: &RECT, free: u64, total: u64, t: &Theme) {
        let (track, border) = if t.dark { (gfx::rgb(58, 58, 58), gfx::rgb(86, 86, 86)) } else { (gfx::rgb(230, 230, 230), gfx::rgb(188, 188, 188)) };
        gfx::fill(dc, r, track);
        let inner = gfx::inflate(r, -1, -1);
        let w = (gfx::width(&inner) as f64 * used_frac(free, total)).round() as i32;
        if w > 0 {
            let col = if bar_danger(free, total) { gfx::rgb(218, 38, 38) } else { t.accent };
            gfx::fill(dc, &gfx::rc(inner.left, inner.top, inner.left + w, inner.bottom), col);
        }
        gfx::frame(dc, r, border);
    }
    fn draw_checkbox(&self, dc: HDC, r: &RECT, checked: bool, t: &Theme) {
        let rad = self.s(3);
        if checked {
            gfx::round_fill(dc, r, rad, t.accent);
            gfx::glyph(dc, self.fonts.icon_sm, g::CHECK, r, t.accent_text);
        } else {
            gfx::round_fill(dc, r, rad, t.bg);
            gfx::round_frame(dc, r, rad, t.dim);
        }
    }
    fn draw_group_header(&self, dc: HDC, hr: &RECT, gr: &Group, hot: bool, t: &Theme) {
        let s = |v| self.s(v);
        let band = gfx::rc(hr.left, hr.top + s(6), hr.right, hr.bottom - s(2));
        if hot {
            gfx::round_fill(dc, &band, s(4), t.hover);
        }
        let cr = gfx::rcw(band.left + s(4), band.top, s(16), gfx::height(&band));
        gfx::glyph(dc, self.fonts.icon_sm, if gr.collapsed { g::CHEVRON_RIGHT } else { g::CHEVRON_DOWN }, &cr, t.text);
        let title = if gr.collapsed { format!("{} ({})", gr.title, gr.total) } else { gr.title.to_string() };
        let tx = cr.right + s(8);
        let tw = gfx::measure(dc, self.fonts.ui, &title);
        gfx::label(dc, &title, &gfx::rc(tx, band.top, band.right, band.bottom), t.text, self.fonts.ui);
        let lx = tx + tw + s(12);
        if lx < band.right - s(4) {
            gfx::hline(dc, lx, band.right - s(4), (band.top + band.bottom) / 2, t.border);
        }
    }
    /// Tiles: image on the left, then name and two lines of details (or the
    /// capacity bar and free space of a drive).
    fn draw_tile(&self, dc: HDC, it: &Item, icon: (i32, char), r: &RECT, name: &[u16], nf: HFONT, txt_col: COLORREF, thumbs_on: bool, loc: &Loc, wanted: &mut Vec<(thumbs::Key, String)>, t: &Theme) {
        let s = |v| self.s(v);
        let px = s(48);
        let ir = gfx::rcw(r.left + s(8), r.top + (gfx::height(r) - px) / 2, px, px);
        self.draw_image(dc, it, icon, &ir, px, false, thumbs_on, loc, wanted, t);
        let tx = ir.right + s(8);
        let right = r.right - s(8);
        let (lh, sh) = (s(18), s(16));
        let space = it.extra.as_ref().filter(|e| it.kind == Kind::Drive && e.total > 0).map(|e| (e.free, e.total));
        if let Some((free, total)) = space {
            let bar_h = s(13);
            let block = lh + s(3) + bar_h + s(3) + sh;
            let mut y = r.top + (gfx::height(r) - block) / 2;
            gfx::label_w(dc, name, &gfx::rc(tx, y, right, y + lh), txt_col, nf);
            y += lh + s(3);
            let bw = (right - tx).min(s(186));
            self.draw_capacity(dc, &gfx::rcw(tx, y, bw, bar_h), free, total, t);
            y += bar_h + s(3);
            gfx::label(dc, &tf!("{0} free of {1}", fmt_size(free), fmt_size(total)), &gfx::rc(tx, y, right, y + sh), t.dim, self.fonts.small);
            return;
        }
        let lines: Vec<String> = match it.kind {
            Kind::File => vec![type_name(it), fmt_size(it.size)],
            Kind::Dir if !it.info().is_empty() => vec![tr!("File folder").into(), it.info().to_string()],
            Kind::Dir => vec![tr!("File folder").into()],
            Kind::NetLoc | Kind::FtpServer | Kind::Share => vec![it.info().to_string()],
            Kind::Drive if it.extra.as_ref().is_some_and(|e| e.space_pending) => vec![type_name(it)],
            _ => vec![],
        };
        let lines: Vec<String> = lines.into_iter().filter(|l| !l.is_empty()).collect();
        let block = lh + lines.len() as i32 * sh;
        let mut y = r.top + (gfx::height(r) - block) / 2;
        gfx::label_w(dc, name, &gfx::rc(tx, y, right, y + lh), txt_col, nf);
        y += lh;
        for l in &lines {
            gfx::text(dc, l, &gfx::rc(tx, y, right, y + sh), t.dim, self.fonts.small, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_PATH_ELLIPSIS);
            y += sh;
        }
    }
    /// Content: one item per row, image, name and type on the left, date and
    /// size (or drive space) on the right.
    fn draw_content(&self, dc: HDC, it: &Item, icon: (i32, char), r: &RECT, name: &[u16], nf: HFONT, txt_col: COLORREF, thumbs_on: bool, loc: &Loc, wanted: &mut Vec<(thumbs::Key, String)>, t: &Theme) {
        let s = |v| self.s(v);
        let ind = self.cb_indent();
        let px = s(48).min(gfx::height(r) - s(4));
        let ir = gfx::rcw(r.left + ind + s(8), r.top + (gfx::height(r) - px) / 2, px, px);
        self.draw_image(dc, it, icon, &ir, px, false, thumbs_on, loc, wanted, t);
        let tx = r.left + ind + s(68);
        let side = self.content_side(r);
        let y1 = r.top + s(8);
        let y2 = r.top + gfx::height(r) / 2 + s(2);
        gfx::label_w(dc, name, &gfx::rc(tx, y1, side - s(8), y1 + s(22)), txt_col, nf);
        let sub = if it.kind != Kind::Drive && !it.info().is_empty() { it.info().to_string() } else { type_name(it) };
        gfx::text(dc, &sub, &gfx::rc(tx, y2, side - s(8), y2 + s(18)), t.dim, self.fonts.small, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_PATH_ELLIPSIS);
        let pairs: Vec<(&str, String)> = match it.kind {
            Kind::Drive => match &it.extra {
                Some(e) if e.total > 0 => vec![(tr!("Free space: "), fmt_size(e.free)), (tr!("Total size: "), fmt_size(e.total))],
                _ => vec![],
            },
            Kind::File => vec![(tr!("Date modified: "), fmt_time(it.mtime)), ("Size: ", fmt_size(it.size))],
            _ if it.mtime > 0 => vec![(tr!("Date modified: "), fmt_time(it.mtime))],
            _ => vec![],
        };
        for (k, (label, value)) in pairs.iter().enumerate() {
            let y = if k == 0 { y1 + s(2) } else { y2 };
            let lw = gfx::measure(dc, self.fonts.small, label);
            gfx::label(dc, label, &gfx::rc(side, y, r.right - s(8), y + s(18)), t.dim, self.fonts.small);
            gfx::label(dc, value, &gfx::rc(side + lw, y, r.right - s(8), y + s(18)), t.text, self.fonts.small);
        }
    }
    fn draw_list(&mut self, dc: HDC, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        gfx::fill(dc, &self.r_list, t.bg);
        let cols = self.columns();
        let view = self.view();
        let details = view == View::Details;
        let geo = self.geo();
        unsafe {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, self.r_list.left, self.r_list.top, self.r_list.right, self.r_list.bottom);
            if details {
                let hr = self.r_header;
                for (i, c) in cols.iter().enumerate() {
                    let (l, rr) = self.col_x(i);
                    let cell = gfx::rc(l, hr.top, rr, hr.bottom);
                    if self.hover == Hit::Header(i) {
                        gfx::fill(dc, &cell, t.hover);
                    }
                    let tr = gfx::rc(l + s(10), hr.top, rr - s(18), hr.bottom);
                    let right_align = matches!(*c, Col::Size | Col::Free);
                    gfx::text(dc, self.col_title(*c), &tr, t.dim, self.fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | if right_align { DT_RIGHT } else { 0 });
                    if self.cfg.sort_col as usize == i {
                        let ar = gfx::rc(rr - s(18), hr.top, rr - s(4), hr.bottom);
                        gfx::glyph(dc, self.fonts.icon_sm, if self.cfg.sort_asc { g::CHEVRON_UP } else { g::CHEVRON_DOWN }, &ar, t.dim);
                    }
                    gfx::vline(dc, rr, hr.top + s(8), hr.bottom - s(8), t.border);
                }
                gfx::hline(dc, hr.left, hr.right, hr.bottom - 1, t.border);
            }
            IntersectClipRect(dc, self.r_rows.left, self.r_rows.top, self.r_rows.right, self.r_rows.bottom);
            let n = self.tab().view.len();
            let (first, last) = self.visible_range();
            let drop_row = self.drop_hint_row();
            let thumbs_on = self.thumbs_on();
            let px = s(view.icon_px());
            let loc = self.tab().loc.clone();
            let mut wanted: Vec<(thumbs::Key, String)> = Vec::new();
            // The preview / details pane image comes first.
            if let Some(req) = self.pane_thumb_req() {
                wanted.push(req);
            }
            let paint_rc = self.paint_rc;
            let ind = self.cb_indent();
            if geo.flow != Flow::Columns {
                for gi in 0..self.tab().groups.len() {
                    let gr = &self.tab().groups[gi];
                    if gr.title.is_empty() {
                        continue;
                    }
                    let hr = self.group_rect(&geo, gi);
                    if gfx::intersects(&hr, &paint_rc) && gfx::intersects(&hr, &self.r_rows) {
                        self.draw_group_header(dc, &hr, gr, self.hover == Hit::Group(gi), t);
                    }
                }
            }
            for vi in first..last {
                let r = self.rect_with(&geo, vi);
                if !gfx::intersects(&r, &paint_rc) {
                    // Off the invalid area: only make sure its thumbnail is coming.
                    if thumbs_on {
                        let it = &self.tab().items[self.tab().view[vi] as usize];
                        if let Some((k, p)) = self.thumb_key(it, &loc, px) {
                            if let thumbs::Look::Missing = thumbs::lookup(&k) {
                                wanted.push((k, p));
                            }
                        }
                    }
                    continue;
                }
                let ii = self.tab().view[vi] as usize;
                let icon = self.item_icon(ii);
                let it = &self.tab().items[ii];
                let selected = self.tab().sel[ii];
                let hot = self.hover == Hit::Row(vi);
                if selected {
                    gfx::round_fill(dc, &r, s(4), if hot { t.sel_hover } else { t.sel });
                } else if hot {
                    gfx::round_fill(dc, &r, s(4), t.hover);
                } else if view == View::Content {
                    gfx::hline(dc, r.left + s(4), r.right - s(4), r.bottom - 1, t.border);
                }
                if drop_row == Some(vi) {
                    gfx::round_frame(dc, &r, s(4), t.accent);
                }
                if self.tab().focus == Some(vi) && GetFocus() == self.hwnd && !selected {
                    gfx::round_frame(dc, &r, s(4), t.border);
                }
                if let Some(cb) = self.cb_rect(&r) {
                    if view.inline_checkbox() || hot || selected {
                        self.draw_checkbox(dc, &cb, selected, t);
                    }
                }
                let special = if self.cfg.color_ntfs { options::ntfs_color(it.attrs, t) } else { None };
                let txt_col = special.unwrap_or(if it.hidden() { t.dim } else { t.text });
                let nf = self.name_font(hot);
                let name = self.display_name(it);
                match view {
                    View::Details => {
                        for (k, c) in cols.iter().enumerate() {
                            let (l, rr) = self.col_x(k);
                            let cell = gfx::rc(l + s(10), r.top, rr - s(8), r.bottom);
                            if *c == Col::Name {
                                let ir = gfx::rcw(l + ind + s(6), r.top, s(20), gfx::height(&r));
                                if icon.0 >= 0 {
                                    icons::draw_centered(dc, icon.0, &ir, icons::Size::Small);
                                } else {
                                    gfx::glyph(dc, self.fonts.icon, icon.1, &ir, t.accent);
                                }
                                let ih = s(16);
                                let top = r.top + (gfx::height(&r) - ih) / 2;
                                self.cloud_badge(dc, it, &gfx::rcw(ir.left, top, s(20), ih), t);
                                let nr = gfx::rc(ir.right + s(8), r.top, rr - s(8), r.bottom);
                                gfx::label_w(dc, &name, &nr, txt_col, nf);
                            } else if *c == Col::Info && it.kind == Kind::Drive && it.extra.as_ref().is_some_and(|e| e.total > 0) {
                                let e = it.extra.as_ref().unwrap();
                                let bar = gfx::rc(cell.left, r.top + s(8), cell.left + (gfx::width(&cell) / 2).min(s(120)), r.top + s(12));
                                gfx::progress_bar(dc, &bar, used_frac(e.free, e.total), t, if bar_danger(e.free, e.total) { t.danger } else { t.accent });
                                let tr = gfx::rc(bar.right + s(8), r.top, cell.right, r.bottom);
                                gfx::label(dc, &self.cell_text(it, *c), &tr, t.dim, self.fonts.small);
                            } else if *c == Col::Plugin {
                                if let Some(pc) = self.plugin_cells.get(&it.name_str()) {
                                    let col = match pc.tone.as_str() {
                                        "ok" => gfx::rgb(16, 137, 62),
                                        "warn" => t.warn,
                                        "error" => t.danger,
                                        "accent" => t.accent,
                                        "dim" => t.dim,
                                        _ => t.text,
                                    };
                                    let mut tx = cell.left;
                                    if let Some(gl) = pc.glyph {
                                        let gr = gfx::rcw(cell.left, r.top, s(18), gfx::height(&r));
                                        gfx::glyph(dc, self.fonts.icon_sm, gl, &gr, col);
                                        tx = gr.right + s(6);
                                    }
                                    gfx::text(dc, &pc.text, &gfx::rc(tx, cell.top, cell.right, cell.bottom), t.dim, self.fonts.ui, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
                                }
                            } else {
                                let txt = self.cell_text(it, *c);
                                let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | if matches!(*c, Col::Size | Col::Free) { DT_RIGHT } else { 0 } | if *c == Col::Info { DT_PATH_ELLIPSIS } else { 0 };
                                gfx::text(dc, &txt, &cell, t.dim, self.fonts.ui, flags);
                            }
                        }
                    }
                    View::Small | View::List => {
                        let ip = s(16);
                        let ir = gfx::rcw(r.left + ind + s(4), r.top + (gfx::height(&r) - ip) / 2, ip, ip);
                        self.draw_icon_px(dc, icon, &ir, ip, t);
                        self.cloud_badge(dc, it, &ir, t);
                        let nr = gfx::rc(ir.right + s(6), r.top, r.right - s(4), r.bottom);
                        gfx::label_w(dc, &name, &nr, txt_col, nf);
                    }
                    View::Tiles => self.draw_tile(dc, it, icon, &r, &name, nf, txt_col, thumbs_on, &loc, &mut wanted, t),
                    View::Content => self.draw_content(dc, it, icon, &r, &name, nf, txt_col, thumbs_on, &loc, &mut wanted, t),
                    View::Medium | View::Large | View::XLarge => {
                        let ir = gfx::rcw(r.left + (gfx::width(&r) - px) / 2, r.top + self.icon_top(), px, px);
                        // Thumbnails sit on the bottom of the image area, like Explorer.
                        self.draw_image(dc, it, icon, &ir, px, true, thumbs_on, &loc, &mut wanted, t);
                        let lr = gfx::rc(r.left + s(4), ir.bottom + s(6), r.right - s(4), r.bottom - s(2));
                        gfx::text_w(dc, &name, &lr, txt_col, nf, DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL);
                    }
                }
            }
            if thumbs_on {
                // Visible cells first, then the next page so scrolling finds them ready.
                for vi in last..(last + (last - first)).min(n) {
                    let it = &self.tab().items[self.tab().view[vi] as usize];
                    if let Some((k, p)) = self.thumb_key(it, &loc, px) {
                        if let thumbs::Look::Missing = thumbs::lookup(&k) {
                            wanted.push((k, p));
                        }
                    }
                }
            }
            if thumbs_on || !wanted.is_empty() {
                thumbs::want(self.hwnd, WM_THUMB, self.tab().id, wanted);
            } else {
                thumbs::cancel(self.hwnd);
            }
            // empty states
            let tab = self.tab();
            // in an Open / Save As dialog: the files its file type leaves out
            let left_out = self.pick.as_ref().filter(|_| tab.view.is_empty()).map_or(0, |p| {
                let m = p.matcher();
                tab.items.iter().filter(|i| attrs_shown(i.attrs, self.cfg.show_hidden, self.cfg.show_system) && !m.shows(i)).count()
            });
            let msg = if let Some(e) = &tab.error {
                Some((e.clone(), t.danger))
            } else if tab.view.is_empty() && !tab.loading && tab.groups.iter().all(|g| g.total == 0) {
                Some((
                    if !tab.filter.is_empty() || tab.loc.is_search() {
                        tr!("No items match your search.").to_string()
                    } else if tab.loc == Loc::Network {
                        tr!("No network places yet. Use \"…\" > Map network drive, Add a network location or Add an FTP server.").to_string()
                    } else if tab.loc == Loc::Recycle {
                        tr!("The Recycle Bin is empty.").to_string()
                    } else if tab.loc == Loc::Recent {
                        if self.cfg.recent_files || self.cfg.frequent_folders {
                            tr!("The files you open and the folders you use will be here.").to_string()
                        } else {
                            tr!("Recent files and frequent folders are off. Turn them on in \"…\" > Options.").to_string()
                        }
                    } else if let Some(p) = self.pick.as_ref().filter(|_| left_out > 0) {
                        p.nothing_shown(left_out)
                    } else {
                        tr!("This folder is empty.").to_string()
                    },
                    t.dim,
                ))
            } else if tab.view.is_empty() && tab.loading {
                Some((tr!("Loading…").to_string(), t.dim))
            } else {
                None
            };
            if let Some((m, c)) = msg {
                let mr = gfx::rc(self.r_rows.left + s(24), self.r_rows.top + s(40), self.r_rows.right - s(24), self.r_rows.top + s(140));
                gfx::text(dc, &m, &mr, c, self.fonts.ui, DT_CENTER | DT_WORDBREAK);
            }
            if let Mouse::Rubber { x0, y0, x1, y1, .. } = &self.mouse {
                let (hx, vy) = self.scroll_xy();
                let rr = gfx::rc((*x0).min(*x1) - hx, (*y0).min(*y1) - vy, (*x0).max(*x1) - hx, (*y0).max(*y1) - vy);
                gfx::alpha_fill(dc, &rr, t.accent, 50);
                gfx::frame(dc, &rr, t.accent);
            }
            if self.horizontal() {
                self.tab().scroll.draw_h(dc, &self.list_track(), t, self.dpi);
            } else {
                self.tab().scroll.draw(dc, &self.list_track(), t, self.dpi);
            }
            RestoreDC(dc, saved);
        }
    }

    // ------------------------------------------------------------------ details / preview pane
    fn pane_subject(&self) -> PaneSubject {
        let sel = self.tab().selected();
        match sel.len() {
            0 => PaneSubject::Folder,
            1 => PaneSubject::One(sel[0]),
            _ => PaneSubject::Many(sel),
        }
    }
    /// Pixel size of the pane's image (rounded so resizing reuses cached thumbnails).
    fn pane_image_px(&self) -> i32 {
        let r = self.r_pane;
        if self.cfg.preview_pane {
            let avail = (gfx::width(&r) - self.s(32)).min(gfx::height(&r) - self.s(110));
            (avail / 32 * 32).clamp(self.s(64), 1024)
        } else {
            let avail = (gfx::width(&r) - self.s(48)).min(self.s(200));
            (avail / 16 * 16).max(self.s(48))
        }
    }
    /// The pane's thumbnail request when it isn't cached yet.
    fn pane_thumb_req(&self) -> Option<(thumbs::Key, String)> {
        if !self.pane_on() {
            return None;
        }
        let PaneSubject::One(ii) = self.pane_subject() else { return None };
        let it = &self.tab().items[ii];
        let req = self.thumb_key(it, &self.tab().loc, self.pane_image_px())?;
        matches!(thumbs::lookup(&req.0), thumbs::Look::Missing).then_some(req)
    }
    /// Start fetching what the pane needs from the disk when the subject changed.
    fn pane_sync(&mut self) {
        let preview = self.cfg.preview_pane;
        let (key, job) = match self.pane_subject() {
            PaneSubject::One(ii) => {
                let it = &self.tab().items[ii];
                match it.path(&self.tab().loc) {
                    Some(p) => {
                        let root = it.kind == Kind::Drive;
                        let text = preview && it.kind == Kind::File && it.size > 0 && text_ext(&ext_of(&it.name_str()));
                        (format!("{p}|{preview}|{}|{}", it.mtime, it.size), Some((p, root, text)))
                    }
                    None => (format!("{}|{preview}", it.name_str()), None),
                }
            }
            _ => (String::new(), None),
        };
        if key == self.pane.key {
            return;
        }
        self.pane.gen += 1;
        self.pane.key = key;
        self.pane.props.clear();
        self.pane.text = None;
        self.pane.done = job.is_none();
        if let Some((p, root, text)) = job {
            let (gen, hwnd) = (self.pane.gen, self.hwnd);
            // Network folders and drives can be slow: never on the UI thread.
            std::thread::Builder::new()
                .name("pane-info".into())
                .spawn(move || {
                    let (props, text) = pane_fetch(&p, root, text);
                    post_box(hwnd, WM_PANEINFO, 0, PaneInfo { gen, props, text });
                })
                .ok();
        }
    }
    /// Height of wrapped text.
    fn text_height(&self, dc: HDC, s: &str, font: HFONT, width: i32, flags: u32) -> i32 {
        let ws = w(crate::i18n::drawn(s));
        let mut r = gfx::rc(0, 0, width.max(1), 0);
        unsafe {
            SelectObject(dc, font);
            DrawTextW(dc, ws.as_ptr(), ws.len() as i32, &mut r, flags | DT_CALCRECT | DT_NOPREFIX);
        }
        gfx::height(&r)
    }
    /// Label / value rows of the details pane. Returns the y below them.
    fn draw_props(&self, dc: HDC, x: i32, mut y: i32, right: i32, props: &[(String, String)], t: &Theme) -> i32 {
        let lw = ((right - x) * 2 / 5).min(self.s(130));
        for (k, v) in props {
            if v.is_empty() {
                continue;
            }
            let rh = self.s(22);
            gfx::label(dc, k, &gfx::rc(x, y, x + lw - self.s(6), y + rh), t.dim, self.fonts.small);
            gfx::text(dc, v, &gfx::rc(x + lw, y, right, y + rh), t.text, self.fonts.small, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_PATH_ELLIPSIS);
            y += rh;
        }
        y
    }
    /// Centred big image + title + subtitle. Returns the y below them.
    fn pane_header(&self, dc: HDC, inner: &RECT, img: Option<&dyn Fn(&RECT)>, px: i32, title: &str, sub: &str, t: &Theme) -> i32 {
        let s = |v| self.s(v);
        let mut y = inner.top;
        if let Some(f) = img {
            let ir = gfx::rcw(inner.left + (gfx::width(inner) - px) / 2, y, px, px);
            f(&ir);
            y = ir.bottom + s(14);
        }
        let w = gfx::width(inner);
        let fl = DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS;
        let th = self.text_height(dc, title, self.fonts.title, w, fl).min(s(60));
        gfx::text(dc, title, &gfx::rc(inner.left, y, inner.right, y + th), t.text, self.fonts.title, fl);
        y += th + s(4);
        if !sub.is_empty() {
            gfx::text(dc, sub, &gfx::rc(inner.left, y, inner.right, y + s(18)), t.dim, self.fonts.ui, DT_CENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
            y += s(18);
        }
        y + s(16)
    }
    fn draw_pane(&mut self, dc: HDC, t: &Theme) {
        self.pane_sync();
        if self.mono == 0 {
            self.mono = gfx::mkfont(self.s(12), 400, "Consolas");
        }
        let r = self.r_pane;
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        let saved = unsafe { SaveDC(dc) };
        unsafe { IntersectClipRect(dc, r.left - 1, r.top, r.right, r.bottom) };
        gfx::fill(dc, &r, t.bg);
        gfx::vline(dc, r.left - 1, r.top, r.bottom, t.border);
        let inner = gfx::rc(r.left + s(20), r.top + s(20), r.right - s(20), r.bottom - s(12));
        let loc = self.tab().loc.clone();
        let preview = self.cfg.preview_pane;
        match self.pane_subject() {
            PaneSubject::One(ii) => {
                let icon = self.item_icon(ii);
                let it = self.tab().items[ii].clone();
                let px = self.pane_image_px();
                let thumb = self.thumb_key(&it, &loc, px).and_then(|(k, _)| match thumbs::lookup(&k) {
                    thumbs::Look::Ready(th) => Some(th),
                    _ => None,
                });
                let name = String::from_utf16_lossy(&self.display_name(&it));
                if self.preview_covers() {
                    // another program draws it, in a window on top of this once it is ready
                    gfx::text(dc, tr!("Loading preview…"), &inner, t.dim, self.fonts.ui, DT_CENTER | DT_SINGLELINE);
                } else if preview && it.kind == Kind::File && thumb.is_none() && (self.pane.text.is_some() || !self.pane.done) && text_ext(&ext_of(&it.name_str())) && it.size > 0 {
                    // Text preview.
                    match &self.pane.text {
                        Some(txt) => {
                            let box_r = gfx::rc(r.left + s(12), r.top + s(12), r.right - s(12), r.bottom - s(8));
                            gfx::round_fill(dc, &box_r, s(6), t.surface);
                            let tr = gfx::inflate(&box_r, -s(10), -s(8));
                            gfx::text(dc, txt, &tr, t.text, self.mono, DT_WORDBREAK | DT_EDITCONTROL);
                        }
                        None => gfx::text(dc, tr!("Loading preview…"), &inner, t.dim, self.fonts.ui, DT_CENTER | DT_SINGLELINE),
                    }
                } else if preview && it.kind == Kind::File {
                    let ip = if thumb.is_some() { px } else { px.min(s(128)) };
                    let draw_img = |ir: &RECT| match &thumb {
                        Some(th) => thumbs::draw_in(dc, th, ir, false),
                        None => self.draw_icon_px(dc, icon, ir, ip, t),
                    };
                    let sub = if thumb.is_some() { String::new() } else { tr!("No preview available.").to_string() };
                    let top = if thumb.is_some() { inner.top } else { inner.top + (gfx::height(&inner) - ip - s(80)).max(0) / 2 };
                    let at = gfx::rc(inner.left, top, inner.right, inner.bottom);
                    self.pane_header(dc, &at, Some(&draw_img), ip, &name, &sub, t);
                } else if preview {
                    gfx::text(dc, tr!("Select a file to preview."), &gfx::rc(inner.left, inner.top + s(60), inner.right, inner.bottom), t.dim, self.fonts.ui, DT_CENTER | DT_WORDBREAK);
                } else {
                    let ip = if thumb.is_some() { px } else { px.min(s(128)) };
                    let draw_img = |ir: &RECT| match &thumb {
                        Some(th) => thumbs::draw_in(dc, th, ir, false),
                        None => self.draw_icon_px(dc, icon, ir, ip, t),
                    };
                    let y = self.pane_header(dc, &inner, Some(&draw_img), ip, &name, &type_name(&it), t);
                    let mut props: Vec<(String, String)> = vec![];
                    let mut y = y;
                    match it.kind {
                        Kind::Drive => {
                            if let Some(e) = it.extra.as_ref().filter(|e| e.total > 0) {
                                let bar = gfx::rcw(inner.left, y, gfx::width(&inner), s(14));
                                self.draw_capacity(dc, &bar, e.free, e.total, t);
                                gfx::text(dc, &tf!("{0} free of {1}", fmt_size(e.free), fmt_size(e.total)), &gfx::rc(inner.left, bar.bottom + s(4), inner.right, bar.bottom + s(22)), t.dim, self.fonts.small, DT_SINGLELINE | DT_VCENTER);
                                y = bar.bottom + s(34);
                                props.push((tr!("Used space").into(), fmt_size(e.total - e.free.min(e.total))));
                                props.push((tr!("Free space").into(), fmt_size(e.free)));
                                props.push((tr!("Total size").into(), fmt_size(e.total)));
                            } else if it.extra.as_ref().is_some_and(|e| e.space_pending) {
                                props.push((tr!("Free space").into(), "…".into()));
                            }
                            if let Some(Loc::Local(p)) = it.target(&loc) {
                                props.push((tr!("Location").into(), p));
                            }
                        }
                        Kind::File => {
                            props.push((tr!("Size").into(), tf!("{0} ({1} bytes)", fmt_size(it.size), fmt_count(it.size))));
                            props.push((tr!("Date modified").into(), fmt_time(it.mtime)));
                        }
                        Kind::NetLoc | Kind::FtpServer | Kind::Share => props.push((tr!("Address").into(), it.info().to_string())),
                        _ => {
                            if it.mtime > 0 {
                                props.push((tr!("Date modified").into(), fmt_time(it.mtime)));
                            }
                        }
                    }
                    props.extend(self.pane.props.iter().cloned());
                    if matches!(it.kind, Kind::File | Kind::Dir) && it.attrs != 0 {
                        let a: String = [(FILE_ATTRIBUTE_READONLY, 'R'), (FILE_ATTRIBUTE_HIDDEN, 'H'), (FILE_ATTRIBUTE_SYSTEM, 'S'), (FILE_ATTRIBUTE_ARCHIVE, 'A')]
                            .iter()
                            .filter(|(f, _)| it.attrs & f != 0)
                            .map(|(_, c)| *c)
                            .collect();
                        props.push((tr!("Attributes").into(), a));
                    }
                    if matches!(it.kind, Kind::File | Kind::Dir) {
                        if let Some(par) = it.path(&loc).and_then(|p| parent_path(&p)) {
                            props.push((tr!("Location").into(), par));
                        }
                    }
                    self.draw_props(dc, inner.left, y, inner.right, &props, t);
                }
            }
            PaneSubject::Many(sel) => {
                let size: u64 = sel.iter().map(|&i| &self.tab().items[i]).filter(|i| i.kind == Kind::File).map(|i| i.size).sum();
                let title = tf!("{0} items selected", fmt_count(sel.len() as u64));
                let font = self.glyph_font(s(96));
                let draw_img = |ir: &RECT| gfx::glyph(dc, font, g::COPY, ir, t.accent);
                let sub = if size > 0 { tf!("Total size: {0}", fmt_size(size)) } else { String::new() };
                if preview {
                    gfx::text(dc, &title, &gfx::rc(inner.left, inner.top + s(60), inner.right, inner.bottom), t.dim, self.fonts.ui, DT_CENTER | DT_WORDBREAK);
                } else {
                    self.pane_header(dc, &inner, Some(&draw_img), s(96), &title, &sub, t);
                }
            }
            PaneSubject::Folder => {
                if preview {
                    gfx::text(dc, tr!("Select a file to preview."), &gfx::rc(inner.left, inner.top + s(60), inner.right, inner.bottom), t.dim, self.fonts.ui, DT_CENTER | DT_WORDBREAK);
                } else {
                    let glyph = match loc {
                        Loc::ThisPc => g::PC,
                        Loc::Network | Loc::Server(_) => g::NETWORK,
                        Loc::Recycle => g::RECYCLE,
                        Loc::Ftp(..) => g::GLOBE,
                        Loc::Search(..) => g::SEARCH,
                        Loc::Recent => sidebar::RECENT_GLYPH,
                        Loc::Library(_) => sidebar::LIBRARY_GLYPH,
                        _ => '\0',
                    };
                    let icon = if glyph == '\0' { folder_icon(&loc) } else { self.side_data.icons.get(&loc.key()).copied().unwrap_or(-1) };
                    let ip = s(96);
                    let draw_img = |ir: &RECT| self.draw_icon_px(dc, (icon, glyph), ir, ip, t);
                    let tab = self.tab();
                    let sub = tf!("{0} items", fmt_count(tab.view.len() as u64));
                    let y = self.pane_header(dc, &inner, Some(&draw_img), ip, &loc.title(), &sub, t);
                    if let Some((free, total)) = tab.free {
                        let bar = gfx::rcw(inner.left, y, gfx::width(&inner), s(14));
                        self.draw_capacity(dc, &bar, free, total, t);
                        gfx::text(dc, &tf!("{0} free of {1}", fmt_size(free), fmt_size(total)), &gfx::rc(inner.left, bar.bottom + s(4), inner.right, bar.bottom + s(22)), t.dim, self.fonts.small, DT_SINGLELINE | DT_VCENTER);
                    }
                }
            }
        }
        unsafe { RestoreDC(dc, saved) };
    }
    fn drop_hint_row(&self) -> Option<usize> {
        if let Mouse::InternalDrag { .. } = self.mouse {
            let p = cursor_pos();
            let mut cp = p;
            unsafe { ScreenToClient(self.hwnd, &mut cp) };
            if let Some(vi) = self.row_at(cp.x, cp.y) {
                let it = &self.tab().items[self.tab().view[vi] as usize];
                if it.is_container() {
                    return Some(vi);
                }
            }
        }
        None
    }

    // ------------------------------------------------------------------ input
    fn on_lbutton_down(&mut self, x: i32, y: i32, wp: WPARAM, dbl: bool) {
        let ctrl = wp & MK_CONTROL != 0;
        let shift = wp & MK_SHIFT != 0;
        self.stop_hover();
        if self.rename.is_some() {
            self.end_rename(true);
        }
        let h = self.hit_test(x, y);
        if !matches!(h, Hit::Addr | Hit::Crumb(_)) && self.addr_editing {
            self.addr_editing = false;
            unsafe { ShowWindow(self.addr, SW_HIDE) };
        }
        if !matches!(h, Hit::Search) {
            unsafe { SetFocus(self.hwnd) };
        }
        match h {
            Hit::Pick(i) => self.pick_click(i),
            Hit::StatusView(v) => self.set_view(v),
            Hit::Tab(i) => self.switch_tab(i),
            Hit::TabClose(i) => self.close_tab(i),
            Hit::NewTab => self.new_tab(start_loc()),
            Hit::TabStrip if dbl => self.new_tab(start_loc()),
            Hit::Btn(c) => {
                let r = self.btns.iter().find(|(_, x)| *x == c).map(|(r, _)| *r).unwrap_or_default();
                self.command(c, r);
            }
            Hit::Crumb(i) => {
                if let Some((_, l)) = self.crumb_rects.get(i).cloned() {
                    if ctrl {
                        self.new_tab(l);
                    } else {
                        self.navigate(l, true);
                    }
                }
            }
            Hit::Addr => {
                self.addr_editing = true;
                set_text(self.addr, &self.tab().loc.display());
                unsafe {
                    ShowWindow(self.addr, SW_SHOW);
                    SetFocus(self.addr);
                    SendMessageW(self.addr, EM_SETSEL, 0, -1);
                }
            }
            Hit::Search => unsafe {
                SetFocus(self.search);
            },
            Hit::Split => {
                self.mouse = Mouse::Split { x0: x, w0: self.r_side.right };
                unsafe { SetCapture(self.hwnd) };
            }
            Hit::PaneSplit => {
                self.mouse = Mouse::PaneSplit { x0: x, w0: gfx::width(&self.r_pane) };
                unsafe { SetCapture(self.hwnd) };
            }
            Hit::Group(gi) => {
                if let Some(key) = self.tab().groups.get(gi).map(|g| g.key) {
                    config::update(|c| {
                        let mut keys: Vec<String> = c.collapsed_groups.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
                        if let Some(p) = keys.iter().position(|k| k == key) {
                            keys.remove(p);
                        } else {
                            keys.push(key.to_string());
                        }
                        c.collapsed_groups = keys.join(",");
                    });
                }
            }
            Hit::SideScroll => {
                let tr = self.side_track();
                if self.side_scroll.press(x, y, &tr) {
                    self.mouse = Mouse::SideScroll;
                    unsafe { SetCapture(self.hwnd) };
                }
            }
            Hit::Side(i) => {
                let (cx0, cx1) = sidebar::chevron_x(&self.side[i], self.r_side.left, self.dpi);
                if self.side[i].expandable && x >= cx0 - self.s(4) && x < cx1 + self.s(2) {
                    self.toggle_side_node(i);
                } else if self.side[i].header {
                    let si = self.side[i].section;
                    if self.cfg.sections.get(si).is_none() {
                        self.toggle_part(si);
                    } else {
                        config::update(|c| c.sections[si].collapsed = !c.sections[si].collapsed);
                    }
                } else {
                    self.mouse = Mouse::SidePress { x, y, idx: i };
                    unsafe { SetCapture(self.hwnd) };
                }
            }
            Hit::HeaderEdge(i) => {
                self.mouse = Mouse::ColResize { col: i, x0: x, w0: self.cfg.col_widths[i] };
                unsafe { SetCapture(self.hwnd) };
            }
            Hit::Header(i) => self.set_sort(i as u8),
            Hit::ListScroll => {
                let tr = self.list_track();
                let h = self.horizontal();
                let sc = &mut self.tabs[self.cur].scroll;
                if if h { sc.press_h(x, y, &tr) } else { sc.press(x, y, &tr) } {
                    self.mouse = Mouse::ListScroll;
                    unsafe { SetCapture(self.hwnd) };
                }
            }
            Hit::Row(vi) => {
                let ii = self.tab().view[vi] as usize;
                // Item check box: toggles the item without touching the rest.
                if let Some(cb) = self.cb_rect(&self.item_rect(vi)) {
                    if gfx::hit(&gfx::inflate(&cb, self.s(2), self.s(2)), x, y) {
                        let t = self.tabm();
                        t.sel[ii] = !t.sel[ii];
                        t.focus = Some(vi);
                        t.anchor = Some(vi);
                        invalidate(self.hwnd);
                        return;
                    }
                }
                if dbl && self.single() && !ctrl && !shift {
                    // the first click opened it already
                    return;
                }
                if dbl && !self.single() {
                    self.select_only(vi);
                    self.open_selected(false);
                    return;
                }
                let was = self.tab().sel[ii];
                if ctrl && !shift {
                    let t = self.tabm();
                    t.sel[ii] = !was;
                    t.focus = Some(vi);
                    t.anchor = Some(vi);
                } else if shift {
                    self.move_focus(vi as isize, true, ctrl);
                } else if !was {
                    self.select_only(vi);
                }
                self.mouse = Mouse::ListPress { x, y, row: vi, deselect: was && !ctrl && !shift, open: self.single() && !ctrl && !shift };
                unsafe { SetCapture(self.hwnd) };
            }
            Hit::ListEmpty => {
                if !ctrl && !shift {
                    self.tabm().clear_sel();
                }
                let base = self.tab().sel.clone();
                let (hx, vy) = self.scroll_xy();
                self.mouse = Mouse::Rubber { x0: x + hx, y0: y + vy, x1: x + hx, y1: y + vy, base };
                unsafe { SetCapture(self.hwnd) };
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }

    fn update_rubber(&mut self) {
        let Mouse::Rubber { x0, y0, x1, y1, base } = &self.mouse else { return };
        let (l, r) = ((*x0).min(*x1), (*x0).max(*x1));
        let (tp, bt) = ((*y0).min(*y1), (*y0).max(*y1));
        let base = base.clone();
        let (hx, vy) = self.scroll_xy();
        let n = self.tab().view.len();
        let mut sel = base;
        sel.resize(self.tab().items.len(), false);
        let band = gfx::rc(l - hx, tp - vy, r - hx, bt - vy);
        let geo = self.geo();
        let details = self.view() == View::Details;
        for vi in 0..n {
            let ir = self.rect_with(&geo, vi);
            let ir = if details {
                let (_, r0) = self.col_x(0);
                gfx::rc(ir.left, ir.top, r0, ir.bottom)
            } else {
                ir
            };
            if gfx::intersects(&ir, &band) {
                let ii = self.tab().view[vi] as usize;
                sel[ii] = true;
            }
        }
        self.tabm().sel = sel;
    }

    fn on_mouse_move(&mut self, x: i32, y: i32) {
        track_leave(self.hwnd);
        match &mut self.mouse {
            Mouse::ColResize { col, x0, w0 } => {
                let nw = (*w0 + (x - *x0) * 96 / self.dpi as i32).max(60);
                let c = *col;
                self.cfg.col_widths[c] = nw;
                invalidate(self.hwnd);
                return;
            }
            Mouse::Split { x0, w0 } => {
                let nw = (*w0 + x - *x0) * 96 / self.dpi as i32;
                self.cfg.sidebar_width = nw.clamp(140, 600);
                self.layout();
                invalidate(self.hwnd);
                return;
            }
            Mouse::PaneSplit { x0, w0 } => {
                let nw = (*w0 - (x - *x0)) * 96 / self.dpi as i32;
                self.cfg.pane_width = nw.clamp(160, 900);
                self.layout();
                invalidate(self.hwnd);
                return;
            }
            Mouse::ListScroll => {
                let tr = self.list_track();
                if self.horizontal() {
                    self.tabm().scroll.drag_to_h(x, &tr);
                } else {
                    self.tabm().scroll.drag_to(y, &tr);
                }
                invalidate(self.hwnd);
                return;
            }
            Mouse::SideScroll => {
                let tr = self.side_track();
                self.side_scroll.drag_to(y, &tr);
                invalidate(self.hwnd);
                return;
            }
            Mouse::ListPress { x: px, y: py, .. } => {
                let (dx, dy) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
                if (x - *px).abs() > dx || (y - *py).abs() > dy {
                    self.start_drag();
                }
                return;
            }
            Mouse::Rubber { .. } => {
                let (hx, vy) = self.scroll_xy();
                if let Mouse::Rubber { x1, y1, .. } = &mut self.mouse {
                    *x1 = x + hx;
                    *y1 = y + vy;
                }
                // Auto scroll near the edges.
                let step = sc(20, self.dpi);
                let (lo, hi, p) = if self.horizontal() { (self.r_rows.left, self.r_rows.right, x) } else { (self.r_rows.top, self.r_rows.bottom, y) };
                if p < lo {
                    self.tabs[self.cur].scroll.by(-step);
                } else if p > hi {
                    self.tabs[self.cur].scroll.by(step);
                }
                self.update_rubber();
                invalidate(self.hwnd);
                return;
            }
            Mouse::SidePress { x: px, y: py, idx } => {
                let idx = *idx;
                if (y - *py).abs() > sc(6, self.dpi) || (x - *px).abs() > sc(6, self.dpi) {
                    if self.side[idx].custom.is_some() {
                        self.mouse = Mouse::SideDrag { idx, over: None };
                    }
                }
                return;
            }
            Mouse::SideDrag { over, .. } => {
                let yy = y - self.r_side.top + self.side_scroll.pos;
                *over = sidebar::hit(&self.side, yy, self.dpi);
                invalidate(self.hwnd);
                return;
            }
            Mouse::InternalDrag { .. } => {
                unsafe { SetCursor(LoadCursorW(0, IDC_HAND)) };
                invalidate(self.hwnd);
                return;
            }
            Mouse::Idle => {}
        }
        let h = self.hit_test(x, y);
        if h != self.hover {
            self.hover = h;
            self.hover_changed();
            // tooltips for truncated sidebar labels and nav buttons
            match h {
                Hit::Btn(c) => {
                    let tip = match c {
                        Cmd::Back => tr!("Back (Alt+Left)"),
                        Cmd::Forward => tr!("Forward (Alt+Right)"),
                        Cmd::Up => tr!("Up (Alt+Up)"),
                        Cmd::Refresh => tr!("Refresh (F5)"),
                        Cmd::Cut => tr!("Cut (Ctrl+X)"),
                        Cmd::Copy => tr!("Copy (Ctrl+C)"),
                        Cmd::Paste => tr!("Paste (Ctrl+V)"),
                        Cmd::Rename => tr!("Rename (F2)"),
                        Cmd::Delete => tr!("Delete (Del) - Shift+Del deletes permanently"),
                        Cmd::Hidden => tr!("Show hidden items (Ctrl+H)"),
                        Cmd::More => tr!("More options"),
                        _ => "",
                    };
                    let r = self.btns.iter().find(|(_, x)| *x == c).map(|(r, _)| *r).unwrap_or_default();
                    let mut p = POINT { x: (r.left + r.right) / 2, y: r.bottom };
                    unsafe { ClientToScreen(self.hwnd, &mut p) };
                    crate::tooltip::show(tip, p.x, p.y - self.s(10), false);
                }
                Hit::StatusView(v) => {
                    let r = self.status_views().into_iter().find(|(_, x)| *x == v).map(|(r, _)| r).unwrap_or_default();
                    let mut p = POINT { x: (r.left + r.right) / 2, y: r.top };
                    unsafe { ClientToScreen(self.hwnd, &mut p) };
                    crate::tooltip::show(if v == View::Details { tr!("Details") } else { tr!("Large thumbnails") }, p.x, p.y, true);
                }
                Hit::Side(i) if !self.side[i].header => {
                    let e = &self.side[i];
                    let tip = e.target.as_ref().map(|t| t.display()).unwrap_or_default();
                    let mut p = POINT { x: self.r_side.right, y: 0 };
                    unsafe { ClientToScreen(self.hwnd, &mut p) };
                    let _ = tip;
                    crate::tooltip::hide();
                }
                _ => crate::tooltip::hide(),
            }
            invalidate(self.hwnd);
        }
    }

    fn on_lbutton_up(&mut self, x: i32, y: i32) {
        let m = std::mem::replace(&mut self.mouse, Mouse::Idle);
        unsafe { ReleaseCapture() };
        match m {
            Mouse::ListPress { row, deselect, open, .. } => {
                if deselect {
                    self.select_only(row);
                }
                if open && self.tab().focus == Some(row) && self.hit_test(x, y) == Hit::Row(row) {
                    self.open_selected(false);
                }
            }
            Mouse::ColResize { .. } => {
                let w = self.cfg.col_widths.clone();
                config::update(|c| c.col_widths = w);
            }
            Mouse::Split { .. } => {
                let w = self.cfg.sidebar_width;
                config::update(|c| c.sidebar_width = w);
            }
            Mouse::PaneSplit { .. } => {
                let w = self.cfg.pane_width;
                config::update(|c| c.pane_width = w);
            }
            Mouse::ListScroll => {
                self.tabm().scroll.release();
            }
            Mouse::SideScroll => {
                self.side_scroll.release();
            }
            Mouse::SidePress { idx, .. } => {
                if let Some(t) = self.side.get(idx).and_then(|e| e.target.clone()) {
                    if key_down(VK_CONTROL) {
                        self.new_tab(t);
                    } else {
                        self.navigate(t, true);
                    }
                }
            }
            Mouse::SideDrag { idx, over } => {
                if let Some(o) = over {
                    let from = self.side[idx].clone();
                    let to = self.side[o].clone();
                    if let (Some(fi), true) = (from.custom, self.cfg.sections.get(to.section).is_some_and(|s| s.kind == SectionKind::Custom)) {
                        let (fs, ts) = (from.section, to.section);
                        let ti = if to.header { 0 } else { to.custom.unwrap_or(0) };
                        config::update(|c| {
                            if fi < c.sections[fs].items.len() {
                                let it = c.sections[fs].items.remove(fi);
                                let ti = ti.min(c.sections[ts].items.len());
                                c.sections[ts].items.insert(ti, it);
                            }
                        });
                    }
                }
            }
            Mouse::InternalDrag { eps } => {
                let mut p = POINT { x, y };
                unsafe { ClientToScreen(self.hwnd, &mut p) };
                let target = unsafe { GetAncestor(WindowFromPoint(p), GA_ROOT) };
                if target != 0 && class_name(target) == CLASS {
                    post_box(target, WM_INTERNAL_DROP, 0, (eps, p));
                } else if target != 0 {
                    // Dropped on something else: download to Downloads as a fallback.
                    if let Some(d) = known_folder(&folders::DOWNLOADS) {
                        if class_name(target) == "Progman" {
                            if let Some(desk) = known_folder(&folders::DESKTOP) {
                                transfer::start(Op::Copy, eps, Some(Ep::Local(desk)), Policy::Ask);
                            }
                        } else {
                            let _ = d;
                        }
                    }
                }
            }
            _ => {}
        }
        invalidate(self.hwnd);
    }

    fn on_key(&mut self, vk: u32) -> bool {
        let ctrl = key_down(VK_CONTROL);
        let shift = key_down(VK_SHIFT);
        let alt = key_down(VK_MENU);
        if ctrl && !alt && vk == b'Z' as u32 { crate::undo::run(self.hwnd, !shift); return true; }
        if ctrl && !alt && vk == b'Y' as u32 { crate::undo::run(self.hwnd, false); return true; }
        let focus = self.tab().focus.map(|f| f as isize).unwrap_or(-1);
        let geo = self.geo();
        // Up/down and left/right steps, and a page, in view entries.
        let (vstep, hstep, page) = match geo.flow {
            Flow::Rows => (1, 0, (gfx::height(&self.r_rows) / geo.ch.max(1)) as isize),
            Flow::Grid => (geo.cols as isize, 1, (gfx::height(&self.r_rows) / geo.ch.max(1)) as isize * geo.cols as isize),
            Flow::Columns => (1, geo.rows as isize, (gfx::width(&self.r_rows) / geo.cw.max(1)).max(1) as isize * geo.rows as isize),
        };
        let per_row = vstep;
        if vk == VK_ESCAPE && self.pick.is_some() {
            self.pick_cancel();
            return true;
        }
        if ctrl && shift && vk < 0x80 && (b'1'..=b'8').contains(&(vk as u8)) {
            self.set_view(View::ORDER[(vk as u8 - b'1') as usize]);
            return true;
        }
        match vk {
            VK_LEFT if alt => self.go_back(),
            VK_RIGHT if alt => self.go_forward(),
            VK_UP if alt => self.go_up(),
            VK_BROWSER_BACK => self.go_back(),
            VK_BROWSER_FORWARD => self.go_forward(),
            VK_BACK => self.go_up(),
            VK_DOWN => self.move_focus(focus + per_row, shift, ctrl),
            VK_UP => self.move_focus((focus - per_row).max(0), shift, ctrl),
            VK_RIGHT if hstep > 0 => self.move_focus(focus + hstep, shift, ctrl),
            VK_LEFT if hstep > 0 => self.move_focus((focus - hstep).max(0), shift, ctrl),
            VK_NEXT => self.move_focus(focus + page.max(1), shift, ctrl),
            VK_PRIOR => self.move_focus((focus - page.max(1)).max(0), shift, ctrl),
            VK_HOME => self.move_focus(0, shift, ctrl),
            VK_END => self.move_focus(self.tab().view.len() as isize - 1, shift, ctrl),
            VK_SPACE if ctrl => {
                if let Some(f) = self.tab().focus {
                    let ii = self.tab().view[f] as usize;
                    let t = self.tabm();
                    t.sel[ii] = !t.sel[ii];
                }
            }
            VK_RETURN if alt => {
                if let Some(p) = self.selected_paths().first() {
                    fileops::properties(self.hwnd, p);
                } else if let Some(p) = self.tab().loc.local() {
                    fileops::properties(self.hwnd, p);
                }
            }
            VK_RETURN => self.open_selected(ctrl),
            VK_DELETE => self.delete_sel(shift),
            VK_F2 => self.begin_rename(),
            VK_F5 => {
                let c = self.cur;
                self.refresh(c);
            }
            VK_F3 => unsafe {
                SetFocus(self.search);
                SendMessageW(self.search, EM_SETSEL, 0, -1);
            },
            VK_F4 | VK_F6 => self.on_lbutton_down((self.r_addr.right - 4).max(0), self.r_addr.top + 4, 0, false),
            VK_ESCAPE => {
                if self.tab().loading {
                    self.tab().cancel.store(true, Ordering::Relaxed);
                    self.tabm().loading = false;
                } else {
                    self.tabm().clear_sel();
                }
            }
            VK_TAB if ctrl => {
                let n = self.tabs.len();
                let i = if shift { (self.cur + n - 1) % n } else { (self.cur + 1) % n };
                self.switch_tab(i);
            }
            VK_APPS => {
                let r = self.tab().focus.map(|f| self.item_rect(f)).unwrap_or(self.r_rows);
                let mut p = POINT { x: r.left + self.s(40), y: r.bottom };
                unsafe { ClientToScreen(self.hwnd, &mut p) };
                if self.tab().selected().is_empty() {
                    self.background_menu(p.x, p.y);
                } else {
                    self.item_menu(p.x, p.y);
                }
            }
            _ if ctrl => match vk as u8 {
                b'A' => self.select_all(),
                b'C' if shift => {
                    let s: Vec<String> = self.selected_paths().iter().map(|p| format!("\"{p}\"")).collect();
                    fileops::set_clipboard_text(self.hwnd, &s.join("\r\n"));
                }
                b'C' => self.copy_sel(false),
                b'X' => self.copy_sel(true),
                b'V' => self.paste(None),
                b'N' if shift => self.new_folder(),
                b'N' => open_window(self.tab().loc.clone(), None),
                b'T' => {
                    let l = self.tab().loc.clone();
                    self.new_tab(l);
                }
                b'W' => {
                    let c = self.cur;
                    self.close_tab(c);
                }
                b'L' | b'D' => self.on_lbutton_down(self.r_addr.right - 4, self.r_addr.top + 4, 0, false),
                b'E' | b'F' => unsafe {
                    SetFocus(self.search);
                    SendMessageW(self.search, EM_SETSEL, 0, -1);
                },
                b'H' => {
                    let v = !self.cfg.show_hidden;
                    config::update(|c| c.show_hidden = v);
                }
                b'R' => {
                    let c = self.cur;
                    self.refresh(c);
                }
                b'1' => self.set_view(View::Details),
                b'2' => self.set_view(View::Large),
                _ => return false,
            },
            _ if alt && vk == b'D' as u32 => self.on_lbutton_down(self.r_addr.right - 4, self.r_addr.top + 4, 0, false),
            _ => return false,
        }
        invalidate(self.hwnd);
        true
    }
    /// Test hook (BS_TEST_MENU=view|show|bg): open a menu for a screenshot and
    /// close it again after a few seconds. No input is synthesized.
    fn run_test_hook(&mut self) {
        let Some(which) = self.test_menu.take() else { return };
        unsafe { SetTimer(self.hwnd, T_TEST_ENDMENU, 4000, std::ptr::null()) };
        match which.as_str() {
            "show" => {
                let (m, bmps) = build_view_menu(&self.cfg, self.view());
                let show = unsafe { GetSubMenu(m.0, GetMenuItemCount(m.0) - 1) };
                let r = self.btns.iter().find(|(_, c)| *c == Cmd::View).map(|(r, _)| *r).unwrap_or_default();
                let mut p = POINT { x: r.left, y: r.bottom };
                unsafe {
                    ClientToScreen(self.hwnd, &mut p);
                    SetForegroundWindow(self.hwnd);
                    TrackPopupMenuEx(show, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, self.hwnd, std::ptr::null());
                }
                drop(m);
                free_bitmaps(bmps);
            }
            "bg" => {
                let mut p = POINT { x: self.r_rows.left + self.s(300), y: self.r_rows.top + self.s(200) };
                unsafe { ClientToScreen(self.hwnd, &mut p) };
                self.background_menu(p.x, p.y);
            }
            _ => {
                let r = self.btns.iter().find(|(_, c)| *c == Cmd::View).map(|(r, _)| *r).unwrap_or_default();
                self.command(Cmd::View, r);
            }
        }
    }
    fn on_char(&mut self, ch: u16) {
        if ch < 32 || key_down(VK_CONTROL) {
            return;
        }
        if self.cfg.type_to_search && self.pick.is_none() && ch != 32 {
            unsafe {
                if GetFocus() != self.search {
                    SetFocus(self.search);
                    SendMessageW(self.search, EM_SETSEL, 0, -1);
                }
                SendMessageW(self.search, WM_CHAR, ch as usize, 1);
            }
            return;
        }
        let now = Instant::now();
        if now.duration_since(self.typeahead_at).as_millis() > 900 {
            self.typeahead.clear();
        }
        self.typeahead_at = now;
        if let Some(c) = char::from_u32(ch as u32) {
            self.typeahead.extend(c.to_lowercase());
        }
        let prefix = self.typeahead.clone();
        let t = self.tab();
        let start = t.focus.map(|f| if prefix.chars().count() == 1 { f + 1 } else { f }).unwrap_or(0);
        let n = t.view.len();
        for k in 0..n {
            let vi = (start + k) % n;
            if t.items[t.view[vi] as usize].name_str().to_lowercase().starts_with(&prefix) {
                self.select_only(vi);
                self.ensure_visible(vi);
                invalidate(self.hwnd);
                break;
            }
        }
    }
}

fn blend_dim(t: &Theme) -> u32 {
    gfx::blend(t.dim, t.surface, 0.5)
}

impl Wnd for Explorer {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if self.pick.is_none() {
            return self.handle_msg(hwnd, msg, wp, lp);
        }
        let r = match self.pick_message(msg, wp, lp) {
            Some(r) => Some(r),
            None => self.handle_msg(hwnd, msg, wp, lp),
        };
        // the window (and self) may be gone after these
        if !matches!(msg, WM_CLOSE | WM_DESTROY | WM_NCDESTROY) {
            self.pick_sync();
        }
        r
    }
}

impl Explorer {
    fn handle_msg(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CREATE => {
                EJECT_WINDOWS.lock().unwrap().push(hwnd);
                crate::eject::refresh(hwnd);
                self.create(hwnd);
                Some(0)
            }
            // ---- modern title bar (see titlebar.rs)
            titlebar::WM_NCCALCSIZE if self.cfg.modern_titlebar => Some(unsafe { titlebar::calc_size(hwnd, wp, lp) }),
            WM_NCHITTEST if self.cfg.modern_titlebar => Some(self.nc_hit_test(hwnd, lp)),
            titlebar::WM_NCMOUSEMOVE if self.cfg.modern_titlebar => {
                let b = Btn::from_ht(wp);
                Caption::track(hwnd);
                if b != self.cap.hover {
                    self.cap.hover = b;
                    self.invalidate_caption();
                }
                if b != Btn::None {
                    Some(0)
                } else {
                    None
                }
            }
            titlebar::WM_NCMOUSELEAVE => {
                if self.cap.hover != Btn::None || self.cap.press != Btn::None {
                    self.cap.hover = Btn::None;
                    self.cap.press = Btn::None;
                    self.invalidate_caption();
                }
                Some(0)
            }
            titlebar::WM_NCLBUTTONDOWN | titlebar::WM_NCLBUTTONDBLCLK if self.cfg.modern_titlebar && Btn::from_ht(wp) != Btn::None => {
                // Handled here: DefWindowProc would draw classic buttons.
                self.cap.press = Btn::from_ht(wp);
                self.cap.hover = self.cap.press;
                self.invalidate_caption();
                Some(0)
            }
            titlebar::WM_NCLBUTTONUP if self.cfg.modern_titlebar => {
                let b = Btn::from_ht(wp);
                let pressed = std::mem::replace(&mut self.cap.press, Btn::None);
                self.invalidate_caption();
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
                if self.cfg.modern_titlebar {
                    self.invalidate_caption();
                    // lParam -1: don't let DefWindowProc repaint a caption we don't have.
                    return Some(unsafe { DefWindowProcW(hwnd, msg, wp, -1) });
                }
                None
            }
            WM_SIZE => {
                self.layout();
                invalidate(hwnd);
                Some(0)
            }
            WM_GETMINMAXINFO => {
                let mm = unsafe { &mut *(lp as *mut MINMAXINFO) };
                mm.ptMinTrackSize = POINT { x: self.s(560), y: self.s(360) };
                Some(0)
            }
            WM_PAINT => {
                self.on_paint();
                Some(0)
            }
            WM_ERASEBKGND => Some(1),
            WM_LBUTTONDOWN => {
                self.on_lbutton_down(x_of(lp), y_of(lp), wp, false);
                Some(0)
            }
            WM_LBUTTONDBLCLK => {
                self.on_lbutton_down(x_of(lp), y_of(lp), wp, true);
                Some(0)
            }
            WM_LBUTTONUP => {
                self.on_lbutton_up(x_of(lp), y_of(lp));
                Some(0)
            }
            WM_MOUSEMOVE => {
                self.on_mouse_move(x_of(lp), y_of(lp));
                Some(0)
            }
            WM_MOUSELEAVE => {
                self.stop_hover();
                if self.hover != Hit::None {
                    self.hover = Hit::None;
                    crate::tooltip::hide();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_CAPTURECHANGED => {
                if !matches!(self.mouse, Mouse::Idle) && lp != hwnd {
                    if let Mouse::Rubber { .. } = self.mouse {
                        self.mouse = Mouse::Idle;
                    }
                }
                Some(0)
            }
            WM_SETCURSOR => {
                if loword(lp as usize) == 1 {
                    let h = self.hover;
                    let busy = matches!(self.mouse, Mouse::Split { .. } | Mouse::PaneSplit { .. } | Mouse::ColResize { .. });
                    if busy || matches!(h, Hit::Split | Hit::PaneSplit | Hit::HeaderEdge(_)) {
                        unsafe { SetCursor(LoadCursorW(0, IDC_SIZEWE)) };
                        return Some(1);
                    }
                    if self.tab().loading && matches!(h, Hit::Row(_) | Hit::ListEmpty) {
                        unsafe { SetCursor(LoadCursorW(0, IDC_APPSTARTING)) };
                        return Some(1);
                    }
                    if self.single() && matches!(h, Hit::Row(_)) {
                        unsafe { SetCursor(LoadCursorW(0, IDC_HAND)) };
                        return Some(1);
                    }
                }
                None
            }
            WM_RBUTTONUP => {
                let (x, y) = (x_of(lp), y_of(lp));
                let mut p = POINT { x, y };
                unsafe { ClientToScreen(hwnd, &mut p) };
                self.stop_hover();
                match self.hit_test(x, y) {
                    Hit::Row(vi) => {
                        let ii = self.tab().view[vi] as usize;
                        if !self.tab().sel[ii] {
                            self.select_only(vi);
                        }
                        invalidate(hwnd);
                        self.item_menu(p.x, p.y);
                    }
                    Hit::ListEmpty | Hit::Header(_) => {
                        self.tabm().clear_sel();
                        invalidate(hwnd);
                        self.background_menu(p.x, p.y);
                    }
                    Hit::Side(i) => self.sidebar_menu(Some(i), p.x, p.y),
                    Hit::SideEmpty => self.sidebar_menu(None, p.x, p.y),
                    Hit::Tab(i) | Hit::TabClose(i) => {
                        let m = Menu::new();
                        m.item(1, tr!("New tab")).item(2, tr!("Duplicate tab")).item(3, tr!("Open in new window")).sep().item(4, tr!("Close tab")).item_if(5, tr!("Close other tabs"), self.tabs.len() > 1);
                        match m.show(hwnd, p.x, p.y) {
                            1 => self.new_tab(start_loc()),
                            2 => {
                                let l = self.tabs[i].loc.clone();
                                self.new_tab(l)
                            }
                            3 => open_window(self.tabs[i].loc.clone(), None),
                            4 => self.close_tab(i),
                            5 => {
                                let keep = self.tabs.remove(i);
                                for t in &self.tabs {
                                    t.cancel.store(true, Ordering::Relaxed);
                                }
                                self.tabs = vec![keep];
                                self.cur = 0;
                                self.load_late();
                                self.sync_chrome();
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                Some(0)
            }
            WM_MBUTTONUP => {
                let (x, y) = (x_of(lp), y_of(lp));
                match self.hit_test(x, y) {
                    Hit::Tab(i) | Hit::TabClose(i) => self.close_tab(i),
                    Hit::Row(vi) => {
                        let loc = self.tab().loc.clone();
                        let it = self.tab().items[self.tab().view[vi] as usize].clone();
                        if it.is_container() {
                            if let Some(t) = it.target(&loc) {
                                let keep = self.cur;
                                self.new_tab(t);
                                self.switch_tab(keep);
                            }
                        }
                    }
                    Hit::Side(i) => {
                        if let Some(t) = self.side[i].target.clone() {
                            self.new_tab(t);
                        }
                    }
                    Hit::Crumb(i) => {
                        if let Some((_, l)) = self.crumb_rects.get(i).cloned() {
                            self.new_tab(l);
                        }
                    }
                    _ => {}
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_XBUTTONUP => {
                if hiword(wp) == 1 {
                    self.go_back();
                } else {
                    self.go_forward();
                }
                Some(1)
            }
            WM_APPCOMMAND => {
                let cmd = (hiword(lp as usize) & !0xF000) as u32;
                match cmd {
                    1 => self.go_back(),
                    2 => self.go_forward(),
                    3 => {
                        let c = self.cur;
                        self.refresh(c)
                    }
                    _ => return None,
                }
                Some(1)
            }
            WM_MOUSEWHEEL => {
                self.stop_hover();
                let d = (hiword(wp) as i16) as i32;
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                if loword(wp) as usize & MK_CONTROL != 0 {
                    // Ctrl+wheel steps through the views, like Explorer.
                    if d != 0 {
                        self.step_view(d > 0);
                    }
                    return Some(0);
                }
                let step = -d * self.s(90) / 120;
                if gfx::hit(&self.r_pane, p.x, p.y) && self.pane_on() {
                    return Some(0);
                }
                if gfx::hit(&self.r_side, p.x, p.y) {
                    self.side_scroll.by(step);
                } else {
                    self.update_scroll();
                    self.tabm().scroll.by(step);
                    if let Mouse::Rubber { .. } = self.mouse {
                        self.update_rubber();
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_MOUSEHWHEEL => {
                let d = (hiword(wp) as i16) as i32;
                if self.horizontal() {
                    self.update_scroll();
                    let step = d * self.s(90) / 120;
                    self.tabm().scroll.by(step);
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                self.stop_hover();
                if self.on_key(wp as u32) {
                    Some(0)
                } else {
                    None
                }
            }
            WM_CHAR => {
                self.on_char(wp as u16);
                Some(0)
            }
            WM_SETFOCUS => {
                invalidate(hwnd);
                None
            }
            WM_COMMAND => {
                let id = loword(wp) as usize;
                let code = hiword(wp);
                if id == ID_SEARCH && code == EN_CHANGE {
                    if !self.tab().loc.is_search() {
                        let f = get_text(self.search);
                        if f != self.tab().filter {
                            self.tabm().filter = f;
                            let c = self.cur;
                            self.rebuild_view(c);
                            self.tabm().scroll.pos = 0;
                            self.update_scroll();
                        }
                    }
                    invalidate(hwnd);
                } else if id == ID_SEARCH && (code == EN_SETFOCUS || code == EN_KILLFOCUS) {
                    invalidate(hwnd);
                } else if id == ID_ADDR && code == EN_KILLFOCUS {
                    self.addr_editing = false;
                    unsafe { ShowWindow(self.addr, SW_HIDE) };
                    invalidate(hwnd);
                } else if id == ID_RENAME && code == EN_KILLFOCUS {
                    self.end_rename(true);
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_EDITKEY => {
                let id = wp >> 8;
                let action = wp & 0xFF;
                match (id, action) {
                    (ID_ADDR, 1) => {
                        let text = get_text(self.addr);
                        self.addr_editing = false;
                        unsafe { ShowWindow(self.addr, SW_HIDE) };
                        unsafe { SetFocus(hwnd) };
                        if crate::cpanel::open_address(&text) {
                            return Some(0);
                        }
                        match Loc::parse(&text) {
                            Some(Loc::Local(p)) if !is_dir(&p) && path_exists(&p) => {
                                fileops::open_file(hwnd, &p);
                            }
                            Some(Loc::Local(p)) if !path_exists(&p) && !p.starts_with("\\\\") => {
                                // Not a path: run it like the Run dialog.
                                if !run_command(hwnd, &text) {
                                    dialogs::error(hwnd, &tf!("Windows can't find '{0}'. Check the spelling and try again.", text));
                                }
                            }
                            Some(l) => self.navigate(l, true),
                            None => {
                                if !run_command(hwnd, &text) {
                                    unsafe { MessageBeep(0) };
                                }
                            }
                        }
                    }
                    (ID_ADDR, 2) => {
                        self.addr_editing = false;
                        unsafe {
                            ShowWindow(self.addr, SW_HIDE);
                            SetFocus(hwnd);
                        }
                    }
                    (ID_SEARCH, 1) => self.do_search(),
                    (ID_SEARCH, 2) => {
                        set_text(self.search, "");
                        if let Loc::Search(b, _) = self.tab().loc.clone() {
                            self.navigate(*b, true);
                        }
                        unsafe { SetFocus(hwnd) };
                    }
                    (ID_SEARCH, 3) | (ID_ADDR, 3) => unsafe {
                        SetFocus(hwnd);
                        if self.tab().focus.is_none() && !self.tab().view.is_empty() {
                            self.select_only(0);
                        }
                    },
                    (ID_RENAME, 1) => self.end_rename(true),
                    (ID_RENAME, 2) => self.end_rename(false),
                    _ => {}
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_CTLCOLOREDIT => {
                let t = gfx::theme();
                unsafe {
                    SetTextColor(wp as HDC, t.text);
                    SetBkColor(wp as HDC, t.input);
                }
                Some(self.brush_input)
            }
            WM_BATCH => {
                let b = unsafe { take_box::<Batch>(lp) };
                self.on_batch(wp, *b);
                Some(0)
            }
            WM_ICON => {
                let d = unsafe { take_box::<icons::IconDone>(lp) };
                let loc = self.tab().loc.clone();
                if let Some(ti) = self.tabs.iter().position(|t| t.id == wp) {
                    for it in self.tabs[ti].items.iter_mut() {
                        if it.icon == -2 && it.path(&loc).is_some_and(|p| p.eq_ignore_ascii_case(&d.path)) {
                            it.icon = d.icon;
                        }
                    }
                }
                invalidate(hwnd);
                Some(0)
            }
            WM_THUMB => {
                let d = unsafe { take_box::<thumbs::Done>(lp) };
                if self.tab().id == wp && self.pane_on() {
                    if let PaneSubject::One(ii) = self.pane_subject() {
                        if self.tab().items[ii].path(&self.tab().loc).is_some_and(|p| p.to_lowercase() == d.path) {
                            let r = self.r_pane;
                            unsafe { InvalidateRect(hwnd, &r, 0) };
                        }
                    }
                }
                if self.tab().id == wp && self.view().thumbs() {
                    // Repaint only the cell of that file.
                    let loc = self.tab().loc.clone();
                    let (first, last) = self.visible_range();
                    let name = file_name(&d.path).to_string();
                    for vi in first..last {
                        let it = &self.tab().items[self.tab().view[vi] as usize];
                        if it.kind == Kind::File && it.name_str().to_lowercase() == name && it.path(&loc).is_some_and(|p| p.to_lowercase() == d.path) {
                            let r = self.item_rect(vi);
                            unsafe { InvalidateRect(hwnd, &r, 0) };
                            break;
                        }
                    }
                    if thumb_debug() {
                        if let Some(t0) = self.thumb_t0 {
                            self.thumb_n += 1;
                            let ms = t0.elapsed().as_millis();
                            if self.thumb_n == 1 {
                                debug!("thumbs: first ready after {ms} ms ({})", loc.display());
                            }
                            if thumbs::pending(hwnd) == 0 {
                                debug!("thumbs: {} ready after {ms} ms, queue empty (ok={})", self.thumb_n, d.ok);
                                self.thumb_t0 = None;
                            }
                        }
                    }
                }
                Some(0)
            }
            WM_DIRCHG => {
                unsafe { SetTimer(hwnd, T_REFRESH + wp, 200, std::ptr::null()) };
                Some(0)
            }
            WM_TIMER => {
                if wp >= T_REFRESH {
                    unsafe { KillTimer(hwnd, wp) };
                    let id = wp - T_REFRESH;
                    if let Some(ti) = self.tabs.iter().position(|t| t.id == id) {
                        if self.rename.is_none() && matches!(self.mouse, Mouse::Idle) {
                            self.refresh(ti);
                            if let Loc::Local(p) = &self.tabs[ti].loc {
                                self.reread_branch(p);
                            }
                        } else {
                            unsafe { SetTimer(hwnd, wp, 500, std::ptr::null()) };
                        }
                    }
                } else if wp == T_PLUGINCOL {
                    self.fetch_plugin_cells();
                } else if wp == T_HOVER {
                    self.hover_select();
                } else if wp == T_TIP {
                    self.show_tip();
                } else if wp == T_PREVIEW {
                    self.preview_open();
                } else if wp == T_SIDEBAR {
                    unsafe { KillTimer(hwnd, wp) };
                    self.refresh_sidebar();
                } else if wp == T_TEST {
                    unsafe { KillTimer(hwnd, wp) };
                    self.run_test_hook();
                } else if wp == T_TEST_ENDMENU {
                    // Fired from inside the menu's modal loop.
                    unsafe {
                        KillTimer(hwnd, wp);
                        EndMenu();
                    }
                }
                Some(0)
            }
            WM_DRIVESPACE => {
                let b = unsafe { take_box::<(u64, String, Option<(u64, u64)>)>(lp) };
                let (gen, root, space) = *b;
                if let Some(ti) = self.tabs.iter().position(|t| t.id == wp && t.gen == gen) {
                    let t = &mut self.tabs[ti];
                    for it in t.items.iter_mut().chain(t.incoming.iter_mut()) {
                        let hit = it.kind == Kind::Drive && it.extra.as_ref().is_some_and(|e| e.target.as_ref().and_then(|l| l.local()).is_some_and(|p| p.eq_ignore_ascii_case(&root)));
                        if hit {
                            vfs::set_drive_space(it, space);
                            it.extra_mut().space_pending = false;
                        }
                    }
                    if ti == self.cur {
                        invalidate(hwnd);
                    }
                }
                Some(0)
            }
            WM_PANEINFO => {
                let b = unsafe { take_box::<PaneInfo>(lp) };
                if b.gen == self.pane.gen {
                    self.pane.props = b.props;
                    self.pane.text = b.text;
                    self.pane.done = true;
                    let r = self.r_pane;
                    unsafe { InvalidateRect(hwnd, &r, 0) };
                }
                Some(0)
            }
            WM_SIDECHILD => {
                let d = unsafe { take_box::<(String, Vec<sidebar::Child>)>(lp) };
                let (path, kids) = *d;
                self.side_data.children.insert(path.to_lowercase(), kids);
                self.side = sidebar::build(&self.cfg, &self.side_data);
                self.reveal_folder();
                invalidate(hwnd);
                Some(0)
            }
            WM_TIP => {
                let d = unsafe { take_box::<(u64, String)>(lp) };
                self.tip_facts(d.0, &d.1);
                Some(0)
            }
            crate::prevhost::WM_PREVIEW => {
                self.preview_changed();
                Some(0)
            }
            // the windows open at the end of the session come back at the next sign-in
            WM_QUERYENDSESSION => {
                if self.cfg.restore_windows {
                    self.remember_window(0);
                }
                Some(1)
            }
            crate::comeback::WM_REMEMBER => {
                self.remember_window(wp);
                Some(1)
            }
            WM_ENDSESSION => {
                if wp == 0 {
                    self.forget_window();
                }
                Some(0)
            }
            WM_PLUGINCELLS => {
                let d = unsafe { take_box::<(String, std::collections::HashMap<String, crate::plugins::Cell>)>(lp) };
                let (folder, cells) = *d;
                self.plugin_cells_busy = false;
                if self.plugin_col.as_ref().is_some_and(|(f, _)| f.eq_ignore_ascii_case(&folder)) {
                    if cells != self.plugin_cells {
                        self.plugin_cells = cells;
                        invalidate(hwnd);
                    }
                }
                Some(0)
            }
            m if m == crate::plugins::WM_APP_PLUGINS => {
                if wp & crate::plugins::what::SIDEBAR != 0 {
                    self.refresh_sidebar();
                    // folders may have come or gone in the open ones too
                    for e in self.side.iter().filter(|e| e.expandable && e.expanded) {
                        if let Some(Loc::Local(p)) = &e.target {
                            sidebar::fetch_children(hwnd, WM_SIDECHILD, p.clone());
                        }
                    }
                }
                if wp & crate::plugins::what::COLUMNS != 0 {
                    self.update_plugin_column();
                    self.layout();
                    invalidate(hwnd);
                }
                Some(0)
            }
            WM_SIDEDATA => {
                let mut d = unsafe { take_box::<sidebar::Data>(lp) };
                d.open = std::mem::take(&mut self.side_data.open);
                d.children = std::mem::take(&mut self.side_data.children);
                self.side_data = *d;
                self.side = sidebar::build(&self.cfg, &self.side_data);
                self.follow_late();
                invalidate(hwnd);
                Some(0)
            }
            WM_DROPFILES => {
                let (files, pt) = fileops::dropped_files(wp);
                let eps = files.into_iter().map(Ep::Local).collect();
                self.handle_drop(eps, pt.x, pt.y);
                Some(0)
            }
            crate::droptarget::WM_DROPPED => {
                crate::droptarget::taken(wp, lp, |files, pt| self.handle_drop(files.into_iter().map(Ep::Local).collect(), pt.x, pt.y));
                Some(0)
            }
            WM_INTERNAL_DROP => {
                let b = unsafe { take_box::<(Vec<Ep>, POINT)>(lp) };
                let (eps, mut p) = *b;
                unsafe { ScreenToClient(hwnd, &mut p) };
                self.handle_drop(eps, p.x, p.y);
                Some(0)
            }
            WM_OPEN_LOC => {
                let b = unsafe { take_box::<(Loc, Option<String>, bool)>(lp) };
                let (l, sel, tab) = *b;
                if tab {
                    self.new_tab(l);
                } else {
                    self.navigate(l, true);
                }
                if let Some(s) = sel {
                    self.tabm().pending_select = vec![s];
                }
                unsafe {
                    if IsIconic(hwnd) != 0 {
                        ShowWindow(hwnd, SW_RESTORE);
                    }
                    SetForegroundWindow(hwnd);
                }
                Some(0)
            }
            WM_SHOWFOLDER_SELECT => {
                let (folder, name, flags) = *unsafe { take_box::<(String, String, u32)>(lp) };
                if matches!(&self.tab().loc, Loc::Local(p) if p.eq_ignore_ascii_case(&folder)) {
                    let t = self.tabm();
                    if flags & 4 != 0 { t.clear_sel(); t.pending_select.clear(); }
                    t.pending_select.push(name.clone());
                    let found = t.view.iter().enumerate().find_map(|(vi, &ii)| t.items[ii as usize].name_str().eq_ignore_ascii_case(&name).then_some((vi, ii as usize)));
                    if let Some((vi, ii)) = found {
                        t.sel[ii] = true;
                        t.focus = Some(vi);
                        t.anchor = Some(vi);
                        self.ensure_visible(vi);
                        invalidate(hwnd);
                    }
                    unsafe {
                        if IsIconic(hwnd) != 0 { ShowWindow(hwnd, SW_RESTORE); }
                    }
                    force_foreground(hwnd);
                }
                Some(0)
            }
            WM_ERROR => {
                let e = unsafe { take_box::<String>(lp) };
                dialogs::error(hwnd, &e);
                Some(0)
            }
            app::WM_APP_CONFIG => {
                let old_view = self.view();
                let old_modern = self.cfg.modern_titlebar;
                let old = std::mem::replace(&mut self.cfg, config::snapshot());
                self.stop_hover();
                self.sync_title();
                let drives = (old.hide_empty_drives, old.drive_letters) != (self.cfg.hide_empty_drives, self.cfg.drive_letters);
                let recent = (old.recent_files, old.frequent_folders) != (self.cfg.recent_files, self.cfg.frequent_folders);
                for i in 0..self.tabs.len() {
                    let t = &self.tabs[i];
                    let stale = match t.loc {
                        Loc::ThisPc | Loc::Network => drives,
                        Loc::Recent => recent,
                        _ => false,
                    };
                    if stale && t.gen > 0 {
                        self.refresh(i);
                    }
                }
                if (old.show_hidden, old.show_system, old.nav_cloud_status) != (self.cfg.show_hidden, self.cfg.show_system, self.cfg.nav_cloud_status) {
                    self.reread_tree();
                }
                if old_modern != self.cfg.modern_titlebar {
                    // Recompute the non-client area (applies live).
                    self.cap.hover = Btn::None;
                    self.cap.press = Btn::None;
                    titlebar::frame_changed(hwnd);
                }
                self.side = sidebar::build(&self.cfg, &self.side_data);
                if (old.nav_follow, old.nav_all_folders, old.nav_pane) != (self.cfg.nav_follow, self.cfg.nav_all_folders, self.cfg.nav_pane) {
                    self.follow_folder();
                }
                let new_view = self.view();
                if old_view != new_view {
                    self.tabm().scroll.pos = 0;
                }
                for i in 0..self.tabs.len() {
                    self.rebuild_view(i);
                }
                self.layout();
                if old_view != new_view {
                    // Keep the focused item in sight across view changes.
                    if let Some(f) = self.tab().focus {
                        self.ensure_visible(f);
                    }
                }
                unsafe { SetTimer(hwnd, T_SIDEBAR, 300, std::ptr::null()) };
                invalidate(hwnd);
                Some(0)
            }
            WM_SETTINGCHANGE if lp != 0 && unsafe { from_ptr(lp as *const u16) } == "ImmersiveColorSet" => {
                crate::settings::windows_colors_changed();
                None
            }
            app::WM_APP_THEME => {
                let t = gfx::theme();
                set_dark_titlebar(hwnd, t.dark);
                unsafe {
                    DeleteObject(self.brush_input);
                    self.brush_input = CreateSolidBrush(t.input);
                    InvalidateRect(self.search, std::ptr::null(), 1);
                    InvalidateRect(self.addr, std::ptr::null(), 1);
                }
                invalidate(hwnd);
                Some(0)
            }
            app::WM_APP_DRIVES => {
                unsafe { SetTimer(hwnd, T_SIDEBAR, 300, std::ptr::null()) };
                if matches!(self.tab().loc, Loc::ThisPc | Loc::Network) {
                    let c = self.cur;
                    self.refresh(c);
                }
                Some(0)
            }
            WM_EJECT_RELEASE => {
                let (root, done) = *unsafe { take_box::<(String, std::sync::mpsc::Sender<()>)>(lp) };
                self.stop_hover();
                self.preview_close();
                thumbs::cancel(hwnd);
                icons::cancel(hwnd);
                for i in 0..self.tabs.len() {
                    if on_ejecting_drive(&root, &self.tabs[i].loc) && i != self.cur {
                        let t = &mut self.tabs[i];
                        t.cancel.store(true, Ordering::Relaxed);
                        t.watcher = None;
                        t.loc = Loc::ThisPc;
                        t.items.clear();
                        t.view.clear();
                    }
                }
                if on_ejecting_drive(&root, &self.tab().loc) { self.navigate(Loc::ThisPc, false); }
                let _ = done.send(());
                Some(0)
            }
            app::WM_APP_LOC_CHANGED => {
                let key = unsafe { take_box::<String>(lp) };
                if key.as_str() == "shell:recycle" {
                    // its picture shows whether it is empty
                    self.refresh_sidebar();
                }
                for i in 0..self.tabs.len() {
                    let k = self.tabs[i].loc.key();
                    let hit = k.eq_ignore_ascii_case(&key) || (key.starts_with("shell:network") && self.tabs[i].loc == Loc::Network);
                    if hit {
                        unsafe { SetTimer(hwnd, T_REFRESH + self.tabs[i].id, 150, std::ptr::null()) };
                    }
                }
                Some(0)
            }
            WM_DEVICECHANGE => {
                if matches!(wp, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE | DBT_DEVNODES_CHANGED) {
                    crate::eject::refresh(hwnd);
                    unsafe { PostMessageW(hwnd, app::WM_APP_DRIVES, 0, 0) };
                }
                None
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                self.drop_fonts();
                self.opt.under = underlined(self.dpi);
                self.apply_fonts();
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                self.layout();
                Some(0)
            }
            WM_CLOSE => {
                self.forget_window();
                for t in &self.tabs {
                    t.cancel.store(true, Ordering::Relaxed);
                }
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_DESTROY => {
                EJECT_WINDOWS.lock().unwrap().retain(|&h| h != hwnd);
                crate::showfolder::window(hwnd, None);
                app::unregister(hwnd);
                crate::droptarget::unregister(hwnd);
                self.stop_hover();
                self.preview_close();
                icons::cancel(hwnd);
                thumbs::cancel(hwnd);
                self.drop_fonts();
                unsafe {
                    DeleteObject(self.brush_input);
                    PostQuitMessage(0);
                }
                Some(0)
            }
            crate::showfolder::WM_SYNC => {
                crate::showfolder::window(hwnd, match &self.tab().loc { Loc::Local(p) => Some(p.clone()), _ => None });
                Some(0)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ helpers & dialogs

/// Open a file that is in an archive: a read-only copy of it, with its default app.
fn open_archived_file(hwnd: HWND, file: String, inner: String) {
    std::thread::spawn(move || {
        com_init();
        match crate::archive::to_open(&file, &inner) {
            Ok(p) => {
                fileops::open_file(0, &p);
            }
            Err(e) => {
                post_box(hwnd, WM_ERROR, 0, tf!("Couldn't open {0}: {1}", ftp::name_of(&inner), e));
            }
        }
    });
}
/// Download an FTP file to a temp folder and open it with its default app.
pub fn open_ftp_file(hwnd: HWND, id: String, path: String) {
    std::thread::spawn(move || {
        com_init();
        let dir = join_path(&temp_dir(), &format!("RustyExplorer\\ftp\\{}", id.replace([':', '@', '/', '\\'], "_")));
        let _ = std::fs::create_dir_all(&dir);
        let local = join_path(&dir, &ftp::name_of(&path));
        let r = ftp::with_conn(&id, |c| {
            let mut f = std::fs::File::create(&local)?;
            c.retr(&path, 0, &mut |d| {
                use std::io::Write;
                f.write_all(d)?;
                Ok(true)
            })
        });
        match r {
            Ok(()) => {
                fileops::open_file(0, &local);
            }
            Err(e) => {
                post_box(hwnd, WM_ERROR, 0, tf!("Couldn't download {0}: {1}", path, e));
            }
        }
    });
}

/// Pin locations to the first visible custom section (or a given label).
pub fn pin_to_sidebar(locs: &[Loc], label: Option<String>) {
    let cfg = config::snapshot();
    // made before `update`: the title of a drive asks the config
    let items = pin_items(locs, label.clone());
    let si = cfg.sections.iter().position(|s| s.kind == SectionKind::Custom && s.visible).or_else(|| cfg.sections.iter().position(|s| s.kind == SectionKind::Custom));
    match si {
        Some(si) => pin_into_section_labeled(si, locs, label),
        None => config::update(|c| {
            c.sections.insert(
                0,
                SidebarSection {
                    title: tr!("Pinned").into(),
                    kind: SectionKind::Custom,
                    collapsed: false,
                    visible: true,
                    items,
                },
            )
        }),
    }
}
fn pin_items(locs: &[Loc], label: Option<String>) -> Vec<SidebarItem> {
    locs.iter().map(|l| SidebarItem { label: label.clone().unwrap_or_else(|| l.title()), target: l.key() }).collect()
}
fn pin_into_section(si: usize, locs: &[Loc]) {
    pin_into_section_labeled(si, locs, None)
}
fn pin_into_section_labeled(si: usize, locs: &[Loc], label: Option<String>) {
    let items = pin_items(locs, label);
    config::update(|c| {
        if let Some(s) = c.sections.get_mut(si) {
            for it in items {
                if !s.items.iter().any(|i| i.target.eq_ignore_ascii_case(&it.target)) {
                    s.items.push(it);
                }
            }
            s.visible = true;
            s.collapsed = false;
        }
    });
}

fn new_section_dialog(hwnd: HWND) {
    if let Some(t) = dialogs::prompt(hwnd, tr!("New sidebar section"), tr!("Section name"), tr!("My places")) {
        let t = t.trim().to_string();
        if !t.is_empty() {
            config::update(|c| c.sections.push(SidebarSection { title: t, kind: SectionKind::Custom, collapsed: false, visible: true, items: vec![] }));
        }
    }
}
fn add_item_dialog(hwnd: HWND, si: usize) {
    let fields = vec![Field::text(tr!("Label"), ""), Field::path("Location (folder, drive, \\\\server\\share, ftp://host/path, shell:downloads...)", "")];
    if let Some(v) = dialogs::form(hwnd, tr!("Add to sidebar"), "", fields, tr!("Add")) {
        let target = v[1].text().trim().to_string();
        let Some(loc) = Loc::parse(&target) else {
            dialogs::error(hwnd, tr!("That location isn't valid."));
            return;
        };
        let label = if v[0].text().trim().is_empty() { loc.title() } else { v[0].text().trim().to_string() };
        config::update(|c| {
            if let Some(s) = c.sections.get_mut(si) {
                s.items.push(SidebarItem { label, target: loc.key() });
            }
        });
    }
}

pub fn map_drive_dialog(hwnd: HWND, path: Option<String>) {
    let letters = vfs::free_drive_letters();
    if letters.is_empty() {
        dialogs::error(hwnd, tr!("There are no free drive letters."));
        return;
    }
    let fields = vec![
        Field::choice(tr!("Drive"), letters.iter().map(|c| format!("{c}:")).collect(), 0),
        Field::path("Folder (for example \\\\server\\share)", &path.unwrap_or_else(|| "\\\\".into())),
        Field::check(tr!("Reconnect at sign-in"), true),
        Field::text(tr!("User name (optional, e.g. DOMAIN\\user)"), ""),
        Field::password(tr!("Password (optional)"), ""),
    ];
    let Some(v) = dialogs::form(hwnd, tr!("Map network drive"), tr!("Choose a drive letter and the shared folder to connect to."), fields, tr!("Connect")) else { return };
    let letter = letters[v[0].index().min(letters.len() - 1)];
    let remote = v[1].text().trim().trim_end_matches('\\').to_string();
    if !remote.starts_with("\\\\") || remote.len() < 5 {
        dialogs::error(hwnd, "Enter a network folder like \\\\server\\share.");
        return;
    }
    unsafe { SetCursor(LoadCursorW(0, IDC_WAIT)) };
    match vfs::map_drive(Some(letter), &remote, v[3].text().trim(), &v[4].text(), v[2].bool(), hwnd) {
        Ok(()) => {
            crate::notify::send(tr!("Network drive connected"), &tf!("{0} is now {1}:", remote, letter), "Network", crate::notify::Action::OpenPath(format!("{letter}:\\")));
        }
        Err(e) => dialogs::error(hwnd, &format!("Couldn't connect {remote}:\n{e}")),
    }
}
pub fn disconnect_dialog(hwnd: HWND) {
    let mapped = vfs::mapped_drives();
    if mapped.is_empty() {
        dialogs::info(hwnd, tr!("There are no mapped network drives."));
        return;
    }
    let opts: Vec<String> = mapped.iter().map(|m| format!("{}  {}", m.local, m.remote)).collect();
    let Some(v) = dialogs::form(hwnd, tr!("Disconnect network drive"), "", vec![Field::choice(tr!("Drive"), opts, 0)], tr!("Disconnect")) else { return };
    let m = &mapped[v[0].index().min(mapped.len() - 1)];
    if let Err(e) = vfs::disconnect_drive(&m.local, true) {
        dialogs::error(hwnd, &e);
    }
}
pub fn add_netloc_dialog(hwnd: HWND, edit: Option<usize>) {
    let cur = edit.and_then(|i| config::get().netlocs.get(i).cloned());
    let fields = vec![
        Field::text(tr!("Name"), cur.as_ref().map(|c| c.name.as_str()).unwrap_or("")),
        Field::path("Address (\\\\server\\share\\folder, or ftp://user@host/path)", cur.as_ref().map(|c| c.path.as_str()).unwrap_or("\\\\")),
    ];
    let Some(v) = dialogs::form(hwnd, if edit.is_some() { tr!("Edit network location") } else { tr!("Add a network location") }, tr!("Network locations appear in the Network section of the sidebar and in Network."), fields, tr!("Save")) else { return };
    let path = v[1].text().trim().to_string();
    if path.to_ascii_lowercase().starts_with("ftp://") && edit.is_none() {
        // Turn it into a saved FTP server.
        if let Some((id, p)) = ftp::from_url(&path) {
            if let Some(s) = ftp::server(&id) {
                let name = if v[0].text().trim().is_empty() { s.host.clone() } else { v[0].text().trim().to_string() };
                config::update(|c| c.ftp.push(config::FtpServerCfg { id: config::new_id(), name, path: p, ..s }));
                return;
            }
        }
    }
    if Loc::parse(&path).is_none() {
        dialogs::error(hwnd, tr!("That address isn't valid."));
        return;
    }
    let name = if v[0].text().trim().is_empty() { Loc::parse(&path).map(|l| l.title()).unwrap_or(path.clone()) } else { v[0].text().trim().to_string() };
    config::update(|c| match edit {
        Some(i) if i < c.netlocs.len() => c.netlocs[i] = config::NetLocation { name, path },
        _ => c.netlocs.push(config::NetLocation { name, path }),
    });
}
pub fn ftp_dialog(hwnd: HWND, edit: Option<String>) {
    let cur = edit.as_ref().and_then(|id| config::get().ftp.iter().find(|f| &f.id == id).cloned());
    let d = cur.clone().unwrap_or(config::FtpServerCfg { port: 21, path: "/".into(), ..Default::default() });
    let fields = vec![
        Field::text(tr!("Display name"), &d.name),
        Field::text(tr!("Host name or IP address"), &d.host),
        Field::text(tr!("Port"), &d.port.to_string()),
        Field::text(tr!("User name (empty for anonymous)"), &d.user),
        Field::password(tr!("Password"), &d.pass),
        Field::text(tr!("Start folder"), if d.path.is_empty() { "/" } else { &d.path }),
        Field::check(tr!("Test the connection before saving"), true),
        Field::Note(tr!("The password is stored encrypted for your Windows account (DPAPI).").into()),
    ];
    let title = if edit.is_some() { tr!("Edit FTP server") } else { tr!("Add an FTP server") };
    let Some(v) = dialogs::form(hwnd, title, tr!("The server will appear in the Network section and can be browsed, searched and used as a copy source or destination."), fields, tr!("Save")) else { return };
    let host = v[1].text().trim().trim_start_matches("ftp://").trim_end_matches('/').to_string();
    if host.is_empty() {
        dialogs::error(hwnd, tr!("Enter a host name."));
        return;
    }
    let port: u16 = v[2].text().trim().parse().unwrap_or(21);
    let user = v[3].text().trim().to_string();
    let pass = v[4].text();
    let mut path = v[5].text().trim().to_string();
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    if v[6].bool() {
        unsafe { SetCursor(LoadCursorW(0, IDC_WAIT)) };
        match ftp::FtpConn::connect(&host, port, &user, &pass) {
            Ok(mut c) => {
                if let Err(e) = c.list(&path) {
                    dialogs::error(hwnd, &tf!("Connected, but the start folder can't be listed:\n{0}", e));
                    return;
                }
            }
            Err(e) => {
                dialogs::error(hwnd, &tf!("Couldn't connect to {0}:{1}\n{2}", host, port, e));
                return;
            }
        }
    }
    let name = if v[0].text().trim().is_empty() { host.clone() } else { v[0].text().trim().to_string() };
    let id = d.id.clone();
    config::update(|c| {
        let entry = config::FtpServerCfg { id: if id.is_empty() { config::new_id() } else { id.clone() }, name, host, port, user, pass, path };
        match c.ftp.iter_mut().find(|f| !id.is_empty() && f.id == id) {
            Some(f) => *f = entry,
            None => c.ftp.push(entry),
        }
    });
}

#[allow(dead_code)]
pub fn post_open(hwnd: HWND, loc: Loc, select: Option<String>, new_tab: bool) -> bool {
    post_box(hwnd, WM_OPEN_LOC, 0, (loc, select, new_tab))
}
pub fn post_showfolder_select(hwnd: HWND, folder: String, name: String, flags: u32) -> bool {
    post_box(hwnd, WM_SHOWFOLDER_SELECT, 0, (folder, name, flags))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_numbers_keep_old_meaning() {
        // config.ini values from before the new views must not change meaning.
        assert_eq!(View::from_u8(0), View::Details);
        assert_eq!(View::from_u8(1), View::Large);
        assert_eq!(View::from_u8(2), View::XLarge);
        for v in View::ORDER {
            assert_eq!(View::from_u8(v.to_u8()), v);
        }
        assert_eq!(View::from_u8(99), View::Details);
        // Ctrl+Shift+1..8 follow Explorer's menu order.
        assert_eq!(View::ORDER[0], View::XLarge);
        assert_eq!(View::ORDER[5], View::Details);
        assert_eq!(View::ORDER[7], View::Content);
    }

    /// Clicks the view buttons of a hidden window and draws it after each click.
    /// BS_CONFIG_DIR=<empty folder> BS_FM_DIR=<folder to show> BS_FM_SHOT=<folder for the PNGs>
    #[test]
    #[ignore]
    fn status_view_buttons() {
        let (dir, out) = (std::env::var("BS_FM_DIR").unwrap(), std::env::var("BS_FM_SHOT").unwrap());
        assert!(std::env::var_os("BS_CONFIG_DIR").is_some(), "would change the real settings");
        com_init();
        register_class::<Explorer>(CLASS, CS_DBLCLKS, IDC_ARROW);
        let hwnd = create_window(Explorer::new(Loc::Local(dir), None), CLASS, "", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, 0, 0, 0, 1000, 640, 0);
        let fm = || unsafe { &mut *(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Explorer) };
        let pump = |ms: u64| {
            let t0 = Instant::now();
            while t0.elapsed().as_millis() < ms as u128 {
                unsafe {
                    let mut m: MSG = zeroed();
                    while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
                        DispatchMessageW(&m);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let shot = |name: &str| {
            let r = client_rect(hwnd);
            gfx::draw_to_png(&format!("{out}\\{name}.png"), r.right, r.bottom, |dc, r| {
                fm().paint_rc = r;
                fm().draw(dc, &r);
            });
        };
        pump(1500);
        for (i, v) in [(1, View::Large), (0, View::Details), (1, View::Large)] {
            let b = fm().status_views()[i].0;
            let (x, y) = ((b.left + b.right) / 2, (b.top + b.bottom) / 2);
            assert_eq!(fm().hit_test(x, y), Hit::StatusView(v));
            unsafe { SendMessageW(hwnd, WM_LBUTTONDOWN, 0, ((y << 16) | x) as isize) };
            pump(1500);
            shot(&format!("{v:?}"));
            assert_eq!(fm().view(), v);
        }
        config::update(|c| c.view_mode = View::Medium.to_u8());
        pump(800);
        shot("Medium");
        unsafe { DestroyWindow(hwnd) };
    }

    #[test]
    fn list_view_flows_in_columns() {
        // 10 rows fit: items 0..9 in the first column, 10 starts the second.
        let rows = list_rows(265, 26);
        assert_eq!(rows, 10);
        assert_eq!(list_cell(0, rows), (0, 0));
        assert_eq!(list_cell(9, rows), (0, 9));
        assert_eq!(list_cell(10, rows), (1, 0));
        assert_eq!(list_cell(25, rows), (2, 5));
        // A viewport smaller than a row still shows one row per column.
        assert_eq!(list_rows(10, 26), 1);
        assert_eq!(list_cell(3, 1), (3, 0));
    }

    #[test]
    fn grid_and_tile_layout() {
        // Tiles are 260 px wide: three fit in 800 px, never less than one.
        assert_eq!(grid_cols(800, 260), 3);
        assert_eq!(grid_cols(100, 260), 1);
        // This PC: drives (5) and network locations (2) in tiles, 3 per row.
        let (tops, h) = stack_groups(&[(true, 5), (true, 2)], 3, 70, 36, 12);
        assert_eq!(tops[0], (0, 36));
        // 2 rows of tiles + gap
        assert_eq!(tops[1], (36 + 140 + 12, 36 + 140 + 12 + 36));
        assert_eq!(h, 36 + 140 + 12 + 36 + 70 + 12);
        // A collapsed group keeps only its header.
        let (tops, h) = stack_groups(&[(true, 0), (true, 2)], 3, 70, 36, 12);
        assert_eq!(tops[1].0, 36);
        assert_eq!(h, 36 + 36 + 70 + 12);
        // No header: plain grid.
        let (tops, h) = stack_groups(&[(false, 7)], 3, 100, 36, 12);
        assert_eq!(tops[0], (0, 0));
        assert_eq!(h, 300);
    }

    #[test]
    fn capacity_bar_turns_red_when_almost_full() {
        const GB: u64 = 1 << 30;
        // Screenshot: 89.5 GB free of 930 GB is less than 10 % free: red.
        assert!(bar_danger(89 * GB + GB / 2, 930 * GB));
        assert!(!bar_danger(94 * GB, 930 * GB));
        assert!(!bar_danger(0, 0));
        assert!(bar_danger(0, 100));
        assert!(!bar_danger(10, 100)); // exactly 10 % free is still blue
        assert!((used_frac(25, 100) - 0.75).abs() < 1e-9);
        assert_eq!(used_frac(5, 0), 0.0);
        assert_eq!(used_frac(200, 100), 0.0);
    }

    #[test]
    fn mapped_drive_names_like_explorer() {
        assert_eq!(vfs::remote_drive_label(r"\\192.0.2.10\Server\Data", "Y:"), r"Data (\\192.0.2.10\Server) (Y:)");
        assert_eq!(vfs::remote_drive_label(r"\\nas\share\", "Z:"), r"share (\\nas) (Z:)");
    }

    #[test]
    fn text_preview_decoding() {
        assert_eq!(decode_text(b"a\tb\r\nc").unwrap(), "a    b\nc\n");
        assert_eq!(decode_text(&[0xEF, 0xBB, 0xBF, b'h', b'i']).unwrap(), "hi\n");
        let utf16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("hé".encode_utf16().flat_map(|u| u.to_le_bytes())).collect();
        assert_eq!(decode_text(&utf16).unwrap(), "hé\n");
        assert!(decode_text(&[0x4D, 0x5A, 0x90, 0x00, 0x03]).is_none(), "binary");
        // A UTF-8 sequence cut by the read buffer is dropped, not garbled.
        let mut cut = "añ".as_bytes().to_vec();
        cut.pop();
        assert_eq!(decode_text(&cut).unwrap(), "a\n");
    }
}
