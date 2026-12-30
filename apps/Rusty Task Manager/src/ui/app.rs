//! Application state, window chrome, input routing and commands.
use super::gfx::*;
use super::table::*;
use super::theme::*;
use crate::ffi::*;
use crate::sampler::{self, Ctl, Snapshot};
use crate::settings::*;
use crate::sys::admin::StartupItem;
use crate::sys::deep::{HandleInfo, ModuleInfo};
use crate::util::*;
use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

pub const P_PROCESSES: usize = 0;
pub const P_PERF: usize = 1;
pub const P_GPU: usize = 2;
pub const P_VIRT: usize = 3;
pub const P_HISTORY: usize = 4;
pub const P_STARTUP: usize = 5;
pub const P_USERS: usize = 6;
pub const P_DETAILS: usize = 7;
pub const P_SERVICES: usize = 8;
pub const P_RESMON: usize = 9;
pub const P_SETTINGS: usize = 10;

pub const PAGES: [(&str, char); 11] = [
    ("Processes", '\u{E71D}'),
    ("Performance", '\u{E9D2}'),
    ("GPU", '\u{E7F4}'),
    ("Virtualization", '\u{E7B8}'),
    ("App history", '\u{E81C}'),
    ("Startup apps", '\u{E945}'),
    ("Users", '\u{E716}'),
    ("Details", '\u{E8FD}'),
    ("Services", '\u{E9F5}'),
    ("Resource Monitor", '\u{E9D9}'),
    ("Settings", '\u{E713}'),
];

// table ids
pub const T_PROC: usize = 0;
pub const T_DETAILS: usize = 1;
pub const T_SERVICES: usize = 2;
pub const T_STARTUP: usize = 3;
pub const T_USERS: usize = 4;
pub const T_HISTORY: usize = 5;
pub const RM_CPU: usize = 6;
pub const RM_SVC: usize = 7;
pub const RM_HANDLES: usize = 8;
pub const RM_MODULES: usize = 9;
pub const RM_MEM: usize = 10;
pub const RM_DISK: usize = 11;
pub const RM_DISK_ACT: usize = 12;
pub const RM_STORAGE: usize = 13;
pub const RM_NET: usize = 14;
pub const RM_NET_ACT: usize = 15;
pub const RM_TCP: usize = 16;
pub const RM_LISTEN: usize = 17;
pub const T_GPU: usize = 18;
pub const T_VIRT: usize = 19;
pub const N_TABLES: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    RunTask,
    EndTask,
    EndTree,
    Efficiency,
    Suspend,
    Resume,
    More,
    SvcStart,
    SvcStop,
    SvcRestart,
    OpenServices,
    StartupEnable,
    StartupDisable,
    OpenLocation,
    Properties,
    UserDisconnect,
    UserSignOff,
    ClearHistory,
    RunAsAdmin,
    OpenResmon,
    HandleSearch,
    ResetSettings,
    CpuGraphMenu,
    GpuCharts,
    GpuDetail,
    GpuAll,
    GpuReport,
    HideCurrent,
    PerfVeth,
    PerfRemovable,
    Install,
    Uninstall,
    VirtStart,
    VirtStop,
    VirtRestart,
    VirtPause,
    WslTerminate,
    WslShutdown,
    VirtProbe,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    None,
    Caption,
    Min,
    Max,
    Close,
    Hamburger,
    Nav(usize),
    Tab(usize),
    Menu(usize),
    Cmd(Cmd),
    Table(usize),
    PerfItem(usize),
    PerfGraph,
    RmTab(usize),
    RmSection(usize),
    RmPanel,
    RmPanelArea,
    Opt(u16, i32),
    Preset(usize),
    SettingsArea,
    PerfList,
    SearchBox,
    GpuItem(usize),
    GpuList,
    GpuChart(u8),
    GpuInspector,
}

pub struct Worker {
    pub generation: u64,
    pub busy: bool,
    pub handles: Vec<HandleInfo>,
    pub modules: Vec<ModuleInfo>,
}

pub struct App {
    pub hwnd: HWND,
    pub s: Settings,
    pub th: Theme,
    pub g: Gfx,
    pub bb: BackBuffer,
    /// Instead of `bb`, when the window is drawn with the graphics card.
    surface: crate::gpu::Surface,
    pub ctl: Arc<Ctl>,
    pub snap: Arc<Snapshot>,
    pub page: usize,
    pub hits: Vec<(Rect, Hit)>,
    pub hover: Hit,
    pub hover_row: Option<(usize, usize)>,
    pub pressed: Hit,
    pub mouse: (i32, i32),
    pub tables: Vec<Table>,
    pub dirty: [bool; N_TABLES],
    pub focus_table: usize,
    pub search: String,
    /// type-ahead find in the focused table: typed text and the tick of the last key
    pub typeahead: String,
    pub typeahead_at: u64,
    /// "Hide current": processes running when it was turned on, as (pid, create time) so a
    /// reused PID still counts as new; plus when it was taken. Shared by Processes and Details.
    pub baseline: Option<(HashSet<(u32, u64)>, u64)>,
    /// --hide-current: take the baseline from the second snapshot (the first has no details yet)
    pub hide_after: u32,
    pub edit: HWND,
    pub edit_rect: Rect,
    pub hedit: HWND,
    pub hedit_rect: Rect,
    pub handle_search: String,
    pub brush: HBRUSH,
    pub brush_color: u32,
    pub perf_sel: usize,
    pub perf_scroll: i32,
    pub rm_tab: usize,
    pub rm_collapsed: [[bool; 4]; 5],
    pub rm_checked: HashSet<u32>,
    pub rm_panel_scroll: i32,
    pub settings_scroll: i32,
    pub settings_h: i32,
    /// "Default task manager" (Settings): cached status, whether an install/uninstall is running,
    /// and the result the worker thread hands back
    pub install_status: Option<crate::sys::install::InstallStatus>,
    pub install_busy: bool,
    pub install_result: std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>,
    pub worker: Arc<Mutex<Worker>>,
    pub worker_gen: u64,
    pub is_admin: bool,
    pub tracking: bool,
    pub status_msg: Option<(String, u64)>,
    pub startup: Vec<StartupItem>,
    pub startup_loaded: bool,
    pub x_hist: XHist,
    pub screenshot: Option<(String, u32)>,
    pub nc_hover: bool,
    pub cpu_logical: bool,
    pub session_start: u64,
    // GPU page
    pub gpu_sel: usize,
    pub gpu_list_scroll: i32,
    pub gpu_insp_scroll: i32,
    pub gpu_insp_h: i32,
    pub gpu_intro: Arc<std::collections::HashMap<u32, Arc<crate::sys::gpu::ProcIntro>>>,
    /// per-process (GPU %, VRAM MB) history on the selected adapter
    pub gpu_proc_hist: std::collections::HashMap<u32, (Vec<f32>, Vec<f32>)>,
    pub gpu_hist_luid: u64,
    // Virtualization page
    pub virt: Arc<crate::sys::virt::VirtProbe>,
    pub virt_items: Vec<super::virt_page::VirtItem>,
}

/// Table that receives keyboard focus on each page.
pub fn page_table(p: usize) -> usize {
    match p {
        P_PROCESSES => T_PROC,
        P_GPU => T_GPU,
        P_VIRT => T_VIRT,
        P_DETAILS => T_DETAILS,
        P_SERVICES => T_SERVICES,
        P_STARTUP => T_STARTUP,
        P_USERS => T_USERS,
        P_HISTORY => T_HISTORY,
        P_RESMON => RM_CPU,
        _ => usize::MAX,
    }
}

#[derive(Default)]
pub struct XHist {
    pub svc_cpu: Vec<f32>,
    pub disk_bytes: Vec<f32>,
    pub net_bits: Vec<f32>,
    pub hard_faults: Vec<f32>,
    pub tcp: Vec<f32>,
    pub net_util: Vec<f32>,
    pub last_seq: u64,
}

fn xpush(h: &mut Vec<f32>, v: f32) {
    if h.len() >= sampler::HIST {
        h.remove(0);
    }
    h.push(v);
}

pub const ID_EDIT: usize = 100;
pub const ID_HEDIT: usize = 101;
static mut EDIT_PROC: isize = 0;
static mut HEDIT_PROC: isize = 0;

impl App {
    pub fn new(s: Settings, ctl: Arc<Ctl>) -> App {
        let th = Theme::build(s.theme, s.accent, s.graph);
        let mut g = Gfx::new(detect_fonts());
        g.smooth = s.smooth_graphs;
        let mut tables: Vec<Table> = (0..N_TABLES).map(|i| Table::new(super::views::columns(i))).collect();
        super::views::init_tables(&mut tables, &s);
        let page = s.start_page.min(P_SETTINGS);
        App {
            hwnd: 0,
            th,
            g,
            bb: BackBuffer::new(),
            surface: Default::default(),
            snap: Arc::new(Snapshot::empty()),
            page,
            hits: Vec::new(),
            hover: Hit::None,
            hover_row: None,
            pressed: Hit::None,
            mouse: (0, 0),
            tables,
            dirty: [true; N_TABLES],
            focus_table: page_table(page),
            search: String::new(),
            typeahead: String::new(),
            typeahead_at: 0,
            baseline: None,
            install_status: None,
            install_busy: false,
            install_result: Default::default(),
            hide_after: 0,
            edit: 0,
            edit_rect: Rect::default(),
            hedit: 0,
            hedit_rect: Rect::default(),
            handle_search: String::new(),
            brush: 0,
            brush_color: 0,
            perf_sel: 1,
            perf_scroll: 0,
            rm_tab: 1,
            rm_collapsed: [[false, false, true, true], [false, false, false, false], [false, false, false, false], [false, false, false, false], [false, false, false, false]],
            rm_checked: HashSet::new(),
            rm_panel_scroll: 0,
            settings_scroll: 0,
            settings_h: 0,
            worker: Arc::new(Mutex::new(Worker { generation: 0, busy: false, handles: Vec::new(), modules: Vec::new() })),
            worker_gen: 0,
            is_admin: is_admin(),
            tracking: false,
            status_msg: None,
            startup: Vec::new(),
            startup_loaded: false,
            x_hist: XHist::default(),
            screenshot: None,
            nc_hover: false,
            cpu_logical: s.cpu_per_core,
            session_start: now_100ns(),
            gpu_sel: 0,
            gpu_list_scroll: 0,
            gpu_insp_scroll: 0,
            gpu_insp_h: 0,
            gpu_intro: Arc::new(std::collections::HashMap::new()),
            gpu_proc_hist: std::collections::HashMap::new(),
            gpu_hist_luid: 0,
            virt: Arc::new(crate::sys::virt::VirtProbe::default()),
            virt_items: Vec::new(),
            ctl,
            s,
        }
    }

