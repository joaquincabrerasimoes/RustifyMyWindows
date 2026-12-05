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

const WM_BATCH: u32 = WM_APP + 1;
const WM_ICON: u32 = WM_APP + 2;
const WM_DIRCHG: u32 = WM_APP + 3;
const WM_SIDEDATA: u32 = WM_APP + 4;
const WM_EDITKEY: u32 = WM_APP + 5;
const WM_INTERNAL_DROP: u32 = WM_APP + 6;
const WM_OPEN_LOC: u32 = WM_APP + 7;
const WM_ERROR: u32 = WM_APP + 8;
const WM_THUMB: u32 = WM_APP + 9;
const T_REFRESH: usize = 0x1000;
const T_SIDEBAR: usize = 4;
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
    ListEmpty,
    ListScroll,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Col {
    Name,
    Info,
    Date,
    Type,
    Size,
}

enum Mouse {
    Idle,
    ListPress { x: i32, y: i32, row: usize, deselect: bool },
    Rubber { x0: i32, y0: i32, x1: i32, y1: i32, base: Vec<bool> },
    ColResize { col: usize, x0: i32, w0: i32 },
    Split { x0: i32, w0: i32 },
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
}

fn thumb_debug() -> bool {
    static D: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var_os("BS_DEBUG_THUMBS").is_some())
}

