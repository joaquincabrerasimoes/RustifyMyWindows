//! User-selectable look & behaviour, persisted to %APPDATA%\RustyTaskManager\settings.ini
use crate::util::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ThemeKind {
    System,
    Dark,
    Light,
    Classic,
    Midnight,
    HighContrast,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NavStyle {
    Sidebar,
    Tabs,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GraphStyle {
    Modern,
    Classic,
    Line,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TitleStyle {
    Modern,
    Standard,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Density {
    Compact,
    Normal,
    Comfortable,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Grouping {
    ByType,
    Tree,
    Flat,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub theme: ThemeKind,
    pub nav: NavStyle,
    pub graph: GraphStyle,
    pub title: TitleStyle,
    pub density: Density,
    pub grouping: Grouping,
    pub accent: usize,
    pub heatmap: bool,
    pub smooth_graphs: bool,
    pub menu_bar: bool,
    pub status_bar: bool,
    pub sidebar_collapsed: bool,
    pub always_on_top: bool,
    pub minimize_on_use: bool,
    pub tray_icon: bool,
    pub interval_ms: u32,
    pub start_page: usize,
    pub cpu_per_core: bool,
    pub show_kernel: bool,
    pub collect_gpu: bool,
    pub etw: bool,
    pub resmon_graphs: bool,
    /// Draw the window with the graphics card (set in Rusty Explorer's Control Panel, read at the start).
    pub gpu: bool,
    /// GPU page: full diagnostics (true) or slim monitoring
    pub gpu_full: bool,
    /// GPU page chart selection: 0 = all charts, 1.. = a single metric
    pub gpu_chart: u8,
    /// GPU page: list every process with a GPU context, not only active ones
    pub gpu_all: bool,
    /// run a read-only shell command inside running WSL distributions for per-distro memory
    pub virt_probe: bool,
    /// Performance list: show virtual network adapters (Hyper-V vEthernet, Docker, VirtualBox, …)
    pub perf_show_veth: bool,
    /// Performance list: show removable / USB disks
    pub perf_show_removable: bool,
    pub preset: usize,
    pub win: [i32; 4],
    pub maximized: bool,
    pub details_cols: Vec<u16>,
    pub proc_cols: Vec<u16>,
    pub col_widths: Vec<(u16, i32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: ThemeKind::System,
            nav: NavStyle::Sidebar,
            graph: GraphStyle::Modern,
            title: TitleStyle::Modern,
            density: Density::Normal,
            grouping: Grouping::ByType,
            accent: 0,
            heatmap: true,
            smooth_graphs: true,
            menu_bar: false,
            status_bar: false,
            sidebar_collapsed: false,
            always_on_top: false,
            minimize_on_use: false,
            tray_icon: false,
            interval_ms: 1000,
            start_page: 0,
            cpu_per_core: true,
            show_kernel: false,
            collect_gpu: true,
            etw: true,
            resmon_graphs: true,
            gpu: false,
            gpu_full: true,
            gpu_chart: 0,
            gpu_all: false,
            virt_probe: true,
            perf_show_veth: false,
            perf_show_removable: false,
            preset: 0,
            win: [0, 0, 0, 0],
            maximized: false,
            details_cols: Vec::new(),
            proc_cols: Vec::new(),
            col_widths: Vec::new(),
        }
    }
}

/// Stable names for pages in settings.ini (page indices may move when pages are added).
pub const PAGE_KEYS: [&str; 11] = ["processes", "performance", "gpu", "virtualization", "history", "startup", "users", "details", "services", "resmon", "settings"];

fn page_from_ini(v: &str) -> usize {
    if let Some(i) = PAGE_KEYS.iter().position(|k| *k == v) {
        return i;
    }
    // legacy numeric value from before the GPU and Virtualization pages (inserted at 2 and 3)
    match v.parse::<usize>() {
        Ok(n) if n >= 2 => (n + 2).min(PAGE_KEYS.len() - 1),
        Ok(n) => n,
        Err(_) => 0,
    }
}

pub const PRESETS: [&str; 5] = ["Windows 11", "Windows 10", "Windows 7 Classic", "Hybrid", "Resource Monitor"];

impl Settings {
    pub fn apply_preset(&mut self, p: usize) {
        self.preset = p;
        match p {
            0 => {
                self.theme = ThemeKind::System;
                self.nav = NavStyle::Sidebar;
                self.graph = GraphStyle::Modern;
                self.title = TitleStyle::Modern;
                self.menu_bar = false;
                self.status_bar = false;
                self.heatmap = true;
                self.density = Density::Normal;
            }
            1 => {
                self.theme = ThemeKind::Light;
                self.nav = NavStyle::Tabs;
                self.graph = GraphStyle::Modern;
                self.title = TitleStyle::Standard;
                self.menu_bar = true;
                self.status_bar = false;
                self.heatmap = true;
                self.density = Density::Normal;
            }
            2 => {
                self.theme = ThemeKind::Classic;
                self.nav = NavStyle::Tabs;
                self.graph = GraphStyle::Classic;
                self.title = TitleStyle::Standard;
                self.menu_bar = true;
                self.status_bar = true;
                self.heatmap = false;
                self.density = Density::Compact;
            }
            3 => {
                self.theme = ThemeKind::Dark;
                self.nav = NavStyle::Sidebar;
                self.graph = GraphStyle::Classic;
                self.title = TitleStyle::Modern;
                self.menu_bar = true;
                self.status_bar = true;
                self.heatmap = true;
                self.density = Density::Compact;
            }
            _ => {
                self.theme = ThemeKind::Light;
                self.nav = NavStyle::Tabs;
                self.graph = GraphStyle::Classic;
                self.title = TitleStyle::Standard;
                self.menu_bar = true;
                self.status_bar = true;
                self.heatmap = false;
                self.density = Density::Compact;
                self.start_page = crate::ui::app::P_RESMON;
            }
        }
    }

    fn path() -> String {
        let base = env_var("APPDATA").unwrap_or_else(|| ".".into());
        // settings from when the app was called TaskMaster move to the new folder once
        let (dir, legacy) = (format!("{}\\RustyTaskManager", base), format!("{}\\TaskMaster", base));
        if !std::path::Path::new(&dir).exists() && std::path::Path::new(&legacy).is_dir() {
            let _ = std::fs::rename(&legacy, &dir);
        }
        format!("{}\\settings.ini", dir)
    }

    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Ok(text) = std::fs::read_to_string(Self::path()) else { return s };
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let b = v == "1" || v == "true";
            let n: i64 = v.parse().unwrap_or(0);
            match k {
                "theme" => {
                    s.theme = match v {
                        "dark" => ThemeKind::Dark,
                        "light" => ThemeKind::Light,
                        "classic" => ThemeKind::Classic,
                        "midnight" => ThemeKind::Midnight,
                        "contrast" => ThemeKind::HighContrast,
                        _ => ThemeKind::System,
                    }
                }
                "nav" => s.nav = if v == "tabs" { NavStyle::Tabs } else { NavStyle::Sidebar },
                "graph" => {
                    s.graph = match v {
                        "classic" => GraphStyle::Classic,
                        "line" => GraphStyle::Line,
                        _ => GraphStyle::Modern,
                    }
                }
                "title" => s.title = if v == "standard" { TitleStyle::Standard } else { TitleStyle::Modern },
                "density" => {
                    s.density = match v {
                        "compact" => Density::Compact,
                        "comfortable" => Density::Comfortable,
                        _ => Density::Normal,
                    }
                }
                "grouping" => {
                    s.grouping = match v {
                        "tree" => Grouping::Tree,
                        "flat" => Grouping::Flat,
                        _ => Grouping::ByType,
                    }
                }
                "accent" => s.accent = n as usize,
                "heatmap" => s.heatmap = b,
                "smooth_graphs" => s.smooth_graphs = b,
                "menu_bar" => s.menu_bar = b,
                "status_bar" => s.status_bar = b,
                "sidebar_collapsed" => s.sidebar_collapsed = b,
                "always_on_top" => s.always_on_top = b,
                "minimize_on_use" => s.minimize_on_use = b,
                "tray_icon" => s.tray_icon = b,
                "interval_ms" => s.interval_ms = (n as u32).min(10_000),
                "start_page" => s.start_page = page_from_ini(v),
                "cpu_per_core" => s.cpu_per_core = b,
                "show_kernel" => s.show_kernel = b,
                "collect_gpu" => s.collect_gpu = b,
                "etw" => s.etw = b,
                "resmon_graphs" => s.resmon_graphs = b,
                "gpu" => s.gpu = b,
                "gpu_full" => s.gpu_full = b,
                "gpu_chart" => s.gpu_chart = (n.max(0) as u8).min(9),
                "gpu_all" => s.gpu_all = b,
                "virt_probe" => s.virt_probe = b,
                "perf_show_veth" => s.perf_show_veth = b,
                "perf_show_removable" => s.perf_show_removable = b,
                "preset" => s.preset = n as usize,
                "maximized" => s.maximized = b,
                "win" => {
                    let v: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    if v.len() == 4 {
                        s.win = [v[0], v[1], v[2], v[3]];
                    }
                }
                "details_cols" => s.details_cols = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
                "proc_cols" => s.proc_cols = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
                "col_widths" => {
                    s.col_widths = v
                        .split(',')
                        .filter_map(|p| {
                            let (a, b) = p.split_once(':')?;
                            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
                        })
                        .collect()
                }
                _ => {}
            }
        }
        s
    }

    pub fn save(&self) {
        let theme = match self.theme {
            ThemeKind::System => "system",
            ThemeKind::Dark => "dark",
            ThemeKind::Light => "light",
            ThemeKind::Classic => "classic",
            ThemeKind::Midnight => "midnight",
            ThemeKind::HighContrast => "contrast",
        };
        let graph = match self.graph {
            GraphStyle::Modern => "modern",
            GraphStyle::Classic => "classic",
            GraphStyle::Line => "line",
        };
        let density = match self.density {
            Density::Compact => "compact",
            Density::Normal => "normal",
            Density::Comfortable => "comfortable",
        };
        let grouping = match self.grouping {
            Grouping::ByType => "type",
            Grouping::Tree => "tree",
            Grouping::Flat => "flat",
        };
        let b = |v: bool| if v { "1" } else { "0" };
        let join = |v: &Vec<u16>| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
        let text = format!(
            "theme={}\nnav={}\ngraph={}\ntitle={}\ndensity={}\ngrouping={}\naccent={}\nheatmap={}\nsmooth_graphs={}\nmenu_bar={}\nstatus_bar={}\nsidebar_collapsed={}\nalways_on_top={}\nminimize_on_use={}\ntray_icon={}\ninterval_ms={}\nstart_page={}\ncpu_per_core={}\nshow_kernel={}\ncollect_gpu={}\netw={}\nresmon_graphs={}\ngpu={}\ngpu_full={}\ngpu_chart={}\ngpu_all={}\nvirt_probe={}\nperf_show_veth={}\nperf_show_removable={}\npreset={}\nmaximized={}\nwin={},{},{},{}\ndetails_cols={}\nproc_cols={}\ncol_widths={}\n",
            theme,
            if self.nav == NavStyle::Tabs { "tabs" } else { "sidebar" },
            graph,
            if self.title == TitleStyle::Standard { "standard" } else { "modern" },
            density,
            grouping,
            self.accent,
            b(self.heatmap),
            b(self.smooth_graphs),
            b(self.menu_bar),
            b(self.status_bar),
            b(self.sidebar_collapsed),
            b(self.always_on_top),
            b(self.minimize_on_use),
            b(self.tray_icon),
            self.interval_ms,
            PAGE_KEYS.get(self.start_page).copied().unwrap_or("processes"),
            b(self.cpu_per_core),
            b(self.show_kernel),
            b(self.collect_gpu),
            b(self.etw),
            b(self.resmon_graphs),
            b(self.gpu),
            b(self.gpu_full),
            self.gpu_chart,
            b(self.gpu_all),
            b(self.virt_probe),
            b(self.perf_show_veth),
            b(self.perf_show_removable),
            self.preset,
            b(self.maximized),
            self.win[0],
            self.win[1],
            self.win[2],
            self.win[3],
            join(&self.details_cols),
            join(&self.proc_cols),
            self.col_widths.iter().map(|(a, b)| format!("{}:{}", a, b)).collect::<Vec<_>>().join(","),
        );
        let path = Self::path();
        let _ = std::fs::create_dir_all(parent_dir(&path));
        let _ = std::fs::write(path, text);
    }
}

/// What there is to know about drawing with the graphics card: %APPDATA%\RustyTaskManager\gpu.log, of the last start.
pub fn gpu_log(s: &str) {
    use std::io::Write;
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let more = STARTED.swap(true, std::sync::atomic::Ordering::Relaxed);
    let file = format!("{}\\gpu.log", parent_dir(&Settings::path()));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).append(more).truncate(!more).open(file) {
        let _ = writeln!(f, "{s}");
    }
}