    pub fn custom_frame(&self) -> bool {
        self.s.title == TitleStyle::Modern
    }

    pub fn scale(&self) -> f32 {
        self.g.scale
    }

    pub fn row_h(&self) -> i32 {
        let base = match self.s.density {
            Density::Compact => 22,
            Density::Normal => 28,
            Density::Comfortable => 34,
        };
        self.g.s(base)
    }

    pub fn invalidate(&self) {
        unsafe { InvalidateRect(self.hwnd, std::ptr::null(), 0) };
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some((msg.into(), unsafe { GetTickCount64() }));
        self.invalidate();
    }

    /// Only what the Control Panel's page has: the rest of the file is older than what is in memory.
    pub fn reload_settings(&mut self) {
        let n = Settings::load();
        let s = &mut self.s;
        let reframe = s.title != n.title || s.menu_bar != n.menu_bar;
        (s.theme, s.nav, s.title, s.graph, s.density, s.grouping) = (n.theme, n.nav, n.title, n.graph, n.density, n.grouping);
        (s.heatmap, s.smooth_graphs, s.menu_bar, s.status_bar) = (n.heatmap, n.smooth_graphs, n.menu_bar, n.status_bar);
        s.gpu = n.gpu;
        (s.start_page, s.interval_ms, s.always_on_top, s.minimize_on_use) = (n.start_page, n.interval_ms, n.always_on_top, n.minimize_on_use);
        (s.cpu_per_core, s.show_kernel, s.etw, s.collect_gpu) = (n.cpu_per_core, n.show_kernel, n.etw, n.collect_gpu);
        self.apply_settings(reframe);
    }