// ------------------------------------------------------------------ entry
pub fn open_window(loc: Loc, select: Option<String>) {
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
            let state = Explorer::new(loc, select);
            let hwnd = create_window(state, CLASS, "BetterShell", WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, WS_EX_ACCEPTFILES, x, y, w, h, 0);
            if hwnd != 0 {
                unsafe {
                    ShowWindow(hwnd, SW_SHOWNORMAL);
                    SetForegroundWindow(hwnd);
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
        let t = gfx::theme();
        set_dark_titlebar(hwnd, t.dark);
        unsafe {
            self.brush_input = CreateSolidBrush(t.input);
            let mk = |id: usize| -> HWND {
                let e = CreateWindowExW(0, wz("EDIT").as_ptr(), wz("").as_ptr(), WS_CHILD | ES_AUTOHSCROLL, 0, 0, 10, 10, hwnd, id as isize, hinst(), std::ptr::null_mut());
                SetWindowSubclass(e, edit_proc, id, hwnd as usize);
                e
            };
            self.addr = mk(ID_ADDR);
            self.search = mk(ID_SEARCH);
            ShowWindow(self.search, SW_SHOW);
            SHAutoComplete(self.addr, SHACF_FILESYSTEM | SHACF_URLALL);
            SendMessageW(self.search, EM_SETCUEBANNER, 1, wz("Search").as_ptr() as isize);
            self.apply_fonts();
            DragAcceptFiles(hwnd, 1);
            // Allow drops from lower integrity drag sources.
            ChangeWindowMessageFilterEx(hwnd, WM_DROPFILES, MSGFLT_ALLOW, std::ptr::null_mut());
            ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
            ChangeWindowMessageFilterEx(hwnd, 0x0049 /*WM_COPYGLOBALDATA*/, MSGFLT_ALLOW, std::ptr::null_mut());
        }
        app::register(hwnd);
        self.layout();
        let loc = self.tab().loc.clone();
        self.navigate(loc, false);
        self.refresh_sidebar();
    }
    fn apply_fonts(&mut self) {
        unsafe {
            SendMessageW(self.addr, WM_SETFONT, self.fonts.ui as usize, 1);
            SendMessageW(self.search, WM_SETFONT, self.fonts.ui as usize, 1);
        }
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
        let status_h = s(26);
        self.r_tabs = gfx::rc(0, 0, r.right, tab_h);
        self.cap.layout(&self.r_tabs, self.dpi);
        self.r_nav = gfx::rc(0, tab_h, r.right, tab_h + nav_h);
        self.r_cmd = gfx::rc(0, self.r_nav.bottom, r.right, self.r_nav.bottom + cmd_h);
        self.r_status = gfx::rc(0, r.bottom - status_h, r.right, r.bottom);
        let top = self.r_cmd.bottom;
        let side_w = s(self.cfg.sidebar_width).clamp(s(140), (r.right / 2).max(s(140)));
        self.r_side = gfx::rc(0, top, side_w, self.r_status.top);
        self.r_list = gfx::rc(side_w + 1, top, r.right, self.r_status.top);
        let details = self.cfg.view_mode == 0;
        self.r_header = if details { gfx::rc(self.r_list.left, top, r.right, top + s(32)) } else { gfx::rc(self.r_list.left, top, r.right, top) };
        self.r_rows = gfx::rc(self.r_list.left, self.r_header.bottom, r.right, self.r_list.bottom);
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
        self.update_scroll();
    }

    // ------------------------------------------------------------------ list geometry
    fn row_h(&self) -> i32 {
        self.s(30)
    }
    /// Side of the square image area of a cell in the icon views (96 dpi px).
    fn icon_box(&self) -> i32 {
        match self.cfg.view_mode {
            2 => 256,
            _ if self.cfg.show_thumbnails => 96,
            _ => 48,
        }
    }
    /// Large icons without thumbnails keep the compact classic 48px layout.
    fn big_images(&self) -> bool {
        self.cfg.view_mode == 2 || self.cfg.show_thumbnails
    }
    fn cell(&self) -> (i32, i32) {
        if !self.big_images() {
            return (self.s(104), self.s(108));
        }
        let b = self.icon_box();
        (self.s(b + 16), self.s(b + 60))
    }
    /// Range of view indexes that can be on screen.
    fn visible_range(&self) -> (usize, usize) {
        let n = self.tab().view.len();
        if self.cfg.view_mode == 0 {
            let rh = self.row_h();
            let f = (self.tab().scroll.pos / rh).max(0) as usize;
            (f.min(n), (f + (gfx::height(&self.r_rows) / rh) as usize + 2).min(n))
        } else {
            let c = self.cols_per_row();
            let ch = self.cell().1;
            let f = (self.tab().scroll.pos / ch).max(0) as usize * c;
            (f.min(n), (f + ((gfx::height(&self.r_rows) / ch) as usize + 2) * c).min(n))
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
        self.cfg.view_mode != 0 && self.cfg.show_thumbnails && !matches!(self.tab().loc, Loc::Ftp(..))
    }
    fn cols_per_row(&self) -> usize {
        let (cw, _) = self.cell();
        ((gfx::width(&self.r_rows) - self.s(16)) / cw).max(1) as usize
    }
    fn content_h(&self) -> i32 {
        let n = self.tab().view.len();
        if self.cfg.view_mode == 0 {
            n as i32 * self.row_h() + self.s(8)
        } else {
            let c = self.cols_per_row();
            (n.div_ceil(c)) as i32 * self.cell().1 + self.s(8)
        }
    }
    fn update_scroll(&mut self) {
        let ch = self.content_h();
        let vh = gfx::height(&self.r_rows);
        self.tabm().scroll.set(ch, vh);
    }
    fn item_rect(&self, vi: usize) -> RECT {
        let sp = self.tab().scroll.pos;
        if self.cfg.view_mode == 0 {
            let y = self.r_rows.top + self.s(4) + vi as i32 * self.row_h() - sp;
            gfx::rc(self.r_rows.left + self.s(6), y, self.r_rows.right - self.s(14), y + self.row_h())
        } else {
            let c = self.cols_per_row();
            let (cw, chh) = self.cell();
            let x = self.r_rows.left + self.s(8) + (vi % c) as i32 * cw;
            let y = self.r_rows.top + self.s(4) + (vi / c) as i32 * chh - sp;
            gfx::rcw(x, y, cw - self.s(4), chh - self.s(4))
        }
    }
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        if !gfx::hit(&self.r_rows, x, y) {
            return None;
        }
        let sp = self.tab().scroll.pos;
        let n = self.tab().view.len();
        let vi = if self.cfg.view_mode == 0 {
            let yy = y - self.r_rows.top - self.s(4) + sp;
            if yy < 0 {
                return None;
            }
            (yy / self.row_h()) as usize
        } else {
            let c = self.cols_per_row();
            let (cw, chh) = self.cell();
            let xx = x - self.r_rows.left - self.s(8);
            let yy = y - self.r_rows.top - self.s(4) + sp;
            if xx < 0 || yy < 0 || xx / cw >= c as i32 {
                return None;
            }
            (yy / chh) as usize * c + (xx / cw) as usize
        };
        if vi < n {
            let r = self.item_rect(vi);
            if self.cfg.view_mode == 0 {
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
    fn columns(&self) -> [Col; 4] {
        match self.tab().loc {
            Loc::Recycle => [Col::Name, Col::Info, Col::Date, Col::Size],
            Loc::Search(..) => [Col::Name, Col::Info, Col::Date, Col::Size],
            Loc::ThisPc | Loc::Network | Loc::Server(_) => [Col::Name, Col::Info, Col::Type, Col::Size],
            _ => [Col::Name, Col::Date, Col::Type, Col::Size],
        }
    }
    fn col_title(&self, c: Col) -> &'static str {
        let loc = &self.tab().loc;
        match c {
            Col::Name => "Name",
            Col::Info => match loc {
                Loc::Recycle => "Original location",
                Loc::Search(..) => "Folder",
                _ => "Details",
            },
            Col::Date => match loc {
                Loc::Recycle => "Date deleted",
                _ => "Date modified",
            },
            Col::Type => "Type",
            Col::Size => match loc {
                Loc::ThisPc | Loc::Network => "Total size",
                _ => "Size",
            },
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

    // ------------------------------------------------------------------ hit testing
    fn hit_test(&self, x: i32, y: i32) -> Hit {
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
        if y >= self.r_side.top && y < self.r_side.bottom && (x - split).abs() <= self.s(4) {
            return Hit::Split;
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
            if x >= self.r_rows.right - self.s(12) && self.tab().scroll.visible() {
                return Hit::ListScroll;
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
        gfx::rc(self.r_rows.right - self.s(12), self.r_rows.top, self.r_rows.right, self.r_rows.bottom)
    }
    fn side_track(&self) -> RECT {
        gfx::rc(self.r_side.right - self.s(12), self.r_side.top, self.r_side.right, self.r_side.bottom)
    }

    // ------------------------------------------------------------------ navigation
    fn navigate(&mut self, loc: Loc, push: bool) {
        self.end_rename(false);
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
        t.items.clear();
        t.view.clear();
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
                let r = vfs::list(&loc, &cancel, &mut |items| {
                    post_box(hwnd, WM_BATCH, tab_id, Batch { gen, items, done: false, error: None, free: None });
                });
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
                    t.items = std::mem::take(&mut t.incoming);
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
        let show_hidden = self.cfg.show_hidden;
        let (col, asc) = (self.cfg.sort_col as usize, self.cfg.sort_asc);
        let cols = self.columns_for(&self.tabs[ti].loc);
        let t = &mut self.tabs[ti];
        let filter = t.filter.to_lowercase();
        let mut view: Vec<u32> = (0..t.items.len() as u32)
            .filter(|&i| {
                let it = &t.items[i as usize];
                (show_hidden || !it.hidden()) && (filter.is_empty() || it.name_str().to_lowercase().contains(&filter))
            })
            .collect();
        let natural = matches!(t.loc, Loc::ThisPc | Loc::Network) && col == 0 && asc;
        if !natural {
            let items = &t.items;
            let c = cols[col.min(3)];
            view.sort_by(|&a, &b| {
                let (x, y) = (&items[a as usize], &items[b as usize]);
                let (cx, cy) = (x.is_container(), y.is_container());
                if cx != cy {
                    return cy.cmp(&cx);
                }
                let o = match c {
                    Col::Name => Ord::Equal,
                    Col::Info => x.info().to_lowercase().cmp(&y.info().to_lowercase()),
                    Col::Date => x.mtime.cmp(&y.mtime),
                    Col::Type => ext_of(&x.name_str()).cmp(&ext_of(&y.name_str())),
                    Col::Size => x.size.cmp(&y.size),
                };
                let o = if o == Ord::Equal { unsafe { StrCmpLogicalW(x.name.as_ptr(), y.name.as_ptr()).cmp(&0) } } else { o };
                if asc {
                    o
                } else {
                    o.reverse()
                }
            });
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
        match loc {
            Loc::Recycle | Loc::Search(..) => [Col::Name, Col::Info, Col::Date, Col::Size],
            Loc::ThisPc | Loc::Network | Loc::Server(_) => [Col::Name, Col::Info, Col::Type, Col::Size],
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
    fn sync_chrome(&mut self) {
        let title = format!("{} - BetterShell", self.tab().loc.title());
        set_text(self.hwnd, &title);
        if !self.addr_editing {
            set_text(self.addr, &self.tab().loc.display());
        }
        let f = self.tab().filter.clone();
        if get_text(self.search) != f && !self.tab().loc.is_search() {
            set_text(self.search, &f);
        }
        self.update_scroll();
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
        self.sync_chrome();
    }
    fn switch_tab(&mut self, i: usize) {
        if i < self.tabs.len() && i != self.cur {
            self.end_rename(true);
            self.cur = i;
            self.sync_chrome();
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
        let r = self.item_rect(vi);
        let sp = self.tab().scroll.pos;
        let top = r.top - self.r_rows.top + sp - self.s(4);
        let bottom = r.bottom - self.r_rows.top + sp + self.s(4);
        self.update_scroll();
        self.tabm().scroll.ensure_visible(top, bottom);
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
                self.navigate(t, true);
            }
            return;
        }
        for it in &items {
            if it.is_container() {
                if let Some(t) = it.target(&loc) {
                    self.new_tab(t);
                }
            } else {
                self.open_file_item(it, &loc);
            }
        }
    }
    fn open_file_item(&mut self, it: &Item, loc: &Loc) {
        if *loc == Loc::Recycle {
            dialogs::info(self.hwnd, "Restore this item to open it.");
            return;
        }
        match it.target(loc) {
            Some(Loc::Local(p)) => {
                if ext_of(&p) == "lnk" {
                    if let Some(t) = fileops::resolve_lnk(&p) {
                        if is_dir(&t) {
                            self.navigate(Loc::Local(t), true);
                            return;
                        }
                    }
                }
                fileops::open_file(self.hwnd, &p);
            }
            Some(Loc::Ftp(id, p)) => open_ftp_file(self.hwnd, id, p),
            _ => {}
        }
    }
    fn copy_sel(&mut self, cut: bool) {
        let eps = self.selected_eps();
        if !eps.is_empty() {
            fileops::copy_to_clipboard(self.hwnd, &eps, cut);
        }
    }
    fn paste(&mut self, into: Option<Loc>) {
        let dest = into.unwrap_or_else(|| self.tab().loc.clone());
        let Some(ep) = dest.ep() else {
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
    fn delete_sel(&mut self, permanent: bool) {
        let hwnd = self.hwnd;
        let loc = self.tab().loc.clone();
        let items = self.selected_items();
        if items.is_empty() {
            return;
        }
        match loc {
            Loc::Recycle => {
                if dialogs::confirm(hwnd, "Delete permanently", &format!("Permanently delete {} item(s)? This can't be undone.", items.len())) {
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
            _ => {}
        }
        let eps = self.selected_eps();
        if eps.is_empty() {
            return;
        }
        let all_local = eps.iter().all(|e| matches!(e, Ep::Local(_)));
        if all_local && !permanent {
            let paths = eps.iter().filter_map(|e| if let Ep::Local(p) = e { Some(p.clone()) } else { None }).collect();
            transfer::recycle(paths, hwnd);
            return;
        }
        let what = if eps.len() == 1 { format!("\"{}\"", eps[0].name()) } else { format!("these {} items", eps.len()) };
        if !self.cfg.confirm_delete || dialogs::confirm(hwnd, "Delete permanently", &format!("Are you sure you want to permanently delete {what}?")) {
            transfer::start(Op::Delete, eps, None, Policy::Ask);
        }
    }
    fn remove_network_item(&mut self, it: &Item) {
        let target = it.extra.as_ref().and_then(|e| e.target.clone());
        match it.kind {
            Kind::Drive => {
                if let Some(Loc::Local(p)) = target {
                    if dialogs::confirm(self.hwnd, "Disconnect", &format!("Disconnect network drive {}?", &p[..2])) {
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
        let name = vfs::unique_name("New folder", &names);
        match vfs::make_dir(&loc, &name) {
            Ok(_) => {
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
        if !loc.writable() || self.tab().items[ii].kind == Kind::Drive {
            return;
        }
        self.ensure_visible(vi);
        let r = self.item_rect(vi);
        let name = self.tab().items[ii].name_str();
        let (x, y, w, h) = if self.cfg.view_mode == 0 {
            let (_, r0) = self.col_x(0);
            (r.left + self.s(32), r.top + self.s(3), r0 - r.left - self.s(36), r.bottom - r.top - self.s(6))
        } else {
            (r.left, r.bottom - self.s(42), gfx::width(&r), self.s(24))
        };
        unsafe {
            let e = CreateWindowExW(0, wz("EDIT").as_ptr(), wz(&name).as_ptr(), WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL, x, y, w, h, self.hwnd, ID_RENAME as isize, hinst(), std::ptr::null_mut());
            SendMessageW(e, WM_SETFONT, self.fonts.ui as usize, 1);
            SetWindowSubclass(e, edit_proc, ID_RENAME, self.hwnd as usize);
            let stem = if self.tab().items[ii].is_container() { name.encode_utf16().count() } else { split_ext(&name).0.encode_utf16().count() };
            SendMessageW(e, EM_SETSEL, 0, stem as isize);
            SetFocus(e);
            self.rename = Some((e, ii));
        }
    }
    fn end_rename(&mut self, commit: bool) {
        let Some((e, ii)) = self.rename.take() else { return };
        let text = get_text(e).trim().to_string();
        unsafe { DestroyWindow(e) };
        unsafe { SetFocus(self.hwnd) };
        if !commit || ii >= self.tab().items.len() {
            return;
        }
        let item = self.tab().items[ii].clone();
        if text.is_empty() || text == item.name_str() {
            return;
        }
        let loc = self.tab().loc.clone();
        let hwnd = self.hwnd;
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
    fn set_view(&mut self, mode: u8) {
        config::update(|c| c.view_mode = mode);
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
                m.item_if(1, "Folder", w).item_if(2, "Text document", local).sep().item(3, "Tab").item(4, "Window");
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
                m.sep().check(20, "Ascending", self.cfg.sort_asc).check(21, "Descending", !self.cfg.sort_asc);
                match m.show(self.hwnd, pt.x, pt.y) {
                    id @ 10..=13 => {
                        let col = (id - 10) as u8;
                        config::update(|c| c.sort_col = col);
                    }
                    20 => config::update(|c| c.sort_asc = true),
                    21 => config::update(|c| c.sort_asc = false),
                    _ => {}
                }
            }
            Cmd::View => {
                let m = Menu::new();
                m.check(1, "Details", self.cfg.view_mode == 0).check(2, "Large icons", self.cfg.view_mode == 1).check(5, "Extra large icons", self.cfg.view_mode == 2).sep();
                m.check(6, "Thumbnails", self.cfg.show_thumbnails);
                m.check(3, "Hidden items", self.cfg.show_hidden).check(4, "File name extensions", self.cfg.show_ext);
                match m.show(self.hwnd, pt.x, pt.y) {
                    1 => self.set_view(0),
                    2 => self.set_view(1),
                    5 => self.set_view(2),
                    6 => {
                        let v = !self.cfg.show_thumbnails;
                        config::update(|c| c.show_thumbnails = v)
                    }
                    3 => {
                        let v = !self.cfg.show_hidden;
                        config::update(|c| c.show_hidden = v)
                    }
                    4 => {
                        let v = !self.cfg.show_ext;
                        config::update(|c| c.show_ext = v)
                    }
                    _ => {}
                }
            }
            Cmd::More => {
                let m = Menu::new();
                m.item(1, "Map network drive...").item(2, "Disconnect network drive...").item(3, "Add a network location...").item(4, "Add an FTP server...").sep();
                m.item(5, "Pin current folder to sidebar").item(6, "Copy path").item_if(7, "Open in Terminal", self.tab().loc.local().is_some()).sep();
                m.item(8, "Select all").item(9, "Invert selection").sep();
                m.check(11, "Modern title bar", self.cfg.modern_titlebar).item(10, "Settings...");
                match m.show(self.hwnd, pt.x, pt.y) {
                    1 => map_drive_dialog(self.hwnd, None),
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
                    10 => crate::settings::show(self.hwnd),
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
            m.item(1, "Restore").item(2, "Delete permanently");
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
        if matches!(loc, Loc::Network | Loc::Server(_)) && single {
            let target = it0.target(&loc);
            let m = Menu::new();
            m.item(1, "Open").item(2, "Open in new tab").item(3, "Open in new window").sep().item(4, "Pin to sidebar");
            match it0.kind {
                Kind::Drive => {
                    m.item(5, "Disconnect");
                }
                Kind::NetLoc => {
                    m.item(5, "Remove");
                }
                Kind::FtpServer => {
                    m.item(6, "Edit server...").item(5, "Remove");
                }
                Kind::Share => {
                    m.item(7, "Map network drive...").item(8, "Add as network location");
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
        // FTP items
        if let Loc::Ftp(..) | Loc::Search(..) = loc {
            if items.iter().any(|i| matches!(i.target(&loc), Some(Loc::Ftp(..)))) {
                let m = Menu::new();
                m.item(1, "Open");
                if single && it0.is_container() {
                    m.item(2, "Open in new tab");
                }
                m.item(3, "Download to Downloads").sep().item(4, "Cut").item(5, "Copy").sep().item_if(6, "Rename", single).item(7, "Delete").sep().item(8, "Copy address");
                if single && it0.is_container() {
                    m.item(9, "Pin to sidebar");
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
        let in_search = loc.is_search();
        if !crate::ctxmenu::classic() {
            // BetterShell's own menu (Shift or the classic setting: native menu below).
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
            if all_containers {
                m.item(0x8001, "Open in new tab").item(0x8002, "Open in new window").item(0x8003, "Pin to sidebar");
            }
            if in_search && single {
                m.item(0x8004, "Open file location");
            }
            m.item(0x8005, "Copy as path");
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
        let here = self.tab().loc.local().is_some_and(|d| parent_path(path).is_some_and(|p| same_path(&p, d)));
        if here {
            let t = self.tabm();
            t.pending_select = vec![file_name(path).to_string()];
            t.pending_rename = rename;
            let c = self.cur;
            self.refresh(c);
        }
    }
    /// BetterShell's own background menu; returns the matching classic menu id.
    fn ctx_background(&mut self, dir: &str, sx: i32, sy: i32) -> usize {
        use crate::ctxmenu::{Ctx, HostItem, Picked};
        let mut ctx = Ctx::background(dir, false);
        let vm = self.cfg.view_mode;
        ctx.view = vec![HostItem::new(101, "Details", vm == 0), HostItem::new(102, "Large icons", vm == 1), HostItem::new(103, "Extra large icons", vm == 2), HostItem::sep(), HostItem::new(104, "Thumbnails", self.cfg.show_thumbnails)];
        ctx.sort = self.columns().iter().enumerate().map(|(i, c)| HostItem::new(110 + i as u32, self.col_title(*c), self.cfg.sort_col as usize == i)).collect();
        ctx.sort.extend([HostItem::sep(), HostItem::new(120, "Ascending", self.cfg.sort_asc), HostItem::new(121, "Descending", !self.cfg.sort_asc)]);
        match crate::ctxmenu::show(self.hwnd, sx, sy, &ctx) {
            Picked::HostItem(i) => i as usize,
            Picked::Host("refresh") => 1,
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
        let view = Menu::new();
        view.check(101, "Details", self.cfg.view_mode == 0).check(102, "Large icons", self.cfg.view_mode == 1).check(103, "Extra large icons", self.cfg.view_mode == 2);
        view.sep().check(104, "Thumbnails", self.cfg.show_thumbnails);
        m.sub("View", view);
        let sort = Menu::new();
        for (i, c) in self.columns().iter().enumerate() {
            sort.check(110 + i, self.col_title(*c), self.cfg.sort_col as usize == i);
        }
        sort.sep().check(120, "Ascending", self.cfg.sort_asc).check(121, "Descending", !self.cfg.sort_asc);
        m.sub("Sort by", sort);
        m.item(1, "Refresh").sep();
        if loc.writable() {
            m.item_if(2, "Paste", fileops::can_paste());
            let new = Menu::new();
            new.item(3, "Folder");
            if loc.local().is_some() {
                new.item(4, "Text document");
            }
            m.sub("New", new);
            m.sep();
        }
        match loc {
            Loc::Network | Loc::ThisPc => {
                m.item(10, "Map network drive...").item(11, "Disconnect network drive...").item(12, "Add a network location...").item(13, "Add an FTP server...").sep();
            }
            Loc::Recycle => {
                m.item(14, "Empty Recycle Bin").item(15, "Restore all items").sep();
            }
            _ => {}
        }
        if loc.local().is_some() {
            m.item(5, "Open in Terminal");
        }
        m.item(6, "Copy path").item(7, "Pin current folder to sidebar").item(8, "Select all");
        if loc.local().is_some() {
            m.sep().item(9, "Properties");
        }
        let id = match ours {
            Some(d) => self.ctx_background(&d, sx, sy),
            None => m.show(hwnd, sx, sy),
        };
        match id {
            101 => self.set_view(0),
            102 => self.set_view(1),
            103 => self.set_view(2),
            104 => {
                let v = !self.cfg.show_thumbnails;
                config::update(|c| c.show_thumbnails = v)
            }
            id @ 110..=113 => {
                let col = (id - 110) as u8;
                config::update(|c| c.sort_col = col)
            }
            120 => config::update(|c| c.sort_asc = true),
            121 => config::update(|c| c.sort_asc = false),
            1 => {
                let c = self.cur;
                self.refresh(c);
            }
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
                }
            }
            10 => map_drive_dialog(hwnd, None),
            11 => disconnect_dialog(hwnd),
            12 => add_netloc_dialog(hwnd, None),
            13 => ftp_dialog(hwnd, None),
            14 => {
                let (n, _) = vfs::recycle_count();
                if n > 0 && dialogs::confirm(hwnd, "Empty Recycle Bin", &format!("Permanently delete all {n} item(s) in the Recycle Bin?")) {
                    vfs::recycle_empty(hwnd);
                }
            }
            15 => {
                let all = self.tab().items.clone();
                std::thread::spawn(move || {
                    vfs::recycle_restore(&all);
                });
            }
            _ => {}
        }
    }

    fn sidebar_menu(&mut self, idx: Option<usize>, sx: i32, sy: i32) {
        let hwnd = self.hwnd;
        let cfg = self.cfg.clone();
        let Some(i) = idx else {
            let m = Menu::new();
            m.item(1, "New section...").sep();
            for (si, s) in cfg.sections.iter().enumerate() {
                m.check(100 + si, &s.title, s.visible);
            }
            m.sep().item(2, "Reset sidebar to defaults");
            match m.show(hwnd, sx, sy) {
                1 => new_section_dialog(hwnd),
                2 => {
                    if dialogs::confirm(hwnd, "Reset sidebar", "Restore the default sidebar sections and items?") {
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
        let sec = &cfg.sections[e.section];
        let custom = sec.kind == SectionKind::Custom;
        if e.header {
            let m = Menu::new();
            if custom {
                m.item(1, "Add item...").item(2, "Add current folder here").sep();
            } else if sec.kind == SectionKind::Network {
                m.item(20, "Map network drive...").item(21, "Add a network location...").item(22, "Add an FTP server...").sep();
            }
            m.item(3, if e.collapsed { "Expand" } else { "Collapse" }).item(4, "Rename section...");
            m.item_if(5, "Move section up", e.section > 0).item_if(6, "Move section down", e.section + 1 < cfg.sections.len());
            m.item(7, "Hide section");
            if custom {
                m.item(8, "Delete section");
            }
            m.sep().item(9, "New section...");
            let si = e.section;
            match m.show(hwnd, sx, sy) {
                1 => add_item_dialog(hwnd, si),
                2 => {
                    let l = self.tab().loc.clone();
                    pin_to_sidebar(&[l], None);
                }
                3 => config::update(|c| c.sections[si].collapsed = !c.sections[si].collapsed),
                4 => {
                    if let Some(t) = dialogs::prompt(hwnd, "Rename section", "Section name", &sec.title) {
                        if !t.trim().is_empty() {
                            config::update(|c| c.sections[si].title = t.trim().to_string());
                        }
                    }
                }
                5 => config::update(|c| c.sections.swap(si, si - 1)),
                6 => config::update(|c| c.sections.swap(si, si + 1)),
                7 => config::update(|c| c.sections[si].visible = false),
                8 => {
                    if dialogs::confirm(hwnd, "Delete section", &format!("Delete the section \"{}\" and its items?", sec.title)) {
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
        m.item(1, "Open").item(2, "Open in new tab").item(3, "Open in new window").sep();
        if let Some(ci) = e.custom {
            m.item(4, "Rename...").item(5, "Change location...").item(6, "Remove from sidebar");
            m.item_if(7, "Move up", ci > 0).item_if(8, "Move down", ci + 1 < sec.items.len());
            let mv = Menu::new();
            let mut any = false;
            for (si, s) in cfg.sections.iter().enumerate() {
                if s.kind == SectionKind::Custom && si != e.section {
                    mv.item(200 + si, &s.title);
                    any = true;
                }
            }
            if any {
                m.sub("Move to section", mv);
            }
        } else {
            m.item(9, "Pin to a section");
        }
        match &e.extra {
            sidebar::Extra::Mapped(_) => {
                m.sep().item(10, "Disconnect");
            }
            sidebar::Extra::NetLoc(_) => {
                m.sep().item(11, "Edit...").item(12, "Remove");
            }
            sidebar::Extra::Ftp(_) => {
                m.sep().item(13, "Edit server...").item(14, "Remove server");
            }
            _ => {}
        }
        if let Some(Loc::Local(p)) = &e.target {
            m.sep().item(15, "Open in Terminal").item(16, "Properties");
            let _ = p;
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
            4 => {
                let ci = e.custom.unwrap();
                if let Some(t) = dialogs::prompt(hwnd, "Rename", "Label", &e.label) {
                    if !t.trim().is_empty() {
                        config::update(|c| c.sections[si].items[ci].label = t.trim().to_string());
                    }
                }
            }
            5 => {
                let ci = e.custom.unwrap();
                let cur = cfg.sections[si].items[ci].target.clone();
                if let Some(t) = dialogs::form(hwnd, "Change location", "", vec![Field::path("Folder, drive, \\\\server\\share or ftp:// address", &cur)], "Save") {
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
            16 => {
                if let Some(Loc::Local(p)) = &target {
                    fileops::properties(hwnd, p)
                }
            }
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
    fn handle_drop(&mut self, eps: Vec<Ep>, x: i32, y: i32) {
        if eps.is_empty() {
            return;
        }
        let (dest, pin) = self.drop_target_at(x, y);
        if let Some(si) = pin {
            let locs: Vec<Loc> = eps.iter().map(|e| e.loc()).filter(|l| !matches!(l, Loc::Local(p) if !is_dir(p))).collect();
            if !locs.is_empty() {
                pin_into_section(si, &locs);
            }
            return;
        }
        let Some(dest) = dest else { return };
        let Some(dep) = dest.ep() else {
            unsafe { MessageBeep(0) };
            return;
        };
        if eps.iter().any(|e| *e == dep) {
            return;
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
        transfer::start(op, eps, Some(dep), Policy::Ask);
    }
    fn start_drag(&mut self) {
        let eps = self.selected_eps();
        if eps.is_empty() {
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
    }
    fn draw(&mut self, dc: HDC, r: &RECT) {
        let t = gfx::theme();
        self.draw_tabs(dc, r, &t);
        self.draw_nav(dc, r, &t);
        self.draw_cmd(dc, &t);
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
        self.draw_list(dc, &t);
        self.draw_status(dc, &t);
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
                _ => g::FOLDER,
            };
            let gr = gfx::rcw(tr.left + s(8), tr.top, s(18), gfx::height(&tr));
            gfx::glyph(dc, self.fonts.icon_sm, glyph, &gr, if active && win_active { t.accent } else { t.dim });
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
        let enabled = match c {
            Cmd::Back => !tab.back.is_empty(),
            Cmd::Forward => !tab.fwd.is_empty(),
            Cmd::Up => tab.loc.parent().is_some(),
            Cmd::Cut | Cmd::Delete => has_sel && !matches!(tab.loc, Loc::ThisPc),
            Cmd::Copy => has_sel,
            Cmd::Rename => has_sel && writable,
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
            Cmd::New => (g::ADD, "New"),
            Cmd::Cut => (g::CUT, ""),
            Cmd::Copy => (g::COPY, ""),
            Cmd::Paste => (g::PASTE, ""),
            Cmd::Rename => (g::RENAME, ""),
            Cmd::Delete => (g::DELETE, ""),
            Cmd::Sort => (g::SORT, "Sort"),
            Cmd::View => (if self.cfg.view_mode == 0 { g::LIST } else { g::TILES }, "View"),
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
        let mut txt = format!("{} items", fmt_count(tab.view.len() as u64));
        if tab.view.len() != tab.items.len() && !tab.loading {
            txt.push_str(&format!(" ({} hidden or filtered)", fmt_count((tab.items.len() - tab.view.len()) as u64)));
        }
        if !sel.is_empty() {
            let size: u64 = sel.iter().map(|&i| &tab.items[i]).filter(|i| i.kind == Kind::File).map(|i| i.size).sum();
            txt.push_str(&format!("    {} selected", fmt_count(sel.len() as u64)));
            if size > 0 {
                txt.push_str(&format!("  {}", fmt_size(size)));
            }
        }
        let lr = gfx::rc(r.left + s(12), r.top, r.right / 2, r.bottom);
        gfx::label(dc, &txt, &lr, t.dim, self.fonts.small);
        let right = if tab.loading {
            if tab.loc.is_search() {
                format!("Searching… {} found", fmt_count(tab.items.len() as u64))
            } else {
                "Loading…".to_string()
            }
        } else if let Some((free, total)) = tab.free {
            format!("{} free of {}", fmt_size(free), fmt_size(total))
        } else {
            String::new()
        };
        let rr = gfx::rc(r.right / 2, r.top, r.right - s(12), r.bottom);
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
                if icons::needs_own_icon(&ext) {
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
            Col::Type => match it.kind {
                Kind::Dir => "File folder".into(),
                Kind::Drive => "Drive".into(),
                Kind::Share => "Shared folder".into(),
                Kind::NetLoc => "Network location".into(),
                Kind::FtpServer => "FTP server".into(),
                Kind::Special => "System folder".into(),
                Kind::File => String::from_utf16_lossy(&icons::ext_info(&ext_of(&it.name_str()), false).1),
            },
            Col::Size => match it.kind {
                Kind::File => fmt_kb(it.size),
                Kind::Drive if it.size > 0 => fmt_size(it.size),
                _ => String::new(),
            },
        }
    }
    fn draw_list(&mut self, dc: HDC, t: &Theme) {
        let dpi = self.dpi;
        let s = move |v| sc(v, dpi);
        gfx::fill(dc, &self.r_list, t.bg);
        let cols = self.columns();
        let details = self.cfg.view_mode == 0;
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
                    let right_align = *c == Col::Size;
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
            let drop_row = if let Some(i) = self.drop_hint_row() { Some(i) } else { None };
            let thumbs_on = self.thumbs_on();
            let big = self.big_images();
            let box_px = s(self.icon_box());
            let loc = self.tab().loc.clone();
            let mut wanted: Vec<(thumbs::Key, String)> = Vec::new();
            let paint_rc = self.paint_rc;
            for vi in first..last {
                let r = self.item_rect(vi);
                if !gfx::intersects(&r, &paint_rc) {
                    // Off the invalid area: only make sure its thumbnail is coming.
                    if thumbs_on {
                        let it = &self.tab().items[self.tab().view[vi] as usize];
                        if let Some((k, p)) = self.thumb_key(it, &loc, box_px) {
                            if let thumbs::Look::Missing = thumbs::lookup(&k) {
                                wanted.push((k, p));
                            }
                        }
                    }
                    continue;
                }
                let ii = self.tab().view[vi] as usize;
                let (icon, glyph) = self.item_icon(ii);
                let it = &self.tab().items[ii];
                let selected = self.tab().sel[ii];
                let hot = self.hover == Hit::Row(vi);
                if selected {
                    gfx::round_fill(dc, &r, s(4), if hot { t.sel_hover } else { t.sel });
                } else if hot {
                    gfx::round_fill(dc, &r, s(4), t.hover);
                }
                if drop_row == Some(vi) {
                    gfx::round_frame(dc, &r, s(4), t.accent);
                }
                if self.tab().focus == Some(vi) && GetFocus() == self.hwnd && !selected {
                    gfx::round_frame(dc, &r, s(4), t.border);
                }
                let txt_col = if it.hidden() { t.dim } else { t.text };
                let name = self.display_name(it);
                if details {
                    for (k, c) in cols.iter().enumerate() {
                        let (l, rr) = self.col_x(k);
                        let cell = gfx::rc(l + s(10), r.top, rr - s(8), r.bottom);
                        if *c == Col::Name {
                            let ir = gfx::rcw(l + s(6), r.top, s(20), gfx::height(&r));
                            if icon >= 0 {
                                icons::draw_centered(dc, icon, &ir, icons::Size::Small);
                            } else {
                                gfx::glyph(dc, self.fonts.icon, glyph, &ir, t.accent);
                            }
                            let nr = gfx::rc(ir.right + s(8), r.top, rr - s(8), r.bottom);
                            gfx::label_w(dc, &name, &nr, txt_col, self.fonts.ui);
                        } else if *c == Col::Info && it.kind == Kind::Drive && it.extra.as_ref().is_some_and(|e| e.total > 0) {
                            let e = it.extra.as_ref().unwrap();
                            let frac = 1.0 - e.free as f64 / e.total as f64;
                            let bar = gfx::rc(cell.left, r.top + s(8), cell.left + (gfx::width(&cell) / 2).min(s(120)), r.top + s(12));
                            gfx::progress_bar(dc, &bar, frac, t, if frac > 0.9 { t.danger } else { t.accent });
                            let tr = gfx::rc(bar.right + s(8), r.top, cell.right, r.bottom);
                            gfx::label(dc, &self.cell_text(it, *c), &tr, t.dim, self.fonts.small);
                        } else {
                            let txt = self.cell_text(it, *c);
                            let flags = DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | if *c == Col::Size { DT_RIGHT } else { 0 } | if *c == Col::Info { DT_PATH_ELLIPSIS } else { 0 };
                            gfx::text(dc, &txt, &cell, t.dim, self.fonts.ui, flags);
                        }
                    }
                } else {
                    let ip = if big { box_px } else { icons::px(icons::Size::Xl) };
                    let ir = gfx::rcw(r.left + (gfx::width(&r) - ip) / 2, r.top + s(8), ip, ip);
                    let mut drawn = false;
                    if thumbs_on {
                        if let Some((k, p)) = self.thumb_key(it, &loc, box_px) {
                            match thumbs::lookup(&k) {
                                thumbs::Look::Ready(th) => {
                                    // Thumbnails sit on the bottom of the image area, like Explorer.
                                    thumbs::draw_in(dc, &th, &ir, true);
                                    drawn = true;
                                }
                                thumbs::Look::Failed => {}
                                thumbs::Look::Missing => wanted.push((k, p)),
                            }
                        }
                    }
                    if drawn {
                    } else if icon >= 0 && big {
                        match thumbs::icon_image(icon, ip) {
                            Some(im) => thumbs::draw_in(dc, &im, &ir, false),
                            None => icons::draw_centered(dc, icon, &ir, icons::Size::Xl),
                        }
                    } else if icon >= 0 {
                        icons::draw(dc, icon, ir.left, ir.top, icons::Size::Xl);
                    } else {
                        gfx::glyph(dc, self.fonts.icon_xl, glyph, &ir, t.accent);
                    }
                    let lr = gfx::rc(r.left + s(4), ir.bottom + s(6), r.right - s(4), r.bottom - s(2));
                    gfx::text_w(dc, &name, &lr, txt_col, self.fonts.ui, DT_CENTER | DT_WORDBREAK | DT_END_ELLIPSIS | DT_EDITCONTROL);
                }
            }
            if thumbs_on {
                // Visible cells first, then the next page so scrolling finds them ready.
                for vi in last..(last + (last - first)).min(n) {
                    let it = &self.tab().items[self.tab().view[vi] as usize];
                    if let Some((k, p)) = self.thumb_key(it, &loc, box_px) {
                        if let thumbs::Look::Missing = thumbs::lookup(&k) {
                            wanted.push((k, p));
                        }
                    }
                }
                thumbs::want(self.hwnd, WM_THUMB, self.tab().id, wanted);
            } else {
                thumbs::cancel(self.hwnd);
            }
            // empty states
            let tab = self.tab();
            let msg = if let Some(e) = &tab.error {
                Some((e.clone(), t.danger))
            } else if tab.view.is_empty() && !tab.loading {
                Some((
                    if !tab.filter.is_empty() || tab.loc.is_search() {
                        "No items match your search.".to_string()
                    } else if tab.loc == Loc::Network {
                        "No network places yet. Use \"…\" > Map network drive, Add a network location or Add an FTP server.".to_string()
                    } else if tab.loc == Loc::Recycle {
                        "The Recycle Bin is empty.".to_string()
                    } else {
                        "This folder is empty.".to_string()
                    },
                    t.dim,
                ))
            } else if tab.view.is_empty() && tab.loading {
                Some(("Loading…".to_string(), t.dim))
            } else {
                None
            };
            if let Some((m, c)) = msg {
                let mr = gfx::rc(self.r_rows.left + s(24), self.r_rows.top + s(40), self.r_rows.right - s(24), self.r_rows.top + s(140));
                gfx::text(dc, &m, &mr, c, self.fonts.ui, DT_CENTER | DT_WORDBREAK);
            }
            if let Mouse::Rubber { x0, y0, x1, y1, .. } = &self.mouse {
                let sp = self.tab().scroll.pos;
                let rr = gfx::rc((*x0).min(*x1), (*y0).min(*y1) - sp, (*x0).max(*x1), (*y0).max(*y1) - sp);
                gfx::alpha_fill(dc, &rr, t.accent, 50);
                gfx::frame(dc, &rr, t.accent);
            }
            self.tab().scroll.draw(dc, &self.list_track(), t, self.dpi);
            RestoreDC(dc, saved);
        }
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
            Hit::Tab(i) => self.switch_tab(i),
            Hit::TabClose(i) => self.close_tab(i),
            Hit::NewTab => self.new_tab(Loc::ThisPc),
            Hit::TabStrip if dbl => self.new_tab(Loc::ThisPc),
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
            Hit::SideScroll => {
                let tr = self.side_track();
                if self.side_scroll.press(x, y, &tr) {
                    self.mouse = Mouse::SideScroll;
                    unsafe { SetCapture(self.hwnd) };
                }
            }
            Hit::Side(i) => {
                if self.side[i].header {
                    let si = self.side[i].section;
                    config::update(|c| c.sections[si].collapsed = !c.sections[si].collapsed);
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
                if self.tabm().scroll.press(x, y, &tr) {
                    self.mouse = Mouse::ListScroll;
                    unsafe { SetCapture(self.hwnd) };
                }
            }
            Hit::Row(vi) => {
                if dbl {
                    self.select_only(vi);
                    self.open_selected(false);
                    return;
                }
                let ii = self.tab().view[vi] as usize;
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
                self.mouse = Mouse::ListPress { x, y, row: vi, deselect: was && !ctrl && !shift };
                unsafe { SetCapture(self.hwnd) };
            }
            Hit::ListEmpty => {
                if !ctrl && !shift {
                    self.tabm().clear_sel();
                }
                let base = self.tab().sel.clone();
                let sp = self.tab().scroll.pos;
                self.mouse = Mouse::Rubber { x0: x, y0: y + sp, x1: x, y1: y + sp, base };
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
        let sp = self.tab().scroll.pos;
        let n = self.tab().view.len();
        let mut sel = base;
        sel.resize(self.tab().items.len(), false);
        let band = gfx::rc(l, tp - sp, r, bt - sp);
        for vi in 0..n {
            let ir = self.item_rect(vi);
            let ir = if self.cfg.view_mode == 0 {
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
            Mouse::ListScroll => {
                let tr = self.list_track();
                self.tabm().scroll.drag_to(y, &tr);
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
            Mouse::Rubber { x1, y1, .. } => {
                *x1 = x;
                let sp = self.tabs[self.cur].scroll.pos;
                *y1 = y + sp;
                // Auto scroll near the edges.
                if y < self.r_rows.top {
                    self.tabs[self.cur].scroll.by(-sc(20, self.dpi));
                } else if y > self.r_rows.bottom {
                    self.tabs[self.cur].scroll.by(sc(20, self.dpi));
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
            // tooltips for truncated sidebar labels and nav buttons
            match h {
                Hit::Btn(c) => {
                    let tip = match c {
                        Cmd::Back => "Back (Alt+Left)",
                        Cmd::Forward => "Forward (Alt+Right)",
                        Cmd::Up => "Up (Alt+Up)",
                        Cmd::Refresh => "Refresh (F5)",
                        Cmd::Cut => "Cut (Ctrl+X)",
                        Cmd::Copy => "Copy (Ctrl+C)",
                        Cmd::Paste => "Paste (Ctrl+V)",
                        Cmd::Rename => "Rename (F2)",
                        Cmd::Delete => "Delete (Del) - Shift+Del deletes permanently",
                        Cmd::Hidden => "Show hidden items (Ctrl+H)",
                        Cmd::More => "More options",
                        _ => "",
                    };
                    let r = self.btns.iter().find(|(_, x)| *x == c).map(|(r, _)| *r).unwrap_or_default();
                    let mut p = POINT { x: (r.left + r.right) / 2, y: r.bottom };
                    unsafe { ClientToScreen(self.hwnd, &mut p) };
                    crate::tooltip::show(tip, p.x, p.y - self.s(10), false);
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
            Mouse::ListPress { row, deselect, .. } => {
                if deselect {
                    self.select_only(row);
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
        let focus = self.tab().focus.map(|f| f as isize).unwrap_or(-1);
        let per_row = if self.cfg.view_mode != 0 { self.cols_per_row() as isize } else { 1 };
        let page = if self.cfg.view_mode == 0 {
            (gfx::height(&self.r_rows) / self.row_h()) as isize
        } else {
            (gfx::height(&self.r_rows) / self.cell().1) as isize * per_row
        };
        match vk {
            VK_LEFT if alt => self.go_back(),
            VK_RIGHT if alt => self.go_forward(),
            VK_UP if alt => self.go_up(),
            VK_BROWSER_BACK => self.go_back(),
            VK_BROWSER_FORWARD => self.go_forward(),
            VK_BACK => self.go_up(),
            VK_DOWN => self.move_focus(focus + per_row, shift, ctrl),
            VK_UP => self.move_focus((focus - per_row).max(0), shift, ctrl),
            VK_RIGHT if per_row > 1 => self.move_focus(focus + 1, shift, ctrl),
            VK_LEFT if per_row > 1 => self.move_focus((focus - 1).max(0), shift, ctrl),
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
                b'1' => self.set_view(0),
                b'2' => self.set_view(1),
                _ => return false,
            },
            _ if alt && vk == b'D' as u32 => self.on_lbutton_down(self.r_addr.right - 4, self.r_addr.top + 4, 0, false),
            _ => return false,
        }
        invalidate(self.hwnd);
        true
    }
    fn on_char(&mut self, ch: u16) {
        if ch < 32 || key_down(VK_CONTROL) {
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
        match msg {
            WM_CREATE => {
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
                    let busy = matches!(self.mouse, Mouse::Split { .. } | Mouse::ColResize { .. });
                    if busy || matches!(h, Hit::Split | Hit::HeaderEdge(_)) {
                        unsafe { SetCursor(LoadCursorW(0, IDC_SIZEWE)) };
                        return Some(1);
                    }
                    if self.tab().loading && matches!(h, Hit::Row(_) | Hit::ListEmpty) {
                        unsafe { SetCursor(LoadCursorW(0, IDC_APPSTARTING)) };
                        return Some(1);
                    }
                }
                None
            }
            WM_RBUTTONUP => {
                let (x, y) = (x_of(lp), y_of(lp));
                let mut p = POINT { x, y };
                unsafe { ClientToScreen(hwnd, &mut p) };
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
                        m.item(1, "New tab").item(2, "Duplicate tab").item(3, "Open in new window").sep().item(4, "Close tab").item_if(5, "Close other tabs", self.tabs.len() > 1);
                        match m.show(hwnd, p.x, p.y) {
                            1 => self.new_tab(Loc::ThisPc),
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
                let d = (hiword(wp) as i16) as i32;
                let mut p = POINT { x: x_of(lp), y: y_of(lp) };
                unsafe { ScreenToClient(hwnd, &mut p) };
                if loword(wp) as usize & MK_CONTROL != 0 {
                    // Ctrl+wheel steps through details / large / extra large.
                    let v = self.cfg.view_mode;
                    let nv = if d > 0 { (v + 1).min(2) } else { v.saturating_sub(1) };
                    if nv != v {
                        self.set_view(nv);
                    }
                    return Some(0);
                }
                let step = -d * self.s(90) / 120;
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
            WM_KEYDOWN | WM_SYSKEYDOWN => {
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
                        match Loc::parse(&text) {
                            Some(Loc::Local(p)) if !is_dir(&p) && path_exists(&p) => {
                                fileops::open_file(hwnd, &p);
                            }
                            Some(Loc::Local(p)) if !path_exists(&p) && !p.starts_with("\\\\") => {
                                // Not a path: run it like the Run dialog.
                                if !run_command(hwnd, &text) {
                                    dialogs::error(hwnd, &format!("Windows can't find '{text}'. Check the spelling and try again."));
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
                if self.tab().id == wp && self.cfg.view_mode != 0 {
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
                                log(&format!("thumbs: first ready after {ms} ms ({})", loc.display()));
                            }
                            if thumbs::pending(hwnd) == 0 {
                                log(&format!("thumbs: {} ready after {ms} ms, queue empty (ok={})", self.thumb_n, d.ok));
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
                        } else {
                            unsafe { SetTimer(hwnd, wp, 500, std::ptr::null()) };
                        }
                    }
                } else if wp == T_SIDEBAR {
                    unsafe { KillTimer(hwnd, wp) };
                    self.refresh_sidebar();
                }
                Some(0)
            }
            WM_SIDEDATA => {
                let d = unsafe { take_box::<sidebar::Data>(lp) };
                self.side_data = *d;
                self.side = sidebar::build(&self.cfg, &self.side_data);
                invalidate(hwnd);
                Some(0)
            }
            WM_DROPFILES => {
                let (files, pt) = fileops::dropped_files(wp);
                let eps = files.into_iter().map(Ep::Local).collect();
                self.handle_drop(eps, pt.x, pt.y);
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
            WM_ERROR => {
                let e = unsafe { take_box::<String>(lp) };
                dialogs::error(hwnd, &e);
                Some(0)
            }
            app::WM_APP_CONFIG => {
                let old_view = self.cfg.view_mode;
                let old_modern = self.cfg.modern_titlebar;
                self.cfg = config::snapshot();
                if old_modern != self.cfg.modern_titlebar {
                    // Recompute the non-client area (applies live).
                    self.cap.hover = Btn::None;
                    self.cap.press = Btn::None;
                    titlebar::frame_changed(hwnd);
                }
                self.side = sidebar::build(&self.cfg, &self.side_data);
                if old_view != self.cfg.view_mode {
                    self.tabm().scroll.pos = 0;
                }
                for i in 0..self.tabs.len() {
                    self.rebuild_view(i);
                }
                self.layout();
                unsafe { SetTimer(hwnd, T_SIDEBAR, 300, std::ptr::null()) };
                invalidate(hwnd);
                Some(0)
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
            app::WM_APP_LOC_CHANGED => {
                let key = unsafe { take_box::<String>(lp) };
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
                    unsafe { PostMessageW(hwnd, app::WM_APP_DRIVES, 0, 0) };
                }
                None
            }
            WM_DPICHANGED => {
                self.dpi = hiword(wp) as u32;
                self.fonts = Fonts::new(self.dpi);
                self.apply_fonts();
                let r = unsafe { &*(lp as *const RECT) };
                unsafe { SetWindowPos(hwnd, 0, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
                self.layout();
                Some(0)
            }
            WM_CLOSE => {
                for t in &self.tabs {
                    t.cancel.store(true, Ordering::Relaxed);
                }
                unsafe { DestroyWindow(hwnd) };
                Some(0)
            }
            WM_DESTROY => {
                app::unregister(hwnd);
                icons::cancel(hwnd);
                thumbs::cancel(hwnd);
                unsafe {
                    DeleteObject(self.brush_input);
                    PostQuitMessage(0);
                }
                Some(0)
            }
            _ => None,
        }
    }
}

// ------------------------------------------------------------------ helpers & dialogs

/// Download an FTP file to a temp folder and open it with its default app.
pub fn open_ftp_file(hwnd: HWND, id: String, path: String) {
    std::thread::spawn(move || {
        com_init();
        let dir = join_path(&temp_dir(), &format!("BetterShell\\ftp\\{}", id.replace([':', '@', '/', '\\'], "_")));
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
                shell_exec(0, &local, "", None, Some(&dir));
            }
            Err(e) => {
                post_box(hwnd, WM_ERROR, 0, format!("Couldn't download {path}: {e}"));
            }
        }
    });
}

/// Pin locations to the first visible custom section (or a given label).
pub fn pin_to_sidebar(locs: &[Loc], label: Option<String>) {
    let cfg = config::snapshot();
    let si = cfg.sections.iter().position(|s| s.kind == SectionKind::Custom && s.visible).or_else(|| cfg.sections.iter().position(|s| s.kind == SectionKind::Custom));
    match si {
        Some(si) => pin_into_section_labeled(si, locs, label),
        None => config::update(|c| {
            c.sections.insert(
                0,
                SidebarSection {
                    title: "Pinned".into(),
                    kind: SectionKind::Custom,
                    collapsed: false,
                    visible: true,
                    items: locs.iter().map(|l| SidebarItem { label: label.clone().unwrap_or_else(|| l.title()), target: l.key() }).collect(),
                },
            )
        }),
    }
}
fn pin_into_section(si: usize, locs: &[Loc]) {
    pin_into_section_labeled(si, locs, None)
}
fn pin_into_section_labeled(si: usize, locs: &[Loc], label: Option<String>) {
    config::update(|c| {
        if let Some(s) = c.sections.get_mut(si) {
            for l in locs {
                let key = l.key();
                if !s.items.iter().any(|i| i.target.eq_ignore_ascii_case(&key)) {
                    s.items.push(SidebarItem { label: label.clone().unwrap_or_else(|| l.title()), target: key });
                }
            }
            s.visible = true;
            s.collapsed = false;
        }
    });
}

fn new_section_dialog(hwnd: HWND) {
    if let Some(t) = dialogs::prompt(hwnd, "New sidebar section", "Section name", "My places") {
        let t = t.trim().to_string();
        if !t.is_empty() {
            config::update(|c| c.sections.push(SidebarSection { title: t, kind: SectionKind::Custom, collapsed: false, visible: true, items: vec![] }));
        }
    }
}
fn add_item_dialog(hwnd: HWND, si: usize) {
    let fields = vec![Field::text("Label", ""), Field::path("Location (folder, drive, \\\\server\\share, ftp://host/path, shell:downloads...)", "")];
    if let Some(v) = dialogs::form(hwnd, "Add to sidebar", "", fields, "Add") {
        let target = v[1].text().trim().to_string();
        let Some(loc) = Loc::parse(&target) else {
            dialogs::error(hwnd, "That location isn't valid.");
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
        dialogs::error(hwnd, "There are no free drive letters.");
        return;
    }
    let fields = vec![
        Field::choice("Drive", letters.iter().map(|c| format!("{c}:")).collect(), 0),
        Field::path("Folder (for example \\\\server\\share)", &path.unwrap_or_else(|| "\\\\".into())),
        Field::check("Reconnect at sign-in", true),
        Field::text("User name (optional, e.g. DOMAIN\\user)", ""),
        Field::password("Password (optional)", ""),
    ];
    let Some(v) = dialogs::form(hwnd, "Map network drive", "Choose a drive letter and the shared folder to connect to.", fields, "Connect") else { return };
    let letter = letters[v[0].index().min(letters.len() - 1)];
    let remote = v[1].text().trim().trim_end_matches('\\').to_string();
    if !remote.starts_with("\\\\") || remote.len() < 5 {
        dialogs::error(hwnd, "Enter a network folder like \\\\server\\share.");
        return;
    }
    unsafe { SetCursor(LoadCursorW(0, IDC_WAIT)) };
    match vfs::map_drive(Some(letter), &remote, v[3].text().trim(), &v[4].text(), v[2].bool(), hwnd) {
        Ok(()) => {
            crate::notify::send("Network drive connected", &format!("{remote} is now {letter}:"), "Network", crate::notify::Action::OpenPath(format!("{letter}:\\")));
        }
        Err(e) => dialogs::error(hwnd, &format!("Couldn't connect {remote}:\n{e}")),
    }
}
pub fn disconnect_dialog(hwnd: HWND) {
    let mapped = vfs::mapped_drives();
    if mapped.is_empty() {
        dialogs::info(hwnd, "There are no mapped network drives.");
        return;
    }
    let opts: Vec<String> = mapped.iter().map(|m| format!("{}  {}", m.local, m.remote)).collect();
    let Some(v) = dialogs::form(hwnd, "Disconnect network drive", "", vec![Field::choice("Drive", opts, 0)], "Disconnect") else { return };
    let m = &mapped[v[0].index().min(mapped.len() - 1)];
    if let Err(e) = vfs::disconnect_drive(&m.local, true) {
        dialogs::error(hwnd, &e);
    }
}
pub fn add_netloc_dialog(hwnd: HWND, edit: Option<usize>) {
    let cur = edit.and_then(|i| config::get().netlocs.get(i).cloned());
    let fields = vec![
        Field::text("Name", cur.as_ref().map(|c| c.name.as_str()).unwrap_or("")),
        Field::path("Address (\\\\server\\share\\folder, or ftp://user@host/path)", cur.as_ref().map(|c| c.path.as_str()).unwrap_or("\\\\")),
    ];
    let Some(v) = dialogs::form(hwnd, if edit.is_some() { "Edit network location" } else { "Add a network location" }, "Network locations appear in the Network section of the sidebar and in Network.", fields, "Save") else { return };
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
        dialogs::error(hwnd, "That address isn't valid.");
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
        Field::text("Display name", &d.name),
        Field::text("Host name or IP address", &d.host),
        Field::text("Port", &d.port.to_string()),
        Field::text("User name (empty for anonymous)", &d.user),
        Field::password("Password", &d.pass),
        Field::text("Start folder", if d.path.is_empty() { "/" } else { &d.path }),
        Field::check("Test the connection before saving", true),
        Field::Note("The password is stored encrypted for your Windows account (DPAPI).".into()),
    ];
    let title = if edit.is_some() { "Edit FTP server" } else { "Add an FTP server" };
    let Some(v) = dialogs::form(hwnd, title, "The server will appear in the Network section and can be browsed, searched and used as a copy source or destination.", fields, "Save") else { return };
    let host = v[1].text().trim().trim_start_matches("ftp://").trim_end_matches('/').to_string();
    if host.is_empty() {
        dialogs::error(hwnd, "Enter a host name.");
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
                    dialogs::error(hwnd, &format!("Connected, but the start folder can't be listed:\n{e}"));
                    return;
                }
            }
            Err(e) => {
                dialogs::error(hwnd, &format!("Couldn't connect to {host}:{port}\n{e}"));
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