    pub fn apply_settings(&mut self, reframe: bool) {
        self.th = Theme::build(self.s.theme, self.s.accent, self.s.graph);
        self.g.smooth = self.s.smooth_graphs;
        self.ctl.interval_ms.store(self.s.interval_ms.max(250), Ordering::Relaxed);
        self.ctl.paused.store(self.s.interval_ms == 0, Ordering::Relaxed);
        self.ctl.want_gpu.store(self.s.collect_gpu, Ordering::Relaxed);
        self.ctl.want_etw.store(self.s.etw, Ordering::Relaxed);
        self.ctl.wake();
        unsafe {
            let dark: i32 = self.th.dark as i32;
            DwmSetWindowAttribute(self.hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const i32 as *const _, 4);
            set_app_dark_mode(self.th.dark);
            SetWindowPos(self.hwnd, if self.s.always_on_top { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            if reframe {
                SetWindowPos(self.hwnd, 0, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
            }
            if self.brush != 0 {
                DeleteObject(self.brush);
                self.brush = 0;
            }
            for e in [self.edit, self.hedit] {
                if e != 0 {
                    SendMessageW(e, WM_SETFONT, self.g.hfont(F_UI) as usize, 1);
                    let theme = wz(if self.th.dark { "DarkMode_CFD" } else { "CFD" });
                    SetWindowTheme(e, theme.as_ptr(), std::ptr::null());
                }
            }
        }
        let grouping_tree = self.s.grouping == Grouping::Tree;
        if self.tables[T_PROC].default_expanded != grouping_tree {
            self.tables[T_PROC].default_expanded = grouping_tree;
            self.tables[T_PROC].toggled.clear();
        }
        self.dirty = [true; N_TABLES];
        self.s.save();
        self.invalidate();
    }

    // -----------------------------------------------------------------------------------------
    // Snapshot handling
    // -----------------------------------------------------------------------------------------

    pub fn on_snapshot(&mut self) {
        let Some(s) = self.ctl.take() else { return };
        if s.seq == self.snap.seq {
            return;
        }
        self.snap = s;
        // derived histories for Resource Monitor graphs
        let sn = self.snap.clone();
        if sn.seq != self.x_hist.last_seq {
            self.x_hist.last_seq = sn.seq;
            let svc_pids: HashSet<u32> = sn.services.iter().filter(|s| s.pid != 0).map(|s| s.pid).collect();
            let svc_cpu: f32 = sn.procs.iter().filter(|p| svc_pids.contains(&p.pid)).map(|p| p.cpu).sum();
            xpush(&mut self.x_hist.svc_cpu, svc_cpu.min(100.0));
            let db: f64 = sn.disks.iter().map(|d| d.read + d.write).sum();
            xpush(&mut self.x_hist.disk_bytes, db as f32);
            xpush(&mut self.x_hist.net_bits, sn.net_total_bps as f32);
            xpush(&mut self.x_hist.hard_faults, sn.mem.hard_faults as f32);
            xpush(&mut self.x_hist.tcp, sn.conns.iter().filter(|c| c.tcp).count() as f32);
            let speed: f64 = sn.nets.iter().map(|n| n.st.link_speed as f64).sum();
            xpush(&mut self.x_hist.net_util, if speed > 0.0 { (sn.net_total_bps / speed * 100.0) as f32 } else { 0.0 });
        }
        self.gpu_feed();
        if self.hide_after > 0 {
            self.hide_after -= 1;
            if self.hide_after == 0 && self.baseline.is_none() {
                self.toggle_hide_current();
            }
        }
        self.dirty = [true; N_TABLES];
        if let Some((_, t)) = &self.status_msg {
            if unsafe { GetTickCount64() } - t > 6000 {
                self.status_msg = None;
            }
        }
        self.update_wants();
        self.invalidate();
    }

    pub fn update_wants(&self) {
        let p = self.page;
        self.ctl.want_services.store(p == P_SERVICES || p == P_RESMON || p == P_PROCESSES, Ordering::Relaxed);
        self.ctl.want_conns.store(p == P_RESMON, Ordering::Relaxed);
        let d = &self.tables[T_DETAILS];
        let gui = p == P_DETAILS && d.visible.iter().any(|&c| d.cols[c].id == 19 || d.cols[c].id == 20);
        self.ctl.want_gui.store(gui, Ordering::Relaxed);
        self.ctl.intro.active.store(p == P_GPU, Ordering::Relaxed);
        self.ctl.virt.active.store(p == P_VIRT || p == P_PROCESSES, Ordering::Relaxed);
        self.ctl.virt.fast.store(p == P_VIRT, Ordering::Relaxed);
        self.ctl.virt.probe_guests.store(self.s.virt_probe, Ordering::Relaxed);
    }

    pub fn set_page(&mut self, p: usize) {
        if p == self.page {
            return;
        }
        if p == P_SETTINGS {
            self.install_status = None; // re-read when shown
        }
        self.page = p;
        self.focus_table = page_table(p);
        if p == P_STARTUP && !self.startup_loaded {
            self.reload_startup();
        }
        self.update_wants();
        self.ctl.wake();
        self.invalidate();
    }

    pub fn reload_startup(&mut self) {
        let mut cache = crate::sys::procs::StaticCache::new(self.g.s(16));
        self.startup = crate::sys::admin::startup_items(&mut cache);
        self.startup_loaded = true;
        self.dirty[T_STARTUP] = true;
    }

    // -----------------------------------------------------------------------------------------
    // Painting
    // -----------------------------------------------------------------------------------------

    pub fn paint(&mut self, dc: HDC) {
        let mut cr = Rect::default();
        unsafe { GetClientRect(self.hwnd, &mut cr) };
        let (w, h) = (cr.w().max(1), cr.h().max(1));
        // with the graphics card, if the user chose it
        if let Some(gpu) = self.surface.begin(dc, w, h) {
            self.g.begin(gpu);
            self.hits.clear();
            self.render(rc(0, 0, w, h));
            self.surface.end(&[0, 0, w, h]);
            return;
        }
        self.bb.ensure(dc, w, h);
        self.g.begin(self.bb.dc);
        self.hits.clear();
        self.render(rc(0, 0, w, h));
        unsafe { BitBlt(dc, 0, 0, w, h, self.bb.dc, 0, 0, SRCCOPY) };
    }

    pub fn hit(&mut self, r: Rect, h: Hit) {
        self.hits.push((r, h));
    }

    fn render(&mut self, full: Rect) {
        let th = self.th.clone();
        self.g.fill(full, th.bg);
        let mut r = full;
        let mut edit_target = Rect::default();

        // ---- title bar ----
        if self.custom_frame() {
            let tb_h = self.g.s(if self.s.nav == NavStyle::Sidebar { 48 } else { 40 });
            let tb = rc(r.left, r.top, r.right, r.top + tb_h);
            edit_target = self.draw_titlebar(tb);
            r.top = tb.bottom;
        }
        // ---- menu bar ----
        if self.s.menu_bar {
            let mb = rc(r.left, r.top, r.right, r.top + self.g.s(26));
            self.draw_menubar(mb);
            r.top = mb.bottom;
        }
        // ---- status bar ----
        if self.s.status_bar {
            let sb = rc(r.left, r.bottom - self.g.s(26), r.right, r.bottom);
            self.draw_statusbar(sb);
            r.bottom = sb.top;
        }
        // ---- navigation ----
        let content;
        if self.s.nav == NavStyle::Sidebar {
            let sw = self.g.s(if self.s.sidebar_collapsed { 48 } else { 220 });
            let side = rc(r.left, r.top, r.left + sw, r.bottom);
            self.draw_sidebar(side);
            content = rc(side.right, r.top, r.right, r.bottom);
            // content panel with a rounded top-left corner (Windows 11 style)
            if !th.classic {
                let radius = self.g.s(8);
                let n0 = self.g.clip(content);
                self.g.round_rect(rc(content.left, content.top, content.right + radius * 2, content.bottom + radius * 2), radius, th.content, Some(th.content_border));
                self.g.unclip(n0);
            } else {
                self.g.fill(content, th.content);
                self.g.frame(content, th.content_border);
            }
        } else {
            let tabs_h = self.g.s(30);
            let tabs = rc(r.left, r.top, r.right, r.top + tabs_h);
            self.draw_tabs(tabs);
            content = rc(r.left, tabs.bottom, r.right, r.bottom);
            self.g.fill(content, th.content);
        }

        // ---- page header / command bar ----
        let header_h = self.g.s(if self.s.nav == NavStyle::Sidebar { 52 } else { 40 });
        let header = rc(content.left + 1, content.top + 1, content.right, content.top + header_h);
        let search_in_header = !self.custom_frame();
        let er = self.draw_page_header(header, search_in_header);
        if search_in_header {
            edit_target = er;
        }
        self.g.hline(content.left + 1, content.right, header.bottom, th.grid);
        let body = rc(content.left + 1, header.bottom + 1, content.right - 1, content.bottom - 1);

        // ---- page body ----
        let mut hedit_target = Rect::default();
        match self.page {
            P_PROCESSES | P_DETAILS | P_SERVICES | P_STARTUP | P_USERS | P_HISTORY => self.draw_table_page(body),
            P_PERF => self.draw_perf(body),
            P_GPU => self.draw_gpu(body),
            P_VIRT => self.draw_virt(body),
            P_RESMON => hedit_target = self.draw_resmon(body),
            P_SETTINGS => self.draw_settings(body),
            _ => {}
        }
        self.draw_typeahead();
        self.place_edit(self.edit, &mut self.edit_rect.clone(), edit_target, true);
        self.edit_rect = edit_target;
        self.place_edit(self.hedit, &mut self.hedit_rect.clone(), hedit_target, false);
        self.hedit_rect = hedit_target;
    }

    fn place_edit(&self, edit: HWND, _old: &mut Rect, target: Rect, _main: bool) {
        if edit == 0 {
            return;
        }
        unsafe {
            if target.is_empty_rect() {
                if IsWindowVisible(edit) != 0 {
                    ShowWindow(edit, SW_HIDE);
                }
                return;
            }
            let mut cur = Rect::default();
            GetWindowRect(edit, &mut cur);
            let mut p = POINT { x: cur.left, y: cur.top };
            ScreenToClient(self.hwnd, &mut p);
            let want = target;
            if p.x != want.left || p.y != want.top || cur.w() != want.w() || cur.h() != want.h() {
                MoveWindow(edit, want.left, want.top, want.w(), want.h(), 1);
            }
            if IsWindowVisible(edit) == 0 {
                ShowWindow(edit, SW_SHOW);
            }
        }
    }

    /// Draws a rounded search field frame and returns the rect for the EDIT child.
    pub fn draw_search_frame(&mut self, r: Rect, focused: bool) -> Rect {
        let th = &self.th;
        let radius = if th.classic { 0 } else { self.g.s(4) };
        self.g.round_rect(r, radius, th.input_bg, Some(if focused { th.accent } else { th.input_border }));
        if focused && !th.classic {
            self.g.fill(rc(r.left + radius, r.bottom - 2, r.right - radius, r.bottom), th.accent);
        }
        let ir = rwh(r.left + self.g.s(8), r.top, self.g.s(20), r.h());
        self.g.icon_glyph(ir, '\u{E721}', 12, th.text2);
        let eh = self.g.s(18);
        let er = rc(r.left + self.g.s(34), r.top + (r.h() - eh) / 2, r.right - self.g.s(8), r.top + (r.h() - eh) / 2 + eh);
        self.hit(r, Hit::SearchBox);
        er
    }

    fn draw_titlebar(&mut self, r: Rect) -> Rect {
        let th = self.th.clone();
        self.g.fill(r, th.bg);
        self.hit(r, Hit::Caption);
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let mut x = r.left + s(16);
        // app icon
        let icon = app_icon(self.g.s(16));
        self.g.draw_icon(icon, x, r.top + (r.h() - s(16)) / 2, s(16));
        x += s(16) + s(12);
        let title = if self.is_admin { "Rusty Task Manager (Administrator)" } else { "Rusty Task Manager" };
        self.g.text(rc(x, r.top, x + s(260), r.bottom), title, F_SMALL, th.text, AL_LEFT);
        // caption buttons
        let bw = s(46);
        let close = rc(r.right - bw, r.top, r.right, r.top + s(32).min(r.h()));
        let max = rc(close.left - bw, close.top, close.left, close.bottom);
        let min = rc(max.left - bw, close.top, max.left, close.bottom);
        let maximized = unsafe { IsZoomed(self.hwnd) } != 0;
        for (br, h, glyph) in [(min, Hit::Min, '\u{E921}'), (max, Hit::Max, if maximized { '\u{E923}' } else { '\u{E922}' }), (close, Hit::Close, '\u{E8BB}')] {
            let hov = self.hover == h || (h == Hit::Max && self.nc_hover);
            let col = if hov {
                if h == Hit::Close {
                    rgb(196, 43, 28)
                } else {
                    th.hover
                }
            } else {
                th.bg
            };
            self.g.fill(br, col);
            let fg = if hov && h == Hit::Close { 0xffffff } else { th.text };
            self.g.icon_glyph(br, glyph, 10, fg);
            self.hit(br, h);
        }
        // search box centred
        let sw = s(560).min(r.w() - s(700)).max(s(200));
        let sx = r.left + (r.w() - sw) / 2;
        let sr = rc(sx, r.top + (r.h() - s(32)) / 2, sx + sw, r.top + (r.h() - s(32)) / 2 + s(32));
        let focused = unsafe { GetFocus() } == self.edit && self.edit != 0;
        self.draw_search_frame(sr, focused)
    }

    fn draw_menubar(&mut self, r: Rect) {
        let th = self.th.clone();
        self.g.fill(r, if th.classic { rgb(255, 255, 255) } else { th.bg });
        let mut x = r.left + self.g.s(6);
        for (i, name) in [tr!("File"), tr!("Options"), tr!("View"), tr!("Help")].iter().enumerate() {
            let w = self.g.text_width(name, F_UI) + self.g.s(16);
            let br = rc(x, r.top + self.g.s(2), x + w, r.bottom - self.g.s(2));
            if self.hover == Hit::Menu(i) {
                self.g.round_rect(br, if th.classic { 0 } else { self.g.s(4) }, th.hover, None);
            }
            self.g.text(br, name, F_UI, th.text, AL_CENTER);
            self.hit(br, Hit::Menu(i));
            x += w;
        }
        if th.classic {
            self.g.hline(r.left, r.right, r.bottom - 1, rgb(230, 230, 230));
        }
    }

    fn draw_statusbar(&mut self, r: Rect) {
        let th = self.th.clone();
        self.g.fill(r, th.status_bg);
        self.g.hline(r.left, r.right, r.top, th.content_border);
        let sn = self.snap.clone();
        let mem_pct = sn.mem.used_pct();
        let mut parts = vec![
            tf!("Processes: {0}", sn.procs.len().saturating_sub(1)),
            tf!("CPU Usage: {0}%", format!("{:.0}", sn.cpu.total)),
            tf!("Physical Memory: {0}%", format!("{:.0}", mem_pct)),
            tf!("Up time: {0}", fmt_uptime_ms(sn.uptime_ms)),
        ];
        if let Some((m, _)) = &self.status_msg {
            parts.push(m.clone());
        } else {
            parts.push(if sn.etw_running { tr!("Kernel trace: active").into() } else if self.is_admin { tr!("Kernel trace: off").into() } else { tr!("Not elevated").into() });
        }
        let mut x = r.left + self.g.s(8);
        for (i, p) in parts.iter().enumerate() {
            let w = self.g.text_width(p, F_UI) + self.g.s(24);
            self.g.text(rc(x, r.top, x + w, r.bottom), p, F_UI, th.text, AL_LEFT);
            x += w;
            if i + 1 < parts.len() {
                self.g.vline(x - self.g.s(12), r.top + self.g.s(5), r.bottom - self.g.s(5), th.content_border);
            }
        }
        // classic "End task" button in the status bar for the process pages
        if matches!(self.page, P_PROCESSES | P_DETAILS) && self.s.nav == NavStyle::Tabs {
            let bw = self.g.s(90);
            let br = rc(r.right - bw - self.g.s(8), r.top + self.g.s(2), r.right - self.g.s(8), r.bottom - self.g.s(2));
            let enabled = self.selection_pids().iter().any(|&p| p != 0);
            self.draw_button(br, tr!("End task"), None, Hit::Cmd(Cmd::EndTask), enabled, true);
        }
    }

    pub fn draw_button(&mut self, r: Rect, label: &str, glyph: Option<char>, hit: Hit, enabled: bool, bordered: bool) {
        let th = self.th.clone();
        let hov = self.hover == hit && enabled;
        let radius = if th.classic { self.g.s(2) } else { self.g.s(4) };
        if bordered {
            let bg = if th.classic {
                if hov {
                    rgb(229, 241, 251)
                } else {
                    rgb(225, 225, 225)
                }
            } else if hov {
                th.pressed
            } else {
                th.hover
            };
            self.g.round_rect(r, radius, bg, Some(if th.classic { if hov { rgb(0, 120, 215) } else { rgb(173, 173, 173) } } else { th.content_border }));
        } else if hov {
            self.g.round_rect(r, radius, th.hover, None);
        }
        let fg = if enabled { th.text } else { th.text3 };
        let mut x = r.left + self.g.s(10);
        if let Some(gl) = glyph {
            self.g.icon_glyph(rwh(x, r.top, self.g.s(18), r.h()), gl, 14, fg);
            x += self.g.s(26);
        }
        if glyph.is_some() {
            self.g.text(rc(x, r.top, r.right, r.bottom), label, F_UI, fg, AL_LEFT);
        } else {
            self.g.text(r, label, F_UI, fg, AL_CENTER);
        }
        if enabled {
            self.hit(r, hit);
        }
    }

    pub fn button_width(&self, label: &str, glyph: bool) -> i32 {
        self.g.text_width(label, F_UI) + self.g.s(if glyph { 46 } else { 24 })
    }

    fn draw_sidebar(&mut self, r: Rect) {
        let th = self.th.clone();
        self.g.fill(r, th.bg);
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let collapsed = self.s.sidebar_collapsed;
        let item_h = s(40);
        let mut y = r.top + s(4);
        // hamburger
        let hb = rc(r.left + s(4), y, r.left + s(44), y + item_h);
        if self.hover == Hit::Hamburger {
            self.g.round_rect(hb, s(4), th.hover, None);
        }
        self.g.icon_glyph(hb, '\u{E700}', 16, th.text);
        self.hit(hb, Hit::Hamburger);
        y += item_h + s(4);
        let draw_item = |app: &mut App, i: usize, y: i32| {
            let ir = rc(r.left + s(4), y, r.right - s(4), y + item_h - s(2));
            let sel = app.page == i;
            let hov = app.hover == Hit::Nav(i);
            if sel || hov {
                app.g.round_rect(ir, s(4), if sel { th.selected } else { th.hover }, None);
            }
            if sel {
                app.g.round_rect(rc(ir.left, ir.top + s(10), ir.left + s(3), ir.bottom - s(10)), s(1), th.accent, None);
            }
            let (name, glyph) = PAGES[i];
            app.g.icon_glyph(rwh(ir.left + s(4), ir.top, s(32), ir.h()), glyph, 16, th.text);
            if !collapsed {
                app.g.text(rc(ir.left + s(46), ir.top, ir.right, ir.bottom), name, F_UI, th.text, AL_LEFT);
            }
            app.hit(ir, Hit::Nav(i));
        };
        for i in 0..P_SETTINGS {
            draw_item(self, i, y);
            y += item_h;
        }
        draw_item(self, P_SETTINGS, r.bottom - item_h - s(8));
    }

    fn draw_tabs(&mut self, r: Rect) {
        let th = self.th.clone();
        self.g.fill(r, th.tab_bg);
        let mut x = r.left + self.g.s(4);
        let names: Vec<&str> = (0..PAGES.len()).map(|i| if i == P_STARTUP { tr!("Startup") } else { PAGES[i].0 }).collect();
        for (i, name) in names.iter().enumerate() {
            let w = self.g.text_width(name, F_UI) + self.g.s(20);
            let sel = self.page == i;
            let tr = rc(x, r.top + if sel { self.g.s(2) } else { self.g.s(4) }, x + w, r.bottom + if sel { 1 } else { 0 });
            if th.classic {
                let bg = if sel {
                    th.tab_active
                } else if self.hover == Hit::Tab(i) {
                    rgb(216, 234, 249)
                } else {
                    rgb(240, 240, 240)
                };
                self.g.fill(tr, bg);
                self.g.frame(rc(tr.left, tr.top, tr.right, tr.bottom + 1), th.tab_border);
                if sel {
                    self.g.fill(rc(tr.left + 1, tr.bottom - 1, tr.right - 1, tr.bottom + 1), th.tab_active);
                }
            } else {
                if sel || self.hover == Hit::Tab(i) {
                    self.g.round_rect(rc(tr.left, tr.top, tr.right, tr.bottom - self.g.s(2)), self.g.s(4), if sel { th.content } else { th.hover }, None);
                }
                if sel {
                    self.g.round_rect(rc(tr.left + self.g.s(8), tr.bottom - self.g.s(4), tr.right - self.g.s(8), tr.bottom - self.g.s(1)), self.g.s(1), th.accent, None);
                }
            }
            self.g.text(tr, name, F_UI, th.text, AL_CENTER);
            self.hit(tr, Hit::Tab(i));
            x += w + if th.classic { 0 } else { self.g.s(2) };
        }
        if th.classic {
            self.g.hline(r.left, r.right, r.bottom, th.tab_border);
        }
    }

    /// Returns the rect where the search EDIT should go (if `with_search`).
    fn draw_page_header(&mut self, r: Rect, with_search: bool) -> Rect {
        let th = self.th.clone();
        self.g.fill(r, th.content);
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let mut left = r.left + s(16);
        if self.s.nav == NavStyle::Sidebar {
            let title = PAGES[self.page].0;
            self.g.text(rc(left, r.top, left + s(220), r.bottom), title, F_TITLE, th.text, AL_LEFT);
            left += self.g.text_width(title, F_TITLE) + s(24);
        }
        let buttons = self.toolbar();
        let bh = s(32);
        let by = r.top + (r.h() - bh) / 2;
        let mut x = r.right - s(12);
        let mut rects = Vec::new();
        for (label, glyph, cmd, enabled) in buttons.iter().rev() {
            let w = if label.is_empty() { s(36) } else { self.button_width(label, glyph.is_some()) };
            let br = rc(x - w, by, x, by + bh);
            rects.push((br, *label, *glyph, *cmd, *enabled));
            x -= w + s(4);
        }
        for (br, label, glyph, cmd, enabled) in rects.into_iter().rev() {
            if label.is_empty() {
                let hov = self.hover == Hit::Cmd(cmd);
                if hov {
                    self.g.round_rect(br, s(4), th.hover, None);
                }
                self.g.icon_glyph(br, glyph.unwrap_or('\u{E712}'), 14, th.text);
                self.hit(br, Hit::Cmd(cmd));
            } else {
                self.draw_button(br, label, glyph, Hit::Cmd(cmd), enabled, th.classic);
            }
        }
        // Processes: 3-way grouping toggle (By type / Tree / Flat) just left of "Run new task".
        // Shares option id 15 with the Settings page, so both stay in sync and it is persisted.
        if self.page == P_PROCESSES {
            x = self.draw_grouping_toggle(x - s(8), by, bh) - s(4);
        }
        if with_search {
            let sw = (x - left - s(16)).min(s(360));
            if sw > s(120) {
                let sr = rc(left, by, left + sw, by + bh);
                let focused = unsafe { GetFocus() } == self.edit && self.edit != 0;
                return self.draw_search_frame(sr, focused);
            }
        }
        Rect::default()
    }

    /// Segmented "By type | Tree | Flat" control whose right edge is `right`; returns its left edge.
    fn draw_grouping_toggle(&mut self, right: i32, top: i32, h: i32) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let opts: [(&str, char); 3] = [(tr!("By type"), '\u{E8FD}'), (tr!("Tree"), '\u{E71D}'), (tr!("Flat"), '\u{E8A4}')];
        let cur = match self.s.grouping {
            Grouping::ByType => 0,
            Grouping::Tree => 1,
            Grouping::Flat => 2,
        };
        let glyph_w = s(20);
        let widths: Vec<i32> = opts.iter().map(|(l, _)| self.g.text_width(l, F_UI) + glyph_w + s(18)).collect();
        let total: i32 = widths.iter().sum();
        let left = right - total;
        let outer = rc(left, top, right, top + h);
        let inner_pad = s(2);
        if th.classic {
            self.g.fill(outer, th.content);
            self.g.frame(outer, rgb(173, 173, 173));
        } else {
            self.g.round_rect(outer, s(5), th.input_bg, Some(th.input_border));
        }
        let mut x = left;
        for (i, (label, glyph)) in opts.iter().enumerate() {
            let seg = rc(x, top, x + widths[i], top + h);
            let hit = Hit::Opt(15, i as i32);
            let sel = cur == i;
            let hov = self.hover == hit;
            let inner = seg.inset(inner_pad, inner_pad);
            let fg = if sel {
                if th.classic {
                    self.g.fill(inner, rgb(204, 228, 247));
                    self.g.frame(inner, rgb(0, 120, 215));
                    th.text
                } else {
                    self.g.round_rect(inner, s(4), th.accent, None);
                    th.accent_text
                }
            } else {
                if hov {
                    if th.classic {
                        self.g.fill(inner, rgb(229, 241, 251));
                    } else {
                        self.g.round_rect(inner, s(4), th.hover, None);
                    }
                }
                th.text
            };
            // separator between unselected neighbours
            if i > 0 && !sel && cur != i - 1 {
                self.g.vline(seg.left, top + s(8), top + h - s(8), th.grid);
            }
            let content_w = glyph_w + self.g.text_width(label, F_UI);
            let cx = seg.left + (seg.w() - content_w) / 2;
            self.g.icon_glyph(rc(cx, top, cx + glyph_w - s(4), top + h), *glyph, 12, fg);
            self.g.text(rc(cx + glyph_w, top, seg.right, top + h), label, F_UI, fg, AL_LEFT);
            self.hit(seg, hit);
            x += widths[i];
        }
        left
    }

    fn toolbar(&self) -> Vec<(&'static str, Option<char>, Cmd, bool)> {
        let sel = !self.selection_pids().is_empty();
        let run = (tr!("Run new task"), Some('\u{ECC8}'), Cmd::RunTask, true);
        let more = ("", Some('\u{E712}'), Cmd::More, true);
        let mut v = match self.page {
            P_PROCESSES | P_DETAILS => vec![
                run,
                if self.baseline.is_some() { (tr!("Show all"), Some('\u{E7B3}'), Cmd::HideCurrent, true) } else { (tr!("Hide current"), Some('\u{ED1A}'), Cmd::HideCurrent, true) },
                (tr!("End task"), Some('\u{E733}'), Cmd::EndTask, sel),
                (tr!("Efficiency mode"), Some('\u{EC0A}'), Cmd::Efficiency, sel),
            ],
            P_PERF => vec![
                run,
                (if self.s.perf_show_veth { tr!("Hide vEthernets") } else { tr!("Show vEthernets") }, Some('\u{E839}'), Cmd::PerfVeth, true),
                (if self.s.perf_show_removable { tr!("Hide removable disks") } else { tr!("Show removable disks") }, Some('\u{E88E}'), Cmd::PerfRemovable, true),
                (tr!("Resource Monitor"), Some('\u{E9D9}'), Cmd::OpenResmon, true),
            ],
            P_VIRT => self.virt_toolbar(),
            P_GPU => {
                let chart = super::gpu_page::CHARTS.get(self.s.gpu_chart as usize).map(|c| c.0).unwrap_or(tr!("All charts"));
                vec![
                    (tr!("End task"), Some('\u{E733}'), Cmd::EndTask, sel),
                    (if self.s.gpu_all { tr!("All processes") } else { tr!("Active processes") }, Some('\u{E71C}'), Cmd::GpuAll, true),
                    (chart, Some('\u{E9D2}'), Cmd::GpuCharts, true),
                    (if self.s.gpu_full { tr!("Full diagnostics") } else { tr!("Slim") }, Some('\u{E9E9}'), Cmd::GpuDetail, true),
                    (tr!("Copy report"), Some('\u{E8C8}'), Cmd::GpuReport, true),
                ]
            }
            P_HISTORY => vec![run, (tr!("Delete usage history"), Some('\u{E74D}'), Cmd::ClearHistory, true)],
            P_STARTUP => {
                let item = self.selected_startup();
                vec![
                    run,
                    (tr!("Enable"), Some('\u{E73E}'), Cmd::StartupEnable, item.map(|i| !i.enabled).unwrap_or(false)),
                    (tr!("Disable"), Some('\u{E711}'), Cmd::StartupDisable, item.map(|i| i.enabled).unwrap_or(false)),
                    (tr!("Properties"), Some('\u{E946}'), Cmd::Properties, item.is_some()),
                ]
            }
            P_USERS => {
                let u = self.tables[T_USERS].selected_row().map(|r| r.depth == 0).unwrap_or(false);
                vec![run, (tr!("Disconnect"), Some('\u{E8CD}'), Cmd::UserDisconnect, u), (tr!("Sign off"), Some('\u{E7E8}'), Cmd::UserSignOff, u)]
            }
            P_SERVICES => {
                let st = self.selected_service().map(|s| s.state).unwrap_or(0);
                vec![
                    run,
                    (tr!("Start"), Some('\u{E768}'), Cmd::SvcStart, st == SERVICE_STOPPED),
                    (tr!("Stop"), Some('\u{E71A}'), Cmd::SvcStop, st == SERVICE_RUNNING),
                    (tr!("Restart"), Some('\u{E72C}'), Cmd::SvcRestart, st == SERVICE_RUNNING),
                    (tr!("Open Services"), Some('\u{E8A7}'), Cmd::OpenServices, true),
                ]
            }
            P_RESMON => {
                let mut v = vec![run, (tr!("End process"), Some('\u{E733}'), Cmd::EndTask, sel), (tr!("Suspend"), Some('\u{E769}'), Cmd::Suspend, sel), (tr!("Resume"), Some('\u{E768}'), Cmd::Resume, sel)];
                if !self.is_admin {
                    v.push((tr!("Restart as administrator"), Some('\u{EA18}'), Cmd::RunAsAdmin, true));
                }
                v
            }
            P_SETTINGS => vec![(tr!("Reset to defaults"), Some('\u{E777}'), Cmd::ResetSettings, true)],
            _ => vec![run],
        };
        if self.page != P_SETTINGS {
            v.push(more);
        }
        v
    }

    // -----------------------------------------------------------------------------------------
    // Input
    // -----------------------------------------------------------------------------------------

    pub fn hit_at(&self, x: i32, y: i32) -> Hit {
        for (r, h) in self.hits.iter().rev() {
            if r.contains(x, y) {
                return *h;
            }
        }
        Hit::None
    }

    pub fn table_for_hit(&self, h: Hit) -> Option<usize> {
        if let Hit::Table(t) = h {
            Some(t)
        } else {
            None
        }
    }

    pub fn on_mouse_move(&mut self, x: i32, y: i32) {
        self.mouse = (x, y);
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe { TrackMouseEvent(&mut tme) };
            self.tracking = true;
        }
        // active drags
        if let Some(t) = self.dragging_table() {
            if drag_table(&self.g, &mut self.tables[t], x, y) {
                self.invalidate();
            }
            return;
        }
        let h = self.hit_at(x, y);
        let mut row_hover = None;
        if let Hit::Table(t) = h {
            if let TableHit::Row(i) | TableHit::Expander(i) | TableHit::Check(i) = hit_table(&self.g, &self.tables[t], x, y) {
                row_hover = Some((t, i));
            }
        }
        if h != self.hover || row_hover != self.hover_row {
            self.hover = h;
            self.hover_row = row_hover;
            self.invalidate();
        }
        if self.nc_hover {
            self.nc_hover = false;
            self.invalidate();
        }
    }

    fn dragging_table(&self) -> Option<usize> {
        self.tables.iter().position(|t| t.drag != Drag::None)
    }

    pub fn on_mouse_leave(&mut self) {
        self.tracking = false;
        if self.hover != Hit::None || self.hover_row.is_some() {
            self.hover = Hit::None;
            self.hover_row = None;
            self.invalidate();
        }
    }

    pub fn on_lbutton_down(&mut self, x: i32, y: i32, dbl: bool) {
        let h = self.hit_at(x, y);
        self.pressed = h;
        if h != Hit::SearchBox && unsafe { GetFocus() } != self.hwnd {
            unsafe { SetFocus(self.hwnd) };
        }
        match h {
            Hit::Table(t) => {
                self.focus_table = t;
                let th = hit_table(&self.g, &self.tables[t], x, y);
                match th {
                    TableHit::Resize(c) => {
                        self.tables[t].drag = Drag::Resize { col: c, start_x: x, start_w: self.tables[t].widths[c] };
                        unsafe { SetCapture(self.hwnd) };
                    }
                    TableHit::Header(c) => {
                        self.tables[t].set_sort(c);
                        self.dirty[t] = true;
                    }
                    TableHit::VBar => {
                        let tb = &mut self.tables[t];
                        if tb.vthumb.contains(x, y) {
                            tb.drag = Drag::VThumb { start_y: y, start_scroll: tb.scroll };
                            unsafe { SetCapture(self.hwnd) };
                        } else {
                            let page = tb.visible_rows();
                            tb.scroll_by(if y < tb.vthumb.top { -page } else { page });
                        }
                    }
                    TableHit::HBar => {
                        let tb = &mut self.tables[t];
                        if tb.hthumb.contains(x, y) {
                            tb.drag = Drag::HThumb { start_x: x, start_scroll: tb.hscroll };
                            unsafe { SetCapture(self.hwnd) };
                        } else {
                            let w = tb.body.w();
                            tb.hscroll = (tb.hscroll + if x < tb.hthumb.left { -w } else { w }).max(0);
                        }
                    }
                    TableHit::Expander(i) => {
                        let key = self.tables[t].rows[i].key;
                        self.tables[t].selected = Some(key);
                        self.tables[t].toggle(key);
                        self.dirty[t] = true;
                    }
                    TableHit::Check(i) => {
                        let key = self.tables[t].rows[i].key;
                        self.toggle_check(key as u32);
                    }
                    TableHit::Row(i) => {
                        let row = &self.tables[t].rows[i];
                        if row.kind == RowKind::Normal {
                            let key = row.key;
                            let expandable = row.expandable;
                            self.tables[t].selected = Some(key);
                            if dbl && expandable {
                                self.tables[t].toggle(key);
                                self.dirty[t] = true;
                            } else if dbl {
                                self.on_row_activate(t);
                            }
                        }
                    }
                    TableHit::None => {}
                }
                self.invalidate();
            }
            Hit::PerfItem(i) => {
                self.perf_sel = i;
                self.invalidate();
            }
            Hit::GpuItem(i) => {
                if self.gpu_sel != i {
                    self.gpu_sel = i;
                    self.tables[T_GPU].selected = None;
                    self.gpu_insp_scroll = 0;
                    self.dirty[T_GPU] = true;
                }
                self.invalidate();
            }
            Hit::GpuChart(k) => {
                // click a chart to focus it, click again to return to all charts
                self.s.gpu_chart = if self.s.gpu_chart == k { 0 } else { k };
                self.s.save();
                self.invalidate();
            }
            Hit::RmTab(i) => {
                self.rm_tab = i;
                self.focus_table = match i {
                    0 | 1 => RM_CPU,
                    2 => RM_MEM,
                    3 => RM_DISK,
                    _ => RM_NET,
                };
                self.invalidate();
            }
            Hit::RmSection(i) => {
                let c = &mut self.rm_collapsed[self.rm_tab][i];
                *c = !*c;
                self.invalidate();
            }
            Hit::RmPanel => {
                self.s.resmon_graphs = !self.s.resmon_graphs;
                self.s.save();
                self.invalidate();
            }
            Hit::Caption if dbl => {}
            _ => self.invalidate(),
        }
    }

    pub fn on_lbutton_up(&mut self, x: i32, y: i32) {
        if let Some(t) = self.dragging_table() {
            let was_resize = matches!(self.tables[t].drag, Drag::Resize { .. });
            self.tables[t].drag = Drag::None;
            unsafe { ReleaseCapture() };
            if was_resize {
                self.save_columns();
            }
            return;
        }
        let h = self.hit_at(x, y);
        let pressed = self.pressed;
        self.pressed = Hit::None;
        if h != pressed {
            return;
        }
        match h {
            Hit::Min => unsafe {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            },
            Hit::Max => self.toggle_max(),
            Hit::Close => unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            Hit::Hamburger => {
                self.s.sidebar_collapsed = !self.s.sidebar_collapsed;
                self.s.save();
                self.invalidate();
            }
            Hit::Nav(i) | Hit::Tab(i) => self.set_page(i),
            Hit::Menu(i) => self.show_menu(i, None),
            Hit::Cmd(c) => self.run_cmd(c),
            Hit::Opt(id, v) => self.set_option(id, v),
            Hit::Preset(p) => {
                self.s.apply_preset(p);
                self.apply_settings(true);
            }
            Hit::SearchBox => unsafe {
                SetFocus(self.edit);
            },
            _ => {}
        }
    }

    pub fn toggle_max(&self) {
        unsafe {
            ShowWindow(self.hwnd, if IsZoomed(self.hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE });
        }
    }

    pub fn on_rbutton_up(&mut self, x: i32, y: i32) {
        let h = self.hit_at(x, y);
        match h {
            Hit::Table(t) => match hit_table(&self.g, &self.tables[t], x, y) {
                TableHit::Header(_) | TableHit::Resize(_) => self.column_menu(t),
                TableHit::Row(i) | TableHit::Expander(i) | TableHit::Check(i) => {
                    if self.tables[t].rows[i].kind == RowKind::Normal {
                        self.tables[t].selected = Some(self.tables[t].rows[i].key);
                        self.focus_table = t;
                        self.invalidate();
                        self.row_menu(t);
                    }
                }
                _ => {}
            },
            Hit::PerfGraph | Hit::PerfItem(_) => self.run_cmd(Cmd::CpuGraphMenu),
            _ => {}
        }
    }

    pub fn on_wheel(&mut self, x: i32, y: i32, delta: i32, horizontal: bool) {
        let h = self.hit_at(x, y);
        let shift = unsafe { GetKeyState(VK_SHIFT) } < 0;
        let notches = delta as f32 / 120.0;
        match h {
            Hit::Table(t) => {
                let tb = &mut self.tables[t];
                if horizontal || shift {
                    tb.hscroll = (tb.hscroll + (notches * self.g.s(60) as f32) as i32 * if horizontal { 1 } else { -1 }).max(0);
                } else {
                    tb.scroll_by(-(notches * 3.0).round() as i32);
                }
            }
            Hit::SettingsArea | Hit::Opt(..) | Hit::Preset(_) if self.page == P_SETTINGS => {
                self.settings_scroll = (self.settings_scroll - (notches * self.g.s(80) as f32) as i32).clamp(0, self.settings_h.max(0));
            }
            Hit::GpuList | Hit::GpuItem(_) => {
                self.gpu_list_scroll = (self.gpu_list_scroll - (notches * self.g.s(60) as f32) as i32).max(0);
            }
            Hit::GpuInspector => {
                self.gpu_insp_scroll = (self.gpu_insp_scroll - (notches * self.g.s(60) as f32) as i32).clamp(0, self.gpu_insp_h.max(0));
            }
            Hit::PerfList | Hit::PerfItem(_) => {
                self.perf_scroll = (self.perf_scroll - (notches * self.g.s(60) as f32) as i32).max(0);
            }
            Hit::RmPanelArea => {
                self.rm_panel_scroll = (self.rm_panel_scroll - (notches * self.g.s(80) as f32) as i32).max(0);
            }
            _ => return,
        }
        self.on_mouse_move(x, y);
        self.invalidate();
    }

    pub fn on_key(&mut self, vk: u32) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL) } < 0;
        if ctrl && vk == b'F' as u32 {
            unsafe { SetFocus(self.edit) };
            return true;
        }
        if ctrl && (vk >= b'1' as u32 && vk <= b'9' as u32) {
            self.set_page((vk - b'1' as u32) as usize);
            return true;
        }
        if ctrl && vk == b'H' as u32 && matches!(self.page, P_PROCESSES | P_DETAILS) {
            self.run_cmd(Cmd::HideCurrent);
            return true;
        }
        if ctrl && vk == b'0' as u32 {
            self.set_page(P_SETTINGS);
            return true;
        }
        // gputaskman-style keys on the GPU page: c charts, m full/slim, a all, s sort
        if self.page == P_GPU && !ctrl && self.gpu_key(vk) {
            return true;
        }
        if ctrl && vk == VK_TAB {
            let shift = unsafe { GetKeyState(VK_SHIFT) } < 0;
            let n = PAGES.len();
            self.set_page(if shift { (self.page + n - 1) % n } else { (self.page + 1) % n });
            return true;
        }
        if vk == VK_F5 {
            self.ctl.wake();
            return true;
        }
        let t = self.focus_table;
        if t >= N_TABLES {
            return false;
        }
        let page = self.tables[t].visible_rows();
        match vk {
            VK_UP => self.tables[t].move_sel(-1),
            VK_DOWN => self.tables[t].move_sel(1),
            VK_PRIOR => self.tables[t].move_sel(-page),
            VK_NEXT => self.tables[t].move_sel(page),
            VK_HOME => self.tables[t].move_sel(-100000),
            VK_END => self.tables[t].move_sel(100000),
            VK_LEFT | VK_RIGHT => {
                if let Some(r) = self.tables[t].selected_row() {
                    if r.expandable && (r.expanded == (vk == VK_LEFT)) {
                        let k = r.key;
                        self.tables[t].toggle(k);
                        self.dirty[t] = true;
                    }
                }
            }
            VK_RETURN => {
                if let Some(r) = self.tables[t].selected_row() {
                    if r.expandable {
                        let k = r.key;
                        self.tables[t].toggle(k);
                        self.dirty[t] = true;
                    } else {
                        self.on_row_activate(t);
                    }
                }
            }
            VK_SPACE => {
                if self.tables[t].checks {
                    if let Some(k) = self.tables[t].selected {
                        self.toggle_check(k as u32);
                    }
                }
            }
            VK_DELETE => self.run_cmd(if unsafe { GetKeyState(VK_SHIFT) } < 0 { Cmd::EndTree } else { Cmd::EndTask }),
            _ => return false,
        }
        self.invalidate();
        true
    }

    /// WM_CHAR on the main window: type-ahead find in the focused table. Letters typed within a
    /// second of each other form a word; repeating one letter cycles through its matches.
    pub fn on_char(&mut self, ch: u32) -> bool {
        const PAUSE_MS: u64 = 1000;
        let t = self.focus_table;
        // the GPU page uses bare letters as shortcuts
        if t >= N_TABLES || self.page == P_GPU || self.page == P_SETTINGS || self.page == P_PERF {
            return false;
        }
        let Some(c) = char::from_u32(ch) else { return false };
        if c.is_control() {
            if ch == 8 && !self.typeahead.is_empty() {
                self.typeahead.pop();
                self.typeahead_at = unsafe { GetTickCount64() };
                self.invalidate();
                return true;
            }
            return false;
        }
        let now = unsafe { GetTickCount64() };
        if now.saturating_sub(self.typeahead_at) > PAUSE_MS {
            self.typeahead.clear();
        }
        // a space only counts inside a word (on its own it toggles checkboxes)
        if c == ' ' && self.typeahead.is_empty() {
            return false;
        }
        self.typeahead_at = now;
        let lc: String = c.to_lowercase().collect();
        let repeat = !self.typeahead.is_empty() && self.typeahead.chars().all(|x| x.to_lowercase().eq(c.to_lowercase()));
        self.typeahead.push_str(&lc);
        let found = if repeat {
            // "sss" (one letter repeated): cycle through the rows that start with "s"
            self.tables[t].type_find(&lc, false)
        } else {
            let word = self.typeahead.clone();
            self.tables[t].type_find(&word, word.chars().count() > 1)
        };
        if !found {
            unsafe { MessageBeep(0) };
        }
        self.invalidate();
        true
    }

    fn draw_typeahead(&mut self) {
        if self.typeahead.is_empty() || unsafe { GetTickCount64() }.saturating_sub(self.typeahead_at) > 1000 || self.focus_table >= N_TABLES {
            return;
        }
        let body = self.tables[self.focus_table].body;
        if body.w() <= 0 || body.h() <= 0 {
            return;
        }
        let th = self.th.clone();
        let label = tf!("Find: {0}", self.typeahead);
        let w = self.g.text_width(&label, F_UI) + self.g.s(24);
        let h = self.g.s(28);
        let r = rc(body.right - w - self.g.s(16), body.bottom - h - self.g.s(12), body.right - self.g.s(16), body.bottom - self.g.s(12));
        self.g.round_rect(r, self.g.s(6), th.accent, None);
        self.g.text(r, &label, F_UI, th.accent_text, AL_CENTER);
    }

    /// Hide every process running now; afterwards Processes and Details list only processes
    /// started since. Toggling again shows everything.
    /// Install / uninstall as the default task manager on a worker thread (the UAC prompt and the
    /// elevated helper must not block painting).
    pub fn start_install(&mut self, uninstall: bool) {
        if self.install_busy {
            return;
        }
        if !uninstall {
            let st = crate::sys::install::status();
            if st.other {
                let msg = tf!("Task Manager is currently redirected to:\n\n{0}\n\nReplace that with Rusty Task Manager?", st.debugger.unwrap_or_default());
                if message_box(self.hwnd, &msg, "Rusty Task Manager", MB_YESNO | MB_ICONQUESTION) != IDYES {
                    return;
                }
            }
        }
        self.install_busy = true;
        self.set_status(if uninstall { tr!("Restoring Windows Task Manager…") } else { tr!("Installing Rusty Task Manager as the default task manager…") });
        let slot = self.install_result.clone();
        let hwnd = self.hwnd;
        std::thread::spawn(move || {
            let r = crate::sys::install::run_elevated(uninstall);
            *slot.lock().unwrap() = Some(r);
            unsafe { PostMessageW(hwnd, crate::sys::install::WM_APP_INSTALL, 0, 0) };
        });
        self.invalidate();
    }

    pub fn on_install_done(&mut self) {
        let r = self.install_result.lock().unwrap().take();
        self.install_busy = false;
        self.install_status = None;
        match r {
            Some(Ok(m)) => {
                self.set_status(tr!("Done"));
                message_box(self.hwnd, &m, "Rusty Task Manager", MB_OK | MB_ICONINFORMATION);
            }
            Some(Err(e)) => {
                self.set_status(tr!("Install failed"));
                message_box(self.hwnd, &e, "Rusty Task Manager", MB_OK | MB_ICONWARNING);
            }
            None => {}
        }
        self.invalidate();
    }

    pub fn toggle_hide_current(&mut self) {
        if self.baseline.take().is_some() {
            self.set_status(tr!("Showing all processes"));
        } else {
            let seen: HashSet<(u32, u64)> = self.snap.procs.iter().map(|p| (p.pid, p.create_time)).collect();
            let n = seen.len();
            self.baseline = Some((seen, now_100ns()));
            self.set_status(tf!("Hid {0} running processes — new ones will appear as they start", n));
        }
        for t in [T_PROC, T_DETAILS] {
            self.tables[t].scroll = 0;
            self.dirty[t] = true;
        }
        self.invalidate();
    }

    pub fn on_search_changed(&mut self) {
        let len = unsafe { GetWindowTextLengthW(self.edit) };
        let mut buf = vec![0u16; len as usize + 1];
        unsafe { GetWindowTextW(self.edit, buf.as_mut_ptr(), buf.len() as i32) };
        self.search = from_wide(&buf).trim().to_lowercase();
        self.dirty = [true; N_TABLES];
        for t in self.tables.iter_mut() {
            t.scroll = 0;
        }
        self.invalidate();
    }

    pub fn toggle_check(&mut self, pid: u32) {
        if !self.rm_checked.remove(&pid) {
            self.rm_checked.insert(pid);
        }
        for t in [RM_CPU, RM_MEM, RM_DISK, RM_NET] {
            self.dirty[t] = true;
        }
        self.dirty = [true; N_TABLES];
        self.refresh_worker();
        self.invalidate();
    }

    /// Recompute handles/modules for the checked processes on a background thread.
    pub fn refresh_worker(&mut self) {
        self.worker_gen += 1;
        let wgen = self.worker_gen;
        let pids: HashSet<u32> = self.rm_checked.clone();
        let filter = self.handle_search.clone();
        let w = self.worker.clone();
        let hwnd = self.hwnd;
        w.lock().unwrap().busy = true;
        if pids.is_empty() && filter.is_empty() {
            let mut g = w.lock().unwrap();
            g.generation = wgen;
            g.busy = false;
            g.handles.clear();
            g.modules.clear();
            self.dirty[RM_HANDLES] = true;
            self.dirty[RM_MODULES] = true;
            return;
        }
        let wk = w.clone();
        std::thread::spawn(move || {
            let map = crate::sys::hw::dos_device_map();
            let cancel = || wk.lock().map(|g| g.generation > wgen).unwrap_or(false);
            let handles = crate::sys::deep::handles(&pids, &filter, &map, &cancel);
            let mut modules = Vec::new();
            let mut cache: std::collections::HashMap<String, (String, String, String)> = std::collections::HashMap::new();
            for &pid in &pids {
                modules.extend(crate::sys::deep::modules(pid, &mut |p: &str| cache.entry(p.to_string()).or_insert_with(|| crate::sys::procs::read_version_info(p)).clone()));
            }
            let mut g = wk.lock().unwrap();
            if g.generation <= wgen {
                g.generation = wgen;
                g.handles = handles;
                g.modules = modules;
                g.busy = false;
            }
            drop(g);
            unsafe { PostMessageW(hwnd, WM_APP + 2, 0, 0) };
        });
    }

    pub fn save_columns(&mut self) {
        let t = &self.tables[T_DETAILS];
        self.s.details_cols = t.visible.iter().map(|&c| t.cols[c].id).collect();
        let t = &self.tables[T_PROC];
        self.s.proc_cols = t.visible.iter().map(|&c| t.cols[c].id).collect();
        let mut widths = Vec::new();
        for (ti, t) in self.tables.iter().enumerate() {
            for (ci, c) in t.cols.iter().enumerate() {
                if t.widths[ci] != c.width {
                    widths.push(((ti as u16) << 8 | c.id, t.widths[ci]));
                }
            }
        }
        self.s.col_widths = widths;
        self.s.save();
    }

    // -----------------------------------------------------------------------------------------
    // Menus
    // -----------------------------------------------------------------------------------------

    pub fn popup(&self, items: &[MenuItem], x: i32, y: i32) -> u32 {
        unsafe {
            let m = build_menu(items);
            let mut p = POINT { x, y };
            ClientToScreen(self.hwnd, &mut p);
            let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, 0, self.hwnd, std::ptr::null());
            DestroyMenu(m);
            r as u32
        }
    }

    pub fn popup_at_cursor(&self, items: &[MenuItem]) -> u32 {
        let mut p = POINT::default();
        unsafe {
            GetCursorPos(&mut p);
            ScreenToClient(self.hwnd, &mut p);
        }
        self.popup(items, p.x, p.y)
    }

    fn column_menu(&mut self, t: usize) {
        let tb = &self.tables[t];
        let items: Vec<MenuItem> = tb
            .cols
            .iter()
            .enumerate()
            .skip(1)
            .map(|(i, c)| MenuItem::check(10_000 + i as u32, c.title, tb.visible.contains(&i)))
            .collect();
        let mut items = items;
        items.insert(0, MenuItem::item(9_999, tr!("Reset columns")));
        items.insert(1, MenuItem::sep());
        let r = self.popup_at_cursor(&items);
        if r == 9_999 {
            let cols = super::views::columns(t);
            self.tables[t].visible = (0..cols.len()).filter(|&i| cols[i].default_on).collect();
            self.tables[t].widths = cols.iter().map(|c| c.width).collect();
        } else if r >= 10_000 {
            let i = (r - 10_000) as usize;
            let tb = &mut self.tables[t];
            if let Some(p) = tb.visible.iter().position(|&v| v == i) {
                tb.visible.remove(p);
            } else {
                // insert keeping definition order
                let pos = tb.visible.iter().position(|&v| v > i).unwrap_or(tb.visible.len());
                tb.visible.insert(pos, i);
            }
        } else {
            return;
        }
        self.save_columns();
        self.update_wants();
        self.dirty[t] = true;
        self.invalidate();
    }

    pub fn show_menu(&mut self, which: usize, at: Option<(i32, i32)>) {
        let s = &self.s;
        let items = match which {
            0 => vec![
                MenuItem::item(1, tr!("Run new task")),
                MenuItem::item(2, tr!("Restart as administrator")).enabled(!self.is_admin),
                MenuItem::sep(),
                MenuItem::item(3, tr!("Exit")),
            ],
            1 => vec![
                MenuItem::check(20, tr!("Always on top"), s.always_on_top),
                MenuItem::check(21, tr!("Minimize on use"), s.minimize_on_use),
                MenuItem::check(22, tr!("Kernel trace (disk/network detail)"), s.etw),
                MenuItem::check(23, tr!("Collect GPU statistics"), s.collect_gpu),
                MenuItem::sep(),
                MenuItem::sub(
                    tr!("Set default page"),
                    PAGES.iter().enumerate().map(|(i, (n, _))| MenuItem::radio(130 + i as u32, n, s.start_page == i)).collect(),
                ),
                MenuItem::sep(),
                MenuItem::item(24, tr!("Settings...")),
            ],
            2 => vec![
                MenuItem::item(40, tr!("Refresh now\tF5")),
                MenuItem::sub(
                    tr!("Update speed"),
                    vec![
                        MenuItem::radio(41, tr!("High (0.5 s)"), s.interval_ms == 500),
                        MenuItem::radio(42, tr!("Normal (1 s)"), s.interval_ms == 1000),
                        MenuItem::radio(43, tr!("Low (4 s)"), s.interval_ms == 4000),
                        MenuItem::radio(44, tr!("Paused"), s.interval_ms == 0),
                    ],
                ),
                MenuItem::sep(),
                MenuItem::sub(tr!("Look"), PRESETS.iter().enumerate().map(|(i, n)| MenuItem::radio(50 + i as u32, n, s.preset == i)).collect()),
                MenuItem::sub(
                    tr!("Theme"),
                    vec![
                        MenuItem::radio(60, tr!("Use system setting"), s.theme == ThemeKind::System),
                        MenuItem::radio(61, tr!("Dark"), s.theme == ThemeKind::Dark),
                        MenuItem::radio(62, tr!("Light"), s.theme == ThemeKind::Light),
                        MenuItem::radio(63, tr!("Classic"), s.theme == ThemeKind::Classic),
                        MenuItem::radio(64, tr!("Midnight"), s.theme == ThemeKind::Midnight),
                        MenuItem::radio(65, tr!("High contrast"), s.theme == ThemeKind::HighContrast),
                    ],
                ),
                MenuItem::sub(
                    tr!("Graph style"),
                    vec![
                        MenuItem::radio(70, tr!("Modern (filled)"), s.graph == GraphStyle::Modern),
                        MenuItem::radio(71, tr!("Classic (green grid)"), s.graph == GraphStyle::Classic),
                        MenuItem::radio(72, tr!("Line"), s.graph == GraphStyle::Line),
                    ],
                ),
                MenuItem::sub(
                    tr!("Navigation"),
                    vec![MenuItem::radio(73, tr!("Sidebar"), s.nav == NavStyle::Sidebar), MenuItem::radio(74, tr!("Tabs"), s.nav == NavStyle::Tabs)],
                ),
                MenuItem::sub(
                    tr!("Group processes"),
                    vec![
                        MenuItem::radio(80, tr!("By type (Apps / Background / Windows)"), s.grouping == Grouping::ByType),
                        MenuItem::radio(81, tr!("As a process tree"), s.grouping == Grouping::Tree),
                        MenuItem::radio(82, tr!("Flat list"), s.grouping == Grouping::Flat),
                    ],
                ),
                MenuItem::sep(),
                MenuItem::check(75, tr!("Modern title bar"), s.title == TitleStyle::Modern),
                MenuItem::check(76, tr!("Menu bar"), s.menu_bar),
                MenuItem::check(77, tr!("Status bar"), s.status_bar),
                MenuItem::check(78, tr!("Heat map colours"), s.heatmap),
                MenuItem::sep(),
                MenuItem::item(83, tr!("Expand all")),
                MenuItem::item(84, tr!("Collapse all")),
            ],
            _ => vec![MenuItem::item(90, tr!("About Rusty Task Manager"))],
        };
        let (x, y) = at.unwrap_or_else(|| {
            let r = self.hits.iter().find(|(_, h)| *h == Hit::Menu(which)).map(|(r, _)| *r).unwrap_or_default();
            (r.left, r.bottom)
        });
        let id = self.popup(&items, x, y);
        self.menu_command(id);
    }

    pub fn menu_command(&mut self, id: u32) {
        match id {
            0 => {}
            1 => self.run_cmd(Cmd::RunTask),
            2 => self.run_cmd(Cmd::RunAsAdmin),
            3 => unsafe {
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            },
            20 => {
                self.s.always_on_top = !self.s.always_on_top;
                self.apply_settings(false);
            }
            21 => {
                self.s.minimize_on_use = !self.s.minimize_on_use;
                self.apply_settings(false);
            }
            22 => {
                self.s.etw = !self.s.etw;
                self.apply_settings(false);
            }
            23 => {
                self.s.collect_gpu = !self.s.collect_gpu;
                self.apply_settings(false);
            }
            24 => self.set_page(P_SETTINGS),
            130..=149 if ((id - 130) as usize) < PAGES.len() => {
                self.s.start_page = (id - 130) as usize;
                self.apply_settings(false);
            }
            40 => self.ctl.wake(),
            41..=44 => {
                self.s.interval_ms = [500, 1000, 4000, 0][(id - 41) as usize];
                self.apply_settings(false);
            }
            50..=54 => {
                self.s.apply_preset((id - 50) as usize);
                self.apply_settings(true);
            }
            60..=65 => {
                self.s.theme = [ThemeKind::System, ThemeKind::Dark, ThemeKind::Light, ThemeKind::Classic, ThemeKind::Midnight, ThemeKind::HighContrast][(id - 60) as usize];
                self.apply_settings(false);
            }
            70..=72 => {
                self.s.graph = [GraphStyle::Modern, GraphStyle::Classic, GraphStyle::Line][(id - 70) as usize];
                self.apply_settings(false);
            }
            73 | 74 => {
                self.s.nav = if id == 73 { NavStyle::Sidebar } else { NavStyle::Tabs };
                self.apply_settings(false);
            }
            75 => {
                self.s.title = if self.s.title == TitleStyle::Modern { TitleStyle::Standard } else { TitleStyle::Modern };
                self.apply_settings(true);
            }
            76 => {
                self.s.menu_bar = !self.s.menu_bar;
                self.apply_settings(false);
            }
            77 => {
                self.s.status_bar = !self.s.status_bar;
                self.apply_settings(false);
            }
            78 => {
                self.s.heatmap = !self.s.heatmap;
                self.apply_settings(false);
            }
            80..=82 => {
                self.s.grouping = [Grouping::ByType, Grouping::Tree, Grouping::Flat][(id - 80) as usize];
                self.apply_settings(false);
            }
            83 | 84 => {
                let t = self.focus_table.min(N_TABLES - 1);
                let expand = id == 83;
                let tb = &mut self.tables[t];
                tb.toggled.clear();
                if expand != tb.default_expanded {
                    let keys: Vec<u64> = tb.rows.iter().map(|r| r.key).collect();
                    tb.toggled.extend(keys);
                    // collapsed rows' children are not in `rows`; one more pass after rebuild handles depth
                }
                self.dirty[t] = true;
                self.invalidate();
            }
            90 => {
                message_box(
                    self.hwnd,
                    &format!(
                        "Rusty Task Manager {}\n\nA dependency-free Task Manager and Resource Monitor replacement written in Rust.\n\nRendering: GDI / GDI+ (no UI framework)\nData: NtQuerySystemInformation, PDH, IP Helper, ETW kernel trace\n\n{}  •  {}",
                        env!("CARGO_PKG_VERSION"),
                        crate::sys::system::os_version(),
                        crate::sys::system::computer_name()
                    ),
                    tr!("About Rusty Task Manager"),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
            _ => self.view_command(id),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Commands
    // -----------------------------------------------------------------------------------------

    pub fn run_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::RunTask => run_file_dialog(self.hwnd),
            Cmd::HideCurrent => self.toggle_hide_current(),
            Cmd::Install | Cmd::Uninstall => self.start_install(c == Cmd::Uninstall),
            Cmd::More => {
                let r = self.hits.iter().find(|(_, h)| *h == Hit::Cmd(Cmd::More)).map(|(r, _)| *r).unwrap_or_default();
                // Combined Options + View menu
                self.show_menu(2, Some((r.left - self.g.s(200), r.bottom)));
            }
            Cmd::RunAsAdmin => {
                let exe = exe_path();
                if shell_open(self.hwnd, "runas", &exe, &format!("--after {}", std::process::id())) {
                    unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
                }
            }
            Cmd::OpenResmon => self.set_page(P_RESMON),
            Cmd::PerfVeth | Cmd::PerfRemovable => self.perf_filter_cmd(c),
            Cmd::GpuCharts | Cmd::GpuDetail | Cmd::GpuAll | Cmd::GpuReport => self.gpu_cmd(c),
            Cmd::VirtStop | Cmd::VirtRestart | Cmd::VirtPause | Cmd::VirtStart | Cmd::WslTerminate | Cmd::WslShutdown | Cmd::VirtProbe => self.virt_cmd(c),
            Cmd::OpenServices => {
                shell_open(self.hwnd, "open", "services.msc", "");
            }
            Cmd::ResetSettings => {
                let win = self.s.win;
                self.s = Settings::default();
                self.s.win = win;
                self.apply_settings(true);
            }
            _ => self.view_cmd(c),
        }
    }

    pub fn selection_pids(&self) -> Vec<u32> {
        let t = self.focus_table;
        if t >= N_TABLES {
            return Vec::new();
        }
        match t {
            T_PROC | T_GPU | T_VIRT | T_DETAILS | T_USERS | RM_CPU | RM_MEM | RM_DISK | RM_NET | RM_DISK_ACT | RM_NET_ACT | RM_TCP | RM_LISTEN | RM_HANDLES | RM_MODULES | RM_SVC => self.tables[t]
                .selected_row()
                .map(|r| r.pids.iter().copied().filter(|&p| p != 0 && p != sampler::PID_INTERRUPTS).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    pub fn screenshot_tick(&mut self) {
        let Some((path, need)) = self.screenshot.clone() else { return };
        if self.snap.seq < need as u64 {
            return;
        }
        unsafe {
            let dc = GetDC(self.hwnd);
            self.paint(dc);
            // the first paint after a snapshot rebuilds models; paint twice for stable layout
            self.paint(dc);
            ReleaseDC(self.hwnd, dc);
        }
        let png = self.g.snapshot_png(self.bb.bmp, self.bb.w, self.bb.h);
        let _ = std::fs::write(&path, png);
        unsafe { PostMessageW(self.hwnd, WM_CLOSE, 0, 0) };
    }

    pub fn create_edits(&mut self) {
        unsafe {
            let cls = wz("EDIT");
            let empty = wz("");
            let inst = GetModuleHandleW(std::ptr::null());
            self.edit = CreateWindowExW(0, cls.as_ptr(), empty.as_ptr(), WS_CHILD | ES_AUTOHSCROLL | WS_TABSTOP, 0, 0, 10, 10, self.hwnd, ID_EDIT as isize, inst, std::ptr::null_mut());
            self.hedit = CreateWindowExW(0, cls.as_ptr(), empty.as_ptr(), WS_CHILD | ES_AUTOHSCROLL | WS_TABSTOP, 0, 0, 10, 10, self.hwnd, ID_HEDIT as isize, inst, std::ptr::null_mut());
            let cue = wz(tr!("Type a name, publisher, or PID to search"));
            SendMessageW(self.edit, EM_SETCUEBANNER, 1, cue.as_ptr() as isize);
            let cue2 = wz(tr!("Search handles (Enter)"));
            SendMessageW(self.hedit, EM_SETCUEBANNER, 1, cue2.as_ptr() as isize);
            EDIT_PROC = SetWindowLongPtrW(self.edit, -4, edit_subclass as *const () as usize as isize);
            HEDIT_PROC = SetWindowLongPtrW(self.hedit, -4, hedit_subclass as *const () as usize as isize);
        }
    }

    pub fn edit_colors(&mut self, dc: HDC) -> isize {
        unsafe {
            if self.brush == 0 || self.brush_color != self.th.input_bg {
                if self.brush != 0 {
                    DeleteObject(self.brush);
                }
                SetDCBrushColor(dc, self.th.input_bg);
                #[link(name = "gdi32", kind = "raw-dylib")]
                extern "system" {
                    fn CreateSolidBrush(c: u32) -> HBRUSH;
                }
                self.brush = CreateSolidBrush(self.th.input_bg);
                self.brush_color = self.th.input_bg;
            }
            SetTextColor(dc, self.th.text);
            SetBkColor(dc, self.th.input_bg);
            self.brush
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Menu helpers
// ---------------------------------------------------------------------------------------------

pub struct MenuItem {
    pub id: u32,
    pub text: String,
    pub checked: bool,
    pub radio: bool,
    pub enabled: bool,
    pub sep: bool,
    pub sub: Vec<MenuItem>,
    pub default: bool,
}

impl MenuItem {
    pub fn item(id: u32, text: &str) -> MenuItem {
        MenuItem { id, text: text.into(), checked: false, radio: false, enabled: true, sep: false, sub: Vec::new(), default: false }
    }
    pub fn check(id: u32, text: &str, on: bool) -> MenuItem {
        MenuItem { checked: on, ..Self::item(id, text) }
    }
    pub fn radio(id: u32, text: &str, on: bool) -> MenuItem {
        MenuItem { checked: on, radio: true, ..Self::item(id, text) }
    }
    pub fn sep() -> MenuItem {
        MenuItem { sep: true, ..Self::item(0, "") }
    }
    pub fn sub(text: &str, items: Vec<MenuItem>) -> MenuItem {
        MenuItem { sub: items, ..Self::item(0, text) }
    }
    pub fn enabled(mut self, e: bool) -> MenuItem {
        self.enabled = e;
        self
    }
    pub fn bold(mut self) -> MenuItem {
        self.default = true;
        self
    }
}

unsafe fn build_menu(items: &[MenuItem]) -> HMENU {
    let m = CreatePopupMenu();
    for it in items {
        if it.sep {
            AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
            continue;
        }
        let t = wz(&it.text);
        let mut flags = MF_STRING;
        if it.checked {
            flags |= MF_CHECKED;
        }
        if it.radio {
            flags |= MFT_RADIOCHECK;
        }
        if !it.enabled {
            flags |= MF_GRAYED;
        }
        if it.default {
            flags |= MF_DEFAULT;
        }
        if !it.sub.is_empty() {
            let sm = build_menu(&it.sub);
            AppendMenuW(m, flags | MF_POPUP, sm as usize, t.as_ptr());
        } else {
            AppendMenuW(m, flags, it.id as usize, t.as_ptr());
        }
    }
    m
}

/// Opt popup menus into the dark theme (undocumented uxtheme ordinals used by Explorer).
pub fn set_app_dark_mode(dark: bool) {
    unsafe {
        let name = wz("uxtheme.dll");
        let m = LoadLibraryW(name.as_ptr());
        if m == 0 {
            return;
        }
        let set_mode = GetProcAddress(m, 135 as *const u8);
        let flush = GetProcAddress(m, 136 as *const u8);
        if !set_mode.is_null() {
            let f: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set_mode);
            f(if dark { 2 } else { 3 });
        }
        if !flush.is_null() {
            let f: unsafe extern "system" fn() = std::mem::transmute(flush);
            f();
        }
    }
}

/// The shell's own "Run" dialog (shell32 ordinal 61), exactly as Task Manager uses it.
pub fn run_file_dialog(hwnd: HWND) {
    unsafe {
        let name = wz("shell32.dll");
        let m = LoadLibraryW(name.as_ptr());
        let p = GetProcAddress(m, 61 as *const u8);
        if p.is_null() {
            return;
        }
        let f: unsafe extern "system" fn(HWND, HICON, PCWSTR, PCWSTR, PCWSTR, u32) = std::mem::transmute(p);
        let title = wz(tr!("Create new task"));
        let prompt = wz(tr!("Type the name of a program, folder, document, or Internet resource, and Windows will open it for you."));
        f(hwnd, app_icon(32), std::ptr::null(), title.as_ptr(), prompt.as_ptr(), 0);
    }
}

static ICONS: Mutex<Vec<(i32, isize)>> = Mutex::new(Vec::new());
/// The app's icon: its own, or Windows' if that was chosen in Rusty Explorer.
pub fn app_icon(size: i32) -> HICON {
    let mut v = ICONS.lock().unwrap();
    if let Some(&(_, h)) = v.iter().find(|(s, _)| *s == size) {
        return h;
    }
    let mut h = 0;
    if let Some(f) = std::env::current_exe().ok().and_then(|e| chosen_icon(&e.to_string_lossy())) {
        // LR_LOADFROMFILE
        h = unsafe { LoadImageW(0, wz(&f).as_ptr() as usize, IMAGE_ICON, size, size, 0x10) };
    }
    if h == 0 {
        h = unsafe { LoadImageW(GetModuleHandleW(std::ptr::null()), 1, IMAGE_ICON, size, size, 0) };
    }
    v.push((size, h));
    h
}
/// The icon chosen for one of the Rustify My Windows apps in Control Panel > Rustify My Windows > App icons
/// (apps/Rusty Explorer/src/appicons.rs): a file with the name of its exe. None: the exe's own.
pub fn chosen_icon(exe: &str) -> Option<String> {
    let name = exe.rsplit('\\').next()?.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").filter(|n| n.starts_with("rusty-"))?;
    let file = format!(r"{}\RustyExplorer\app-icons\{name}.ico", std::env::var("APPDATA").ok()?);
    std::path::Path::new(&file).is_file().then_some(file)
}
/// Sent by Rusty Explorer to every window when an icon was chosen.
pub fn icons_message() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(wz("RustifyMyWindows.AppIcons").as_ptr()) })
}
/// Sent when Rusty Explorer (Control Panel > Rustify My Windows) changed settings.ini.
pub fn settings_message() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| unsafe { RegisterWindowMessageW(wz("RustifyMyWindows.TaskManager").as_ptr()) })
}
pub fn icons_changed(hwnd: HWND) {
    // the old ones stay loaded: they may be on screen
    ICONS.lock().unwrap().clear();
    unsafe {
        // WM_SETICON: ICON_SMALL, ICON_BIG
        SendMessageW(hwnd, 0x0080, 0, app_icon(GetSystemMetrics(SM_CXSMICON)));
        SendMessageW(hwnd, 0x0080, 1, app_icon(GetSystemMetrics(SM_CXICON)));
    }
}

unsafe extern "system" fn edit_subclass(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_KEYDOWN {
        let vk = w as u32;
        if vk == VK_ESCAPE {
            let e = wz("");
            SetWindowTextW(h, e.as_ptr());
            SetFocus(GetParent(h));
            return 0;
        }
        if vk == VK_DOWN || vk == VK_RETURN || vk == VK_TAB {
            SetFocus(GetParent(h));
            return 0;
        }
    }
    if m == WM_CHAR && (w == 13 || w == 27 || w == 9) {
        return 0;
    }
    if m == WM_SETFOCUS || m == WM_KILLFOCUS {
        InvalidateRect(GetParent(h), std::ptr::null(), 0);
    }
    CallWindowProcW(EDIT_PROC, h, m, w, l)
}

unsafe extern "system" fn hedit_subclass(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_KEYDOWN && w as u32 == VK_RETURN {
        PostMessageW(GetParent(h), WM_APP + 3, 0, 0);
        return 0;
    }
    if m == WM_CHAR && (w == 13 || w == 9) {
        return 0;
    }
    if m == WM_SETFOCUS || m == WM_KILLFOCUS {
        InvalidateRect(GetParent(h), std::ptr::null(), 0);
    }
    CallWindowProcW(HEDIT_PROC, h, m, w, l)
}
