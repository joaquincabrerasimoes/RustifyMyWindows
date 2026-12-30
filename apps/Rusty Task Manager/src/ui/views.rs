//! Table-based pages: Processes, Details, Services, Startup apps, Users, App history (and the
//! column definitions of the Resource Monitor tables), plus their context menus and actions.
use super::app::*;
use super::gfx::*;
use super::table::*;
use crate::ffi::*;
use crate::sampler::{Category, Proc, Status, PID_INTERRUPTS};
use crate::settings::*;
use crate::sys::admin::{self, Service, StartupItem};
use crate::sys::procs;
use crate::util::*;
use std::collections::{HashMap, HashSet};

// Processes page column ids
pub const PC_NAME: u16 = 0;
pub const PC_STATUS: u16 = 1;
pub const PC_PID: u16 = 2;
pub const PC_PUBLISHER: u16 = 3;
pub const PC_TYPE: u16 = 4;
pub const PC_PNAME: u16 = 5;
pub const PC_CPU: u16 = 6;
pub const PC_MEM: u16 = 7;
pub const PC_DISK: u16 = 8;
pub const PC_NET: u16 = 9;
pub const PC_GPU: u16 = 10;
pub const PC_GPUENG: u16 = 11;
pub const PC_CMD: u16 = 12;
pub const PC_THREADS: u16 = 13;
pub const PC_HANDLES: u16 = 14;
/// commit charge: private memory the process has allocated, resident or not
pub const PC_COMMIT: u16 = 15;

pub fn columns(t: usize) -> Vec<ColDef> {
    match t {
        T_PROC => vec![
            col(PC_NAME, tr!("Name"), 300, false, false, false, true),
            col(PC_STATUS, tr!("Status"), 110, false, false, false, true),
            col(PC_PID, "PID", 70, true, true, false, false),
            col(PC_PUBLISHER, tr!("Publisher"), 170, false, false, false, false),
            col(PC_TYPE, tr!("Type"), 120, false, false, false, false),
            col(PC_PNAME, tr!("Process name"), 150, false, false, false, false),
            col(PC_CPU, "CPU", 74, true, true, true, true),
            col(PC_MEM, tr!("Memory"), 92, true, true, true, true),
            col(PC_DISK, tr!("Disk"), 84, true, true, true, true),
            col(PC_NET, tr!("Network"), 84, true, true, true, true),
            col(PC_GPU, "GPU", 66, true, true, true, true),
            col(PC_GPUENG, tr!("GPU engine"), 110, false, false, false, true),
            col(PC_CMD, tr!("Command line"), 320, false, false, false, false),
            col(PC_THREADS, tr!("Threads"), 70, true, true, false, false),
            col(PC_HANDLES, tr!("Handles"), 70, true, true, false, false),
            col(PC_COMMIT, tr!("Memory (allocated)"), 120, true, true, true, false),
        ],
        T_DETAILS => vec![
            col(0, tr!("Name"), 220, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Status"), 90, false, false, false, true),
            col(3, tr!("User name"), 110, false, false, false, true),
            col(4, tr!("Session ID"), 70, true, true, false, false),
            col(5, "CPU", 46, true, true, false, true),
            col(6, tr!("CPU time"), 84, true, true, false, false),
            col(7, tr!("Memory (private working set)"), 120, true, true, false, true),
            col(8, tr!("Working set (memory)"), 110, true, true, false, false),
            col(9, tr!("Peak working set"), 110, true, true, false, false),
            col(10, tr!("Memory (allocated, commit size)"), 140, true, true, false, false),
            col(11, tr!("Paged pool"), 90, true, true, false, false),
            col(12, tr!("NP pool"), 80, true, true, false, false),
            col(13, tr!("Page faults"), 90, true, true, false, false),
            col(14, tr!("PF delta"), 70, true, true, false, false),
            col(15, tr!("Hard faults/sec"), 90, true, true, false, false),
            col(16, tr!("Base priority"), 90, false, false, false, false),
            col(17, tr!("Handles"), 70, true, true, false, false),
            col(18, tr!("Threads"), 64, true, true, false, false),
            col(19, tr!("GDI objects"), 80, true, true, false, false),
            col(20, tr!("USER objects"), 84, true, true, false, false),
            col(21, "I/O reads", 90, true, true, false, false),
            col(22, "I/O writes", 90, true, true, false, false),
            col(23, tr!("I/O read bytes"), 110, true, true, false, false),
            col(24, tr!("I/O write bytes"), 110, true, true, false, false),
            col(25, tr!("I/O other bytes"), 110, true, true, false, false),
            col(26, tr!("Architecture"), 84, false, false, false, true),
            col(27, tr!("Elevated"), 64, false, false, false, false),
            col(28, tr!("Integrity"), 74, false, false, false, false),
            col(29, tr!("Description"), 260, false, false, false, true),
            col(30, tr!("Company"), 170, false, false, false, false),
            col(31, tr!("Version"), 110, false, false, false, false),
            col(32, tr!("Image path name"), 320, false, false, false, false),
            col(33, tr!("Command line"), 360, false, false, false, false),
            col(34, tr!("Parent PID"), 74, true, true, false, false),
            col(35, tr!("Cycles"), 120, true, true, false, false),
            col(36, tr!("Virtual size"), 110, true, true, false, false),
            col(37, "GPU", 50, true, true, false, false),
            col(38, tr!("Dedicated GPU memory"), 130, true, true, false, false),
            col(39, tr!("Context switches/sec"), 120, true, true, false, false),
            col(40, tr!("Disk read/sec"), 100, true, true, false, false),
            col(41, tr!("Disk write/sec"), 100, true, true, false, false),
            col(42, tr!("Network send/sec"), 110, true, true, false, false),
            col(43, tr!("Network receive/sec"), 120, true, true, false, false),
            col(44, tr!("Start time"), 140, false, false, false, false),
            col(45, tr!("Average CPU (60 s)"), 110, true, true, false, false),
        ],
        T_SERVICES => vec![
            col(0, tr!("Name"), 170, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Description"), 280, false, false, false, true),
            col(3, tr!("Status"), 90, false, false, false, true),
            col(4, tr!("Group"), 150, false, false, false, true),
            col(5, tr!("Start type"), 90, false, false, false, false),
            col(6, tr!("Log on as"), 160, false, false, false, false),
            col(7, tr!("Image path"), 360, false, false, false, false),
            col(8, tr!("Details"), 400, false, false, false, false),
        ],
        T_STARTUP => vec![
            col(0, tr!("Name"), 240, false, false, false, true),
            col(1, tr!("Publisher"), 190, false, false, false, true),
            col(2, tr!("Status"), 90, false, false, false, true),
            col(3, tr!("Startup impact"), 110, false, false, false, true),
            col(4, tr!("Location"), 190, false, false, false, true),
            col(5, tr!("Command"), 400, false, false, false, true),
            col(6, tr!("Disabled on"), 140, false, false, false, false),
        ],
        T_USERS => vec![
            col(0, tr!("User"), 260, false, false, false, true),
            col(1, tr!("Status"), 110, false, false, false, true),
            col(2, "CPU", 74, true, true, true, true),
            col(3, tr!("Memory"), 92, true, true, true, true),
            col(4, tr!("Disk"), 84, true, true, true, true),
            col(5, tr!("Network"), 84, true, true, true, true),
            col(6, "GPU", 66, true, true, true, false),
            col(7, "ID", 50, true, true, false, true),
            col(8, tr!("Session"), 100, false, false, false, true),
            col(9, tr!("Client name"), 120, false, false, false, false),
        ],
        T_HISTORY => vec![
            col(0, tr!("Name"), 280, false, false, false, true),
            col(1, tr!("CPU time"), 110, true, true, true, true),
            col(2, tr!("Disk I/O"), 110, true, true, true, true),
            col(3, tr!("Network"), 110, true, true, true, true),
            col(4, tr!("Peak memory"), 110, true, true, true, true),
            col(5, tr!("Launches"), 80, true, true, false, true),
            col(6, tr!("Running"), 80, true, true, false, true),
            col(7, tr!("Path"), 340, false, false, false, false),
        ],
        RM_CPU => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Description"), 260, false, false, false, true),
            col(3, tr!("Status"), 90, false, false, false, true),
            col(4, tr!("Threads"), 70, true, true, false, true),
            col(5, "CPU", 54, true, true, false, true),
            col(6, tr!("Average CPU"), 90, true, true, false, true),
            col(7, tr!("Cycles"), 120, true, true, false, false),
            col(8, tr!("Handles"), 70, true, true, false, false),
            col(9, tr!("User"), 110, false, false, false, false),
        ],
        RM_SVC => vec![
            col(0, tr!("Name"), 170, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Description"), 280, false, false, false, true),
            col(3, tr!("Status"), 90, false, false, false, true),
            col(4, tr!("Group"), 150, false, false, false, true),
            col(5, "CPU", 54, true, true, false, true),
            col(6, tr!("Average CPU"), 90, true, true, false, true),
        ],
        RM_HANDLES => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Type"), 110, false, false, false, true),
            col(3, tr!("Handle Name"), 560, false, false, false, true),
            col(4, tr!("Handle"), 80, true, true, false, false),
        ],
        RM_MODULES => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Module Name"), 200, false, false, false, true),
            col(3, tr!("Version"), 130, false, false, false, true),
            col(4, tr!("Full Path"), 420, false, false, false, true),
            col(5, tr!("Base address"), 130, false, false, false, false),
            col(6, tr!("Size"), 90, true, true, false, false),
            col(7, tr!("Description"), 240, false, false, false, false),
        ],
        RM_MEM => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Hard Faults/sec"), 110, true, true, false, true),
            col(3, tr!("Commit (KB)"), 100, true, true, false, true),
            col(4, tr!("Working Set (KB)"), 120, true, true, false, true),
            col(5, tr!("Shareable (KB)"), 110, true, true, false, true),
            col(6, tr!("Private (KB)"), 100, true, true, false, true),
            col(7, tr!("Page faults/sec"), 110, true, true, false, false),
        ],
        RM_DISK => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Read (B/sec)"), 110, true, true, false, true),
            col(3, tr!("Write (B/sec)"), 110, true, true, false, true),
            col(4, tr!("Total (B/sec)"), 110, true, true, false, true),
            col(5, tr!("I/O other (B/sec)"), 120, true, true, false, false),
        ],
        RM_DISK_ACT => vec![
            col(0, tr!("Image"), 180, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("File"), 460, false, false, false, true),
            col(3, tr!("Read (B/sec)"), 100, true, true, false, true),
            col(4, tr!("Write (B/sec)"), 100, true, true, false, true),
            col(5, tr!("Total (B/sec)"), 100, true, true, false, true),
            col(6, tr!("Response Time (ms)"), 130, true, true, false, true),
        ],
        RM_STORAGE => vec![
            col(0, tr!("Logical Disk"), 100, false, false, false, true),
            col(1, tr!("Physical Disk"), 220, false, false, false, true),
            col(2, tr!("Active Time (%)"), 110, true, true, false, true),
            col(3, tr!("Available Space (MB)"), 150, true, true, false, true),
            col(4, tr!("Total Space (MB)"), 130, true, true, false, true),
            col(5, tr!("Disk Queue Length"), 130, true, true, false, true),
            col(6, tr!("File system"), 90, false, false, false, true),
            col(7, tr!("Label"), 150, false, false, false, true),
        ],
        RM_NET => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Send (B/sec)"), 110, true, true, false, true),
            col(3, tr!("Receive (B/sec)"), 120, true, true, false, true),
            col(4, tr!("Total (B/sec)"), 110, true, true, false, true),
            col(5, tr!("TCP connections"), 110, true, true, false, true),
        ],
        RM_NET_ACT => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Address"), 300, false, false, false, true),
            col(3, tr!("Send (B/sec)"), 110, true, true, false, true),
            col(4, tr!("Receive (B/sec)"), 120, true, true, false, true),
            col(5, tr!("Total (B/sec)"), 110, true, true, false, true),
            col(6, tr!("Protocol"), 70, false, false, false, true),
        ],
        RM_TCP => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Local Address"), 200, false, false, false, true),
            col(3, tr!("Local Port"), 80, true, true, false, true),
            col(4, tr!("Remote Address"), 220, false, false, false, true),
            col(5, tr!("Remote Port"), 90, true, true, false, true),
            col(6, tr!("State"), 110, false, false, false, true),
        ],
        RM_LISTEN => vec![
            col(0, tr!("Image"), 200, false, false, false, true),
            col(1, "PID", 64, true, true, false, true),
            col(2, tr!("Address"), 220, false, false, false, true),
            col(3, tr!("Port"), 70, true, true, false, true),
            col(4, tr!("Protocol"), 80, false, false, false, true),
        ],
        T_GPU => super::gpu_page::gpu_columns(),
        T_VIRT => super::virt_page::virt_columns(),
        _ => vec![col(0, tr!("Name"), 200, false, false, false, true)],
    }
}

pub fn init_tables(tables: &mut [Table], s: &Settings) {
    tables[T_PROC].tall_header = true;
    tables[T_PROC].default_expanded = s.grouping == Grouping::Tree;
    tables[T_DETAILS].sort_col = Some(0);
    tables[T_SERVICES].sort_col = Some(0);
    tables[T_STARTUP].sort_col = Some(0);
    tables[T_HISTORY].sort_col = Some(1);
    tables[T_HISTORY].sort_desc = true;
    tables[T_USERS].tall_header = true;
    tables[T_USERS].default_expanded = false;
    tables[T_VIRT].default_expanded = true;
    tables[T_VIRT].empty_text = tr!("No virtual machines, WSL distributions or containers found.");
    tables[T_GPU].sort_col = Some(5);
    tables[T_GPU].sort_desc = true;
    tables[T_GPU].empty_text = tr!("No process is using this GPU right now. Switch to \"All processes\" to list idle GPU contexts.");
    for t in [RM_CPU, RM_MEM, RM_DISK, RM_NET] {
        tables[t].checks = true;
        tables[t].checked_first = true;
    }
    tables[RM_CPU].sort_col = Some(6);
    tables[RM_CPU].sort_desc = true;
    tables[RM_SVC].sort_col = Some(6);
    tables[RM_SVC].sort_desc = true;
    tables[RM_MEM].sort_col = Some(3);
    tables[RM_MEM].sort_desc = true;
    tables[RM_DISK].sort_col = Some(4);
    tables[RM_DISK].sort_desc = true;
    tables[RM_DISK_ACT].sort_col = Some(5);
    tables[RM_DISK_ACT].sort_desc = true;
    tables[RM_NET].sort_col = Some(4);
    tables[RM_NET].sort_desc = true;
    tables[RM_NET_ACT].sort_col = Some(5);
    tables[RM_NET_ACT].sort_desc = true;
    tables[RM_TCP].sort_col = Some(0);
    tables[RM_LISTEN].sort_col = Some(3);
    tables[RM_STORAGE].sort_col = Some(0);
    tables[RM_HANDLES].empty_text = tr!("Check processes in the Processes section above, or search all handles by name.");
    tables[RM_MODULES].empty_text = tr!("Check processes in the Processes section above to list their modules.");
    // restore saved column layouts
    let restore = |t: &mut Table, ids: &Vec<u16>| {
        if ids.is_empty() {
            return;
        }
        let mut vis: Vec<usize> = ids.iter().filter_map(|&id| t.col_index(id)).collect();
        if !vis.contains(&0) {
            vis.insert(0, 0);
        }
        t.visible = vis;
    };
    restore(&mut tables[T_DETAILS], &s.details_cols);
    restore(&mut tables[T_PROC], &s.proc_cols);
    for &(key, w) in &s.col_widths {
        let ti = (key >> 8) as usize;
        let id = key & 0xff;
        if ti < tables.len() {
            if let Some(c) = tables[ti].col_index(id) {
                tables[ti].widths[c] = w.max(30);
            }
        }
    }
}

fn status_text(st: Status) -> &'static str {
    match st {
        Status::Running => "",
        Status::Suspended => tr!("Suspended"),
        Status::NotResponding => tr!("Not responding"),
        Status::Efficiency => tr!("Efficiency mode"),
    }
}

fn status_style(st: Status) -> RowStyle {
    match st {
        Status::Suspended => RowStyle::Accent,
        Status::NotResponding => RowStyle::Warn,
        _ => RowStyle::Normal,
    }
}

pub fn proc_matches(p: &Proc, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    p.name.to_lowercase().contains(q)
        || p.st.description.to_lowercase().contains(q)
        || p.st.company.to_lowercase().contains(q)
        || p.pid.to_string() == q
        || p.window.as_ref().map(|w| w.1.to_lowercase().contains(q)).unwrap_or(false)
}

const KEY_GROUP: u64 = 1 << 62;
const KEY_SECTION: u64 = 1 << 61;

impl App {
    fn table_style(&self, t: usize) -> TableStyle {
        let tall = self.tables[t].tall_header && !self.th.classic;
        TableStyle {
            row_h: self.row_h(),
            header_h: self.g.s(if tall { 58 } else if self.th.classic { 24 } else { 32 }),
            heat: self.s.heatmap,
            section_font: if self.th.classic { F_UI_SEMI } else { F_SECTION },
            icon: self.g.s(16),
            zebra: false,
        }
    }

    pub fn draw_one_table(&mut self, t: usize, r: Rect) {
        if self.dirty[t] {
            self.build_table(t);
            self.dirty[t] = false;
        }
        let st = self.table_style(t);
        let hover = self.hover_row.filter(|(ht, _)| *ht == t).map(|(_, i)| i);
        let focused = self.focus_table == t && unsafe { GetFocus() } == self.hwnd;
        if self.th.classic {
            // classic tall header shows totals inline: "CPU 12%"
            self.tables[t].tall_header = false;
        } else if t == T_PROC || t == T_USERS {
            self.tables[t].tall_header = true;
        }
        draw_table(&self.g, &mut self.tables[t], r, &self.th, &st, hover, focused);
        self.hit(r, Hit::Table(t));
    }

    pub fn draw_table_page(&mut self, body: Rect) {
        let t = match self.page {
            P_PROCESSES => T_PROC,
            P_DETAILS => T_DETAILS,
            P_SERVICES => T_SERVICES,
            P_STARTUP => T_STARTUP,
            P_USERS => T_USERS,
            _ => T_HISTORY,
        };
        let mut r = body;
        let th = self.th.clone();
        if t == T_HISTORY || t == T_STARTUP {
            let info_h = self.g.s(34);
            let ir = rc(r.left + self.g.s(16), r.top, r.right - self.g.s(16), r.top + info_h);
            let text = if t == T_HISTORY {
                tf!("Resource usage since Rusty Task Manager started ({0}). Values accumulate while Rusty Task Manager runs.", fmt_filetime(self.session_start))
            } else {
                let n = self.startup.len();
                let en = self.startup.iter().filter(|s| s.enabled).count();
                tf!("{0} startup apps, {1} enabled. Changes apply at the next sign-in.", n, en)
            };
            self.g.text(ir, &text, F_UI, th.text2, AL_LEFT);
            r.top += info_h;
        }
        if (t == T_PROC || t == T_DETAILS) && self.baseline.is_some() {
            r.top = self.draw_hide_banner(r);
        }
        self.draw_one_table(t, r);
    }

    /// True when "Hide current" is off, or the process started after it was turned on.
    pub fn is_new_proc(&self, p: &Proc) -> bool {
        match &self.baseline {
            Some((seen, _)) => !seen.contains(&(p.pid, p.create_time)),
            None => true,
        }
    }

    /// Accent strip above the list while "Hide current" is on; returns the new top.
    fn draw_hide_banner(&mut self, r: Rect) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let Some((seen, since)) = &self.baseline else { return r.top };
        let hidden = seen.len();
        let since = *since;
        let new = self.snap.procs.iter().filter(|p| p.pid != 0 && self.is_new_proc(p)).count();
        let h = s(40);
        let br = rc(r.left + s(12), r.top + s(4), r.right - s(12), r.top + h);
        self.g.round_rect(br, s(6), blend(th.content, th.accent, 0.14), Some(blend(th.content, th.accent, 0.45)));
        self.g.icon_glyph(rc(br.left + s(10), br.top, br.left + s(34), br.bottom), '\u{ED1A}', 14, th.accent);
        let msg = tf!("Showing only processes started after {0} — {1} new · {2} that were already running are hidden", fmt_filetime(since), new, hidden);
        let bw = self.button_width(tr!("Show all"), true);
        let btn = rc(br.right - bw - s(6), br.top + s(4), br.right - s(6), br.bottom - s(4));
        self.g.text(rc(br.left + s(38), br.top, btn.left - s(8), br.bottom), &msg, F_UI, th.text, AL_LEFT);
        self.draw_button(btn, tr!("Show all"), Some('\u{E7B3}'), Hit::Cmd(Cmd::HideCurrent), true, true);
        br.bottom + s(6)
    }

    pub fn build_table(&mut self, t: usize) {
        match t {
            T_PROC => self.build_processes(),
            T_DETAILS => self.build_details(),
            T_SERVICES => self.build_services(),
            T_STARTUP => self.build_startup(),
            T_USERS => self.build_users(),
            T_HISTORY => self.build_history(),
            T_GPU => self.build_gpu_table(),
            T_VIRT => self.build_virt_table(),
            _ => self.build_resmon_table(t),
        }
    }

    fn proc_row(&self, p: &Proc, label: Option<&str>) -> Row {
        let ncols = self.tables[T_PROC].cols.len();
        let mut r = Row::new(p.pid as u64, ncols);
        let total = self.snap.mem.all() as f64;
        let name = label.map(|s| s.to_string()).unwrap_or_else(|| {
            let d = p.display_name();
            if p.st.arch == "x86" && !d.contains("32 bit") {
                tf!("{0} (32 bit)", d)
            } else {
                d.to_string()
            }
        });
        r.set(PC_NAME as usize, name, 0.0);
        r.set(PC_STATUS as usize, status_text(p.status), 0.0);
        r.style = status_style(p.status);
        r.set(PC_PID as usize, if p.pid == PID_INTERRUPTS { "-".to_string() } else { p.pid.to_string() }, p.pid as f64);
        r.txt(PC_PUBLISHER as usize, p.st.company.clone());
        r.txt(PC_TYPE as usize, match p.category {
            Category::App => tr!("App"),
            Category::Background => tr!("Background process"),
            Category::Windows => tr!("Windows process"),
        });
        r.txt(PC_PNAME as usize, p.name.clone());
        r.set(PC_CPU as usize, fmt_pct(p.cpu), p.cpu as f64);
        let mem = if crate::sys::virt::vm_role(&p.name).map(|v| v.guest).unwrap_or(false) { p.ws.max(p.private_ws) } else { p.private_ws };
        r.set(PC_MEM as usize, fmt_mb(mem), mem as f64);
        r.set(PC_DISK as usize, fmt_rate_mbs(p.disk_rate()), p.disk_rate());
        r.set(PC_NET as usize, fmt_mbps(p.net_rate() * 8.0), p.net_rate());
        r.set(PC_GPU as usize, fmt_pct(p.gpu), p.gpu as f64);
        r.txt(PC_GPUENG as usize, p.gpu_engine.clone());
        r.txt(PC_CMD as usize, p.st.cmdline.clone());
        r.set(PC_THREADS as usize, p.threads.to_string(), p.threads as f64);
        r.set(PC_HANDLES as usize, p.handles.to_string(), p.handles as f64);
        r.set(PC_COMMIT as usize, fmt_mb(p.commit), p.commit as f64);
        r.heat[PC_COMMIT as usize] = (p.commit as f64 / (total * 0.15)).min(1.0) as f32;
        r.heat[PC_CPU as usize] = p.cpu / 100.0;
        r.heat[PC_MEM as usize] = (mem as f64 / (total * 0.15)).min(1.0) as f32;
        r.heat[PC_DISK as usize] = (p.disk_rate() / (20.0 * 1048576.0)).min(1.0) as f32;
        r.heat[PC_NET as usize] = (p.net_rate() * 8.0 / 10_000_000.0).min(1.0) as f32;
        r.heat[PC_GPU as usize] = p.gpu / 100.0;
        r.icon = p.st.icon;
        r.pids = vec![p.pid];
        r
    }

    fn group_row(&self, key: u64, name: &str, members: &[&Proc]) -> Row {
        let ncols = self.tables[T_PROC].cols.len();
        let total = self.snap.mem.all() as f64;
        let mut r = Row::new(key, ncols);
        let cpu: f32 = members.iter().map(|p| p.cpu).sum::<f32>().min(100.0);
        let mem: u64 = members.iter().map(|p| if crate::sys::virt::vm_role(&p.name).map(|v| v.guest).unwrap_or(false) { p.ws.max(p.private_ws) } else { p.private_ws }).sum();
        let disk: f64 = members.iter().map(|p| p.disk_rate()).sum();
        let net: f64 = members.iter().map(|p| p.net_rate()).sum();
        let gpu: f32 = members.iter().map(|p| p.gpu).fold(0.0, f32::max);
        let first = members[0];
        r.set(PC_NAME as usize, format!("{} ({})", name, members.len()), 0.0);
        let st = if members.iter().all(|p| p.status == Status::Suspended) {
            Status::Suspended
        } else if members.iter().any(|p| p.status == Status::NotResponding) {
            Status::NotResponding
        } else if members.iter().all(|p| p.status == Status::Efficiency) {
            Status::Efficiency
        } else {
            Status::Running
        };
        r.set(PC_STATUS as usize, status_text(st), 0.0);
        r.style = status_style(st);
        r.set(PC_PID as usize, String::new(), first.pid as f64);
        r.txt(PC_PUBLISHER as usize, first.st.company.clone());
        r.txt(PC_PNAME as usize, first.name.clone());
        r.set(PC_CPU as usize, fmt_pct(cpu), cpu as f64);
        r.set(PC_MEM as usize, fmt_mb(mem), mem as f64);
        r.set(PC_DISK as usize, fmt_rate_mbs(disk), disk);
        r.set(PC_NET as usize, fmt_mbps(net * 8.0), net);
        r.set(PC_GPU as usize, fmt_pct(gpu), gpu as f64);
        let eng = members.iter().max_by(|a, b| a.gpu.total_cmp(&b.gpu)).map(|p| p.gpu_engine.clone()).unwrap_or_default();
        r.txt(PC_GPUENG as usize, eng);
        let th: u32 = members.iter().map(|p| p.threads).sum();
        let hd: u32 = members.iter().map(|p| p.handles).sum();
        r.set(PC_THREADS as usize, th.to_string(), th as f64);
        r.set(PC_HANDLES as usize, hd.to_string(), hd as f64);
        let commit: u64 = members.iter().map(|p| p.commit).sum();
        r.set(PC_COMMIT as usize, fmt_mb(commit), commit as f64);
        r.heat[PC_COMMIT as usize] = (commit as f64 / (total * 0.15)).min(1.0) as f32;
        r.heat[PC_CPU as usize] = cpu / 100.0;
        r.heat[PC_MEM as usize] = (mem as f64 / (total * 0.15)).min(1.0) as f32;
        r.heat[PC_DISK as usize] = (disk / (20.0 * 1048576.0)).min(1.0) as f32;
        r.heat[PC_NET as usize] = (net * 8.0 / 10_000_000.0).min(1.0) as f32;
        r.heat[PC_GPU as usize] = gpu / 100.0;
        r.icon = first.st.icon;
        r.pids = members.iter().map(|p| p.pid).collect();
        r
    }

    fn build_processes(&mut self) {
        let sn = self.snap.clone();
        let q = self.search.clone();
        let ncols = self.tables[T_PROC].cols.len();
        // header totals
        let mem_pct = sn.mem.used_pct();
        let speed: f64 = sn.nets.iter().map(|n| n.st.link_speed as f64).filter(|&s| s > 0.0).fold(0.0, f64::max);
        let net_pct = if speed > 0.0 { sn.nets.iter().map(|n| n.send + n.recv).fold(0.0, f64::max) / speed * 100.0 } else { 0.0 };
        {
            let t = &mut self.tables[T_PROC];
            for (i, c) in t.cols.iter().enumerate() {
                t.totals[i] = match c.id {
                    PC_CPU => format!("{:.0}%", sn.cpu.total),
                    PC_MEM => format!("{:.0}%", mem_pct),
                    PC_COMMIT => format!("{:.0}%", if sn.mem.d.commit_limit > 0 { sn.mem.d.commit as f64 / sn.mem.d.commit_limit as f64 * 100.0 } else { 0.0 }),
                    PC_DISK => format!("{:.0}%", sn.disk_total),
                    PC_NET => format!("{:.0}%", net_pct),
                    PC_GPU => format!("{:.0}%", sn.gpu_total),
                    _ => String::new(),
                };
            }
        }
        let hiding = self.baseline.is_some();
        self.tables[T_PROC].empty_text = if hiding { tr!("Nothing new yet. Open an app or run a command and it will appear here.") } else { "" };
        let procs: Vec<&Proc> = sn.procs.iter().filter(|p| p.pid != 0 && proc_matches(p, &q) && self.is_new_proc(p)).collect();
        let nodes = match self.s.grouping {
            Grouping::Flat => procs.iter().map(|p| Node::leaf(self.proc_row(p, None))).collect(),
            Grouping::Tree if q.is_empty() => {
                let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, *p)).collect();
                let mut children: HashMap<u32, Vec<&Proc>> = HashMap::new();
                let mut roots = Vec::new();
                for p in &procs {
                    match by_pid.get(&p.ppid) {
                        Some(parent) if parent.pid != p.pid && parent.create_time <= p.create_time && p.pid != PID_INTERRUPTS => children.entry(p.ppid).or_default().push(p),
                        _ => roots.push(*p),
                    }
                }
                fn build(app: &App, p: &Proc, children: &HashMap<u32, Vec<&Proc>>, depth: u8) -> Node {
                    let mut row = app.proc_row(p, Some(&format!("{}", p.name)));
                    row.depth = depth;
                    let kids = children.get(&p.pid).map(|v| v.iter().map(|c| build(app, c, children, depth.saturating_add(1).min(30))).collect()).unwrap_or_default();
                    Node { row, children: kids }
                }
                roots.iter().map(|p| build(self, p, &children, 0)).collect()
            }
            _ => {
                // group by executable within category sections
                let mut groups: Vec<(String, Vec<&Proc>)> = Vec::new();
                let mut index: HashMap<String, usize> = HashMap::new();
                for p in &procs {
                    let key = if p.pid == 4 || p.pid == PID_INTERRUPTS { format!("{}#{}", p.name, p.pid) } else { p.name.to_lowercase() };
                    let i = *index.entry(key.clone()).or_insert_with(|| {
                        groups.push((key, Vec::new()));
                        groups.len() - 1
                    });
                    groups[i].1.push(p);
                }
                let mut sections: [Vec<Node>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
                for (key, members) in groups {
                    let cat = if crate::sys::virt::vm_role(&members[0].name).is_some() {
                        3
                    } else if members.iter().any(|p| p.category == Category::App) {
                        0
                    } else if members.iter().all(|p| p.category == Category::Windows) {
                        2
                    } else {
                        1
                    };
                    let first = members[0];
                    let name = first.display_name().to_string();
                    let name = if first.st.arch == "x86" && !name.contains("32 bit") { tf!("{0} (32 bit)", name) } else { name };
                    if members.len() == 1 {
                        let mut row = self.proc_row(first, Some(&name));
                        row.depth = 0;
                        let kids = if let Some((_, title)) = &first.window {
                            // like Task Manager, an app expands to its window
                            let mut wr = Row::new(first.pid as u64 | 1 << 60, ncols);
                            wr.txt(0, title.clone());
                            wr.depth = 1;
                            wr.pids = vec![first.pid];
                            vec![Node::leaf(wr)]
                        } else {
                            Vec::new()
                        };
                        sections[cat].push(Node { row, children: kids });
                    } else {
                        let gk = fnv(&key) & (KEY_GROUP - 1) | KEY_GROUP;
                        let mut row = self.group_row(gk, &name, &members);
                        row.depth = 0;
                        let kids = members
                            .iter()
                            .map(|p| {
                                let label = p.window.as_ref().map(|w| w.1.clone()).unwrap_or_else(|| p.display_name().to_string());
                                let mut r = self.proc_row(p, Some(&label));
                                r.depth = 1;
                                Node::leaf(r)
                            })
                            .collect();
                        sections[cat].push(Node { row, children: kids });
                    }
                }
                if q.is_empty() && !hiding {
                    if let Some(n) = self.vm_memory_node(ncols) {
                        sections[3].push(n);
                    }
                }
                let titles = [tr!("Apps"), tr!("Background processes"), tr!("Windows processes"), tr!("Virtual machines & containers")];
                let mut out = Vec::new();
                for (i, sec) in sections.into_iter().enumerate() {
                    if sec.is_empty() {
                        continue;
                    }
                    let mut r = Row::new(KEY_SECTION | i as u64, ncols);
                    r.kind = RowKind::Section;
                    r.txt(0, format!("{} ({})", titles[i], sec.len()));
                    out.push(Node::leaf(r));
                    out.extend(sec);
                }
                out
            }
        };
        self.tables[T_PROC].set_nodes(nodes);
    }

    fn build_details(&mut self) {
        let sn = self.snap.clone();
        let q = self.search.clone();
        let ncols = self.tables[T_DETAILS].cols.len();
        let mut nodes = Vec::with_capacity(sn.procs.len());
        self.tables[T_DETAILS].empty_text = if self.baseline.is_some() { tr!("Nothing new yet. Open an app or run a command and it will appear here.") } else { "" };
        for p in sn.procs.iter().filter(|p| p.pid != PID_INTERRUPTS && proc_matches(p, &q) && self.is_new_proc(p)) {
            let mut r = Row::new(p.pid as u64, ncols);
            let name = if p.pid == 0 { tr!("System Idle Process").to_string() } else { p.name.clone() };
            r.set(0, name, 0.0);
            r.set(1, p.pid.to_string(), p.pid as f64);
            r.txt(2, match p.status {
                Status::Suspended => tr!("Suspended"),
                Status::NotResponding => tr!("Not responding"),
                _ => tr!("Running"),
            });
            r.style = status_style(p.status);
            r.txt(3, p.st.user.clone());
            r.set(4, p.session.to_string(), p.session as f64);
            r.set(5, format!("{:02.0}", p.cpu.min(99.0)), p.cpu as f64);
            r.set(6, fmt_duration_100ns(p.cpu_time), p.cpu_time as f64);
            r.set(7, fmt_kb(p.private_ws), p.private_ws as f64);
            r.set(8, fmt_kb(p.ws), p.ws as f64);
            r.set(9, fmt_kb(p.peak_ws), p.peak_ws as f64);
            r.set(10, fmt_kb(p.commit), p.commit as f64);
            r.set(11, fmt_kb(p.paged_pool), p.paged_pool as f64);
            r.set(12, fmt_kb(p.np_pool), p.np_pool as f64);
            r.set(13, fmt_thousands(p.page_faults as u64), p.page_faults as f64);
            r.set(14, format!("{:.0}", p.pf_rate), p.pf_rate as f64);
            r.set(15, format!("{:.0}", p.hf_rate), p.hf_rate as f64);
            r.txt(16, match p.base_prio {
                0..=4 => tr!("Low"),
                5..=6 => tr!("Below normal"),
                7..=8 => tr!("Normal"),
                9..=10 => tr!("Above normal"),
                11..=15 => tr!("High"),
                _ => tr!("Realtime"),
            });
            r.set(17, fmt_thousands(p.handles as u64), p.handles as f64);
            r.set(18, p.threads.to_string(), p.threads as f64);
            r.set(19, p.gdi.to_string(), p.gdi as f64);
            r.set(20, p.user_objs.to_string(), p.user_objs as f64);
            r.set(21, fmt_thousands(p.read_ops), p.read_ops as f64);
            r.set(22, fmt_thousands(p.write_ops), p.write_ops as f64);
            r.set(23, fmt_thousands(p.io_read), p.io_read as f64);
            r.set(24, fmt_thousands(p.io_write), p.io_write as f64);
            r.set(25, fmt_thousands(p.io_other), p.io_other as f64);
            r.txt(26, p.st.arch);
            r.txt(27, match p.st.elevated {
                Some(true) => tr!("Yes"),
                Some(false) => tr!("No"),
                None => "",
            });
            r.txt(28, p.st.integrity);
            r.txt(29, if p.pid == 0 { tr!("Percentage of time the processor is idle").to_string() } else { p.st.description.clone() });
            r.txt(30, p.st.company.clone());
            r.txt(31, p.st.version.clone());
            r.txt(32, p.st.path.clone());
            r.txt(33, p.st.cmdline.clone());
            r.set(34, p.ppid.to_string(), p.ppid as f64);
            r.set(35, fmt_thousands(p.cycles), p.cycles as f64);
            r.set(36, fmt_kb(p.virt), p.virt as f64);
            r.set(37, format!("{:02.0}", p.gpu.min(99.0)), p.gpu as f64);
            r.set(38, fmt_kb(p.gpu_mem), p.gpu_mem as f64);
            r.set(39, format!("{:.0}", p.ctx_rate), p.ctx_rate as f64);
            r.set(40, fmt_rate_auto(p.disk_read), p.disk_read);
            r.set(41, fmt_rate_auto(p.disk_write), p.disk_write);
            r.set(42, fmt_rate_auto(p.net_send), p.net_send);
            r.set(43, fmt_rate_auto(p.net_recv), p.net_recv);
            r.set(44, fmt_filetime(p.create_time), p.create_time as f64);
            r.set(45, format!("{:.2}", p.cpu_avg), p.cpu_avg as f64);
            r.icon = p.st.icon;
            r.pids = vec![p.pid];
            nodes.push(Node::leaf(r));
        }
        self.tables[T_DETAILS].set_nodes(nodes);
    }

    fn build_services(&mut self) {
        let sn = self.snap.clone();
        let q = self.search.clone();
        let ncols = self.tables[T_SERVICES].cols.len();
        let nodes = sn
            .services
            .iter()
            .enumerate()
            .filter(|(_, s)| q.is_empty() || s.name.to_lowercase().contains(&q) || s.display.to_lowercase().contains(&q) || (s.pid != 0 && s.pid.to_string() == q))
            .map(|(i, s)| {
                let mut r = Row::new(fnv(&s.name), ncols);
                r.set(0, s.name.clone(), 0.0);
                r.set(1, if s.pid != 0 { s.pid.to_string() } else { String::new() }, s.pid as f64);
                r.txt(2, s.display.clone());
                r.txt(3, admin::state_name(s.state));
                r.txt(4, s.group.clone());
                r.txt(5, admin::start_type_name(s.start_type));
                r.txt(6, s.account.clone());
                r.txt(7, s.path.clone());
                r.txt(8, s.description.clone());
                r.icon = 0;
                r.pids = if s.pid != 0 { vec![s.pid] } else { Vec::new() };
                r.data = i;
                if s.state == SERVICE_STOPPED {
                    r.style = RowStyle::Dim;
                }
                Node::leaf(r)
            })
            .collect();
        self.tables[T_SERVICES].set_nodes(nodes);
    }

    fn build_startup(&mut self) {
        let q = self.search.clone();
        let ncols = self.tables[T_STARTUP].cols.len();
        let nodes = self
            .startup
            .iter()
            .enumerate()
            .filter(|(_, s)| q.is_empty() || s.name.to_lowercase().contains(&q) || s.publisher.to_lowercase().contains(&q) || s.command.to_lowercase().contains(&q))
            .map(|(i, s)| {
                let mut r = Row::new(fnv(&format!("{}|{}", s.location, s.approved_value)), ncols);
                r.set(0, s.name.clone(), 0.0);
                r.txt(1, s.publisher.clone());
                r.txt(2, if s.enabled { tr!("Enabled") } else { tr!("Disabled") });
                r.txt(3, if s.enabled { tr!("Not measured") } else { tr!("None") });
                r.txt(4, s.location.clone());
                r.txt(5, s.command.clone());
                r.set(6, if s.enabled { String::new() } else { fmt_filetime(s.disabled_time) }, s.disabled_time as f64);
                r.icon = s.icon;
                r.data = i;
                if !s.enabled {
                    r.style = RowStyle::Dim;
                }
                Node::leaf(r)
            })
            .collect();
        self.tables[T_STARTUP].set_nodes(nodes);
    }

    fn build_users(&mut self) {
        let sn = self.snap.clone();
        let ncols = self.tables[T_USERS].cols.len();
        let total = sn.mem.all() as f64;
        let mut nodes = Vec::new();
        let mem_pct = sn.mem.used_pct();
        {
            let t = &mut self.tables[T_USERS];
            t.totals[2] = format!("{:.0}%", sn.cpu.total);
            t.totals[3] = format!("{:.0}%", mem_pct);
            t.totals[4] = format!("{:.0}%", sn.disk_total);
            t.totals[5] = String::new();
            t.totals[6] = format!("{:.0}%", sn.gpu_total);
        }
        for s in sn.sessions.iter() {
            let members: Vec<&Proc> = sn.procs.iter().filter(|p| p.session == s.id && p.pid != PID_INTERRUPTS && p.st.user.eq_ignore_ascii_case(&s.user)).collect();
            let cpu: f32 = members.iter().map(|p| p.cpu).sum::<f32>().min(100.0);
            let mem: u64 = members.iter().map(|p| p.private_ws).sum();
            let disk: f64 = members.iter().map(|p| p.disk_rate()).sum();
            let net: f64 = members.iter().map(|p| p.net_rate()).sum();
            let gpu: f32 = members.iter().map(|p| p.gpu).fold(0.0, f32::max);
            let mut r = Row::new(KEY_GROUP | s.id as u64, ncols);
            r.set(0, format!("{} ({})", s.user, members.len()), 0.0);
            r.txt(1, s.state);
            r.set(2, fmt_pct(cpu), cpu as f64);
            r.set(3, fmt_mb(mem), mem as f64);
            r.set(4, fmt_rate_mbs(disk), disk);
            r.set(5, fmt_mbps(net * 8.0), net);
            r.set(6, fmt_pct(gpu), gpu as f64);
            r.set(7, s.id.to_string(), s.id as f64);
            r.txt(8, s.station.clone());
            r.txt(9, s.client.clone());
            r.heat[2] = cpu / 100.0;
            r.heat[3] = (mem as f64 / (total * 0.5)).min(1.0) as f32;
            r.heat[4] = (disk / (20.0 * 1048576.0)).min(1.0) as f32;
            r.heat[5] = (net * 8.0 / 10_000_000.0).min(1.0) as f32;
            r.heat[6] = gpu / 100.0;
            r.data = s.id as usize;
            r.icon = app_icon(self.g.s(16));
            let kids = members
                .iter()
                .map(|p| {
                    let mut c = Row::new(p.pid as u64, ncols);
                    c.set(0, p.display_name().to_string(), 0.0);
                    c.set(2, fmt_pct(p.cpu), p.cpu as f64);
                    c.set(3, fmt_mb(p.private_ws), p.private_ws as f64);
                    c.set(4, fmt_rate_mbs(p.disk_rate()), p.disk_rate());
                    c.set(5, fmt_mbps(p.net_rate() * 8.0), p.net_rate());
                    c.set(6, fmt_pct(p.gpu), p.gpu as f64);
                    c.heat[2] = p.cpu / 100.0;
                    c.heat[3] = (p.private_ws as f64 / (total * 0.15)).min(1.0) as f32;
                    c.heat[4] = (p.disk_rate() / (20.0 * 1048576.0)).min(1.0) as f32;
                    c.heat[5] = (p.net_rate() * 8.0 / 10_000_000.0).min(1.0) as f32;
                    c.heat[6] = p.gpu / 100.0;
                    c.icon = p.st.icon;
                    c.depth = 1;
                    c.pids = vec![p.pid];
                    Node::leaf(c)
                })
                .collect();
            nodes.push(Node { row: r, children: kids });
        }
        self.tables[T_USERS].set_nodes(nodes);
    }

    fn build_history(&mut self) {
        let sn = self.snap.clone();
        let q = self.search.clone();
        let ncols = self.tables[T_HISTORY].cols.len();
        let max_cpu = sn.app_history.iter().map(|a| a.cpu_time).max().unwrap_or(1).max(1) as f64;
        let max_disk = sn.app_history.iter().map(|a| a.disk_bytes).max().unwrap_or(1).max(1) as f64;
        let max_net = sn.app_history.iter().map(|a| a.net_bytes).max().unwrap_or(1).max(1) as f64;
        let max_mem = sn.app_history.iter().map(|a| a.peak_ws).max().unwrap_or(1).max(1) as f64;
        let nodes = sn
            .app_history
            .iter()
            .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q) || a.key.contains(&q))
            .map(|a| {
                let mut r = Row::new(fnv(&a.key), ncols);
                r.set(0, if a.name.is_empty() { a.key.clone() } else { a.name.clone() }, 0.0);
                r.set(1, fmt_duration_100ns(a.cpu_time), a.cpu_time as f64);
                r.set(2, fmt_bytes(a.disk_bytes), a.disk_bytes as f64);
                r.set(3, fmt_bytes(a.net_bytes), a.net_bytes as f64);
                r.set(4, fmt_mb(a.peak_ws), a.peak_ws as f64);
                r.set(5, a.launches.to_string(), a.launches as f64);
                r.set(6, if a.running > 0 { a.running.to_string() } else { "Exited".into() }, a.running as f64);
                r.txt(7, a.path.clone());
                r.heat[1] = (a.cpu_time as f64 / max_cpu) as f32;
                r.heat[2] = (a.disk_bytes as f64 / max_disk) as f32;
                r.heat[3] = (a.net_bytes as f64 / max_net) as f32;
                r.heat[4] = (a.peak_ws as f64 / max_mem) as f32;
                r.icon = a.icon;
                if a.running == 0 {
                    r.style = RowStyle::Dim;
                }
                Node::leaf(r)
            })
            .collect();
        self.tables[T_HISTORY].set_nodes(nodes);
    }

    pub fn selected_startup(&self) -> Option<&StartupItem> {
        if self.page != P_STARTUP {
            return None;
        }
        let r = self.tables[T_STARTUP].selected_row()?;
        self.startup.get(r.data)
    }

    pub fn selected_service(&self) -> Option<&Service> {
        let t = if self.page == P_RESMON { RM_SVC } else { T_SERVICES };
        let r = self.tables[t].selected_row()?;
        let name_col = 0;
        let name = &r.cells[name_col];
        self.snap.services.iter().find(|s| &s.name == name)
    }

    pub fn find_proc(&self, pid: u32) -> Option<&Proc> {
        self.snap.procs.iter().find(|p| p.pid == pid)
    }

    // -----------------------------------------------------------------------------------------
    // Actions
    // -----------------------------------------------------------------------------------------

    pub fn view_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::EndTask => self.end_selected(false),
            Cmd::EndTree => self.end_selected(true),
            Cmd::Efficiency => {
                let pids = self.selection_pids();
                let on = !pids.iter().all(|&p| self.find_proc(p).map(|x| x.status == Status::Efficiency).unwrap_or(false));
                let mut err = None;
                for p in &pids {
                    if let Err(e) = procs::set_efficiency(*p, on) {
                        err = Some(e);
                    }
                }
                if let Some(e) = err {
                    self.set_status(procs::error_text(e));
                } else {
                    self.set_status(if on { tr!("Efficiency mode enabled") } else { tr!("Efficiency mode disabled") });
                }
                self.ctl.wake();
            }
            Cmd::Suspend | Cmd::Resume => {
                for p in self.selection_pids() {
                    if let Err(e) = procs::suspend(p, c == Cmd::Resume) {
                        self.set_status(procs::error_text(e));
                    }
                }
                self.ctl.wake();
            }
            Cmd::SvcStart | Cmd::SvcStop | Cmd::SvcRestart => {
                let Some(name) = self.selected_service().map(|s| s.name.clone()) else { return };
                let res = match c {
                    Cmd::SvcStart => admin::control_service(&name, true),
                    Cmd::SvcStop => admin::control_service(&name, false),
                    _ => {
                        let r = admin::control_service(&name, false);
                        if r.is_ok() {
                            for _ in 0..50 {
                                if admin::service_state(&name) == SERVICE_STOPPED {
                                    break;
                                }
                                unsafe { Sleep(100) };
                            }
                            admin::control_service(&name, true)
                        } else {
                            r
                        }
                    }
                };
                match res {
                    Ok(()) => self.set_status(tf!("{0}: request sent", name)),
                    Err(e) => {
                        message_box(self.hwnd, &tf!("Could not control service '{0}'.\n\n{1}", name, procs::error_text(e)), "Rusty Task Manager", MB_OK | MB_ICONERROR);
                    }
                }
                self.ctl.wake();
            }
            Cmd::StartupEnable | Cmd::StartupDisable => {
                let Some(item) = self.selected_startup().cloned() else { return };
                match admin::set_startup_enabled(&item, c == Cmd::StartupEnable) {
                    Ok(()) => self.reload_startup(),
                    Err(e) => {
                        message_box(self.hwnd, &tf!("Could not change '{0}'.\n\n{1}", item.name, procs::error_text(e)), "Rusty Task Manager", MB_OK | MB_ICONERROR);
                    }
                }
                self.invalidate();
            }
            Cmd::OpenLocation => {
                if let Some(path) = self.selected_path() {
                    shell_open(self.hwnd, "open", "explorer.exe", &format!("/select,\"{}\"", path));
                }
            }
            Cmd::Properties => {
                if let Some(path) = self.selected_path() {
                    let verb = wz("properties");
                    let file = wz(&path);
                    let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
                    sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
                    sei.fMask = SEE_MASK_INVOKEIDLIST;
                    sei.hwnd = self.hwnd;
                    sei.lpVerb = verb.as_ptr();
                    sei.lpFile = file.as_ptr();
                    sei.nShow = SW_SHOW;
                    unsafe { ShellExecuteExW(&mut sei) };
                }
            }
            Cmd::UserDisconnect | Cmd::UserSignOff => {
                let Some(r) = self.tables[T_USERS].selected_row() else { return };
                let id = r.data as u32;
                let name = r.cells[0].clone();
                let verb = if c == Cmd::UserDisconnect { "disconnect" } else { tr!("sign off") };
                if message_box(self.hwnd, &tf!("Are you sure you want to {0} {1}?\n\nUnsaved data may be lost.", verb, name), "Rusty Task Manager", MB_YESNO | MB_ICONWARNING) == IDYES {
                    let ok = if c == Cmd::UserDisconnect { admin::disconnect_session(id) } else { admin::logoff_session(id) };
                    if !ok {
                        self.set_status(tr!("The operation failed (administrator rights may be required)"));
                    }
                }
            }
            Cmd::ClearHistory => {
                self.ctl.clear_history.store(true, std::sync::atomic::Ordering::Relaxed);
                self.session_start = now_100ns();
                self.ctl.wake();
            }
            Cmd::HandleSearch => {
                let len = unsafe { GetWindowTextLengthW(self.hedit) };
                let mut buf = vec![0u16; len as usize + 1];
                unsafe { GetWindowTextW(self.hedit, buf.as_mut_ptr(), buf.len() as i32) };
                self.handle_search = from_wide(&buf).trim().to_string();
                self.refresh_worker();
                self.invalidate();
            }
            Cmd::CpuGraphMenu => {
                let items = vec![
                    MenuItem::radio(300, tr!("Overall utilization"), !self.cpu_logical),
                    MenuItem::radio(301, tr!("Logical processors"), self.cpu_logical),
                    MenuItem::sep(),
                    MenuItem::check(302, tr!("Show kernel times"), self.s.show_kernel),
                    MenuItem::sep(),
                    MenuItem::sub(
                        tr!("Graph style"),
                        vec![
                            MenuItem::radio(70, tr!("Modern (filled)"), self.s.graph == GraphStyle::Modern),
                            MenuItem::radio(71, tr!("Classic (green grid)"), self.s.graph == GraphStyle::Classic),
                            MenuItem::radio(72, tr!("Line"), self.s.graph == GraphStyle::Line),
                        ],
                    ),
                    MenuItem::check(303, tr!("Smooth (antialiased) graphs"), self.s.smooth_graphs),
                ];
                let id = self.popup_at_cursor(&items);
                self.menu_command(id);
            }
            _ => {}
        }
    }

    /// The selected process, or one of the selected group, when it is the desktop shell.
    fn selected_shell(&self) -> Option<(u32, String, String)> {
        let pids = self.selection_pids();
        let p = pids.iter().filter_map(|&p| self.find_proc(p)).find(|p| !p.st.path.is_empty() && crate::sys::shell::is_shell(p.pid, &p.name))?;
        Some((p.pid, p.name.to_string(), p.st.path.to_string()))
    }
    pub fn proc_names(&self) -> Vec<(u32, String)> {
        self.snap.procs.iter().map(|p| (p.pid, p.name.to_string())).collect()
    }

    fn selected_path(&self) -> Option<String> {
        if self.page == P_STARTUP {
            return self.selected_startup().map(|s| s.path.clone()).filter(|p| !p.is_empty());
        }
        if self.page == P_SERVICES || (self.page == P_RESMON && self.focus_table == RM_SVC) {
            return self.selected_service().map(|s| crate::sys::admin::exe_from_command(&s.path)).filter(|p| !p.is_empty());
        }
        if self.focus_table == RM_MODULES {
            let r = self.tables[RM_MODULES].selected_row()?;
            return Some(r.cells[4].clone());
        }
        let pid = *self.selection_pids().first()?;
        self.find_proc(pid).map(|p| p.st.path.clone()).filter(|p| !p.is_empty())
    }

    fn end_selected(&mut self, tree: bool) {
        let pids = self.selection_pids();
        if pids.is_empty() {
            return;
        }
        let mut targets = pids.clone();
        if tree {
            // collect descendants
            let mut i = 0;
            while i < targets.len() {
                let parent = targets[i];
                let pct = self.find_proc(parent).map(|p| p.create_time).unwrap_or(0);
                for p in self.snap.procs.iter() {
                    if p.ppid == parent && p.create_time >= pct && !targets.contains(&p.pid) && p.pid != parent {
                        targets.push(p.pid);
                    }
                }
                i += 1;
            }
            let name = self.find_proc(pids[0]).map(|p| p.name.clone()).unwrap_or_default();
            if message_box(self.hwnd, &tf!("Do you want to end the process tree of {0}?\n\n{1} processes will be ended. Unsaved data will be lost.", name, targets.len()), "Rusty Task Manager", MB_YESNO | MB_ICONWARNING) != IDYES {
                return;
            }
        } else {
            let critical = pids.iter().filter_map(|&p| self.find_proc(p)).any(|p| matches!(p.name.to_lowercase().as_str(), "csrss.exe" | "wininit.exe" | "smss.exe" | "services.exe" | "lsass.exe" | "winlogon.exe") || p.pid == 4);
            if critical
                && message_box(self.hwnd, tr!("Ending this system process will make Windows unstable or shut it down, and unsaved data will be lost.\n\nAre you sure you want to continue?"), "Rusty Task Manager", MB_YESNO | MB_ICONWARNING) != IDYES
            {
                return;
            }
        }
        let mut failed = 0;
        let mut last_err = 0;
        for p in &targets {
            if let Err(e) = procs::terminate(*p) {
                failed += 1;
                last_err = e;
            }
        }
        if failed > 0 {
            self.set_status(tf!("Could not end {0} process(es): {1}", failed, procs::error_text(last_err)));
        } else {
            self.set_status(tf!("Ended {0} process(es)", targets.len()));
            if self.s.minimize_on_use {
                unsafe { ShowWindow(self.hwnd, SW_MINIMIZE) };
            }
        }
        self.ctl.wake();
    }

    pub fn on_row_activate(&mut self, t: usize) {
        match t {
            T_PROC | T_USERS => {
                if let Some(&pid) = self.selection_pids().first() {
                    if let Some((h, _)) = self.find_proc(pid).and_then(|p| p.window.clone()) {
                        unsafe {
                            if IsIconic(h) != 0 {
                                ShowWindow(h, SW_RESTORE);
                            }
                            SetForegroundWindow(h);
                        }
                        if self.s.minimize_on_use {
                            unsafe { ShowWindow(self.hwnd, SW_MINIMIZE) };
                        }
                    }
                }
            }
            T_STARTUP | RM_MODULES => self.view_cmd(Cmd::OpenLocation),
            T_DETAILS | T_SERVICES => self.view_cmd(Cmd::Properties),
            _ => {}
        }
    }

    pub fn row_menu(&mut self, t: usize) {
        let pids = self.selection_pids();
        let proc_ = pids.first().and_then(|&p| self.find_proc(p)).cloned();
        let mut items = Vec::new();
        let is_proc_table = matches!(t, T_PROC | T_GPU | T_VIRT | T_DETAILS | T_USERS | RM_CPU | RM_MEM | RM_DISK | RM_NET | RM_DISK_ACT | RM_NET_ACT | RM_TCP | RM_LISTEN | RM_HANDLES);
        if t == T_SERVICES || t == RM_SVC {
            let st = self.selected_service().map(|s| s.state).unwrap_or(0);
            items.push(MenuItem::item(200, tr!("Start")).enabled(st == SERVICE_STOPPED));
            items.push(MenuItem::item(201, tr!("Stop")).enabled(st == SERVICE_RUNNING));
            items.push(MenuItem::item(202, tr!("Restart")).enabled(st == SERVICE_RUNNING));
            items.push(MenuItem::sep());
            items.push(MenuItem::item(203, tr!("Open Services")));
            items.push(MenuItem::item(204, tr!("Search online")));
            items.push(MenuItem::item(205, tr!("Go to details")).enabled(!pids.is_empty()));
            items.push(MenuItem::item(212, tr!("Open file location")));
        } else if t == T_STARTUP {
            let en = self.selected_startup().map(|s| s.enabled).unwrap_or(false);
            items.push(MenuItem::item(if en { 221 } else { 220 }, if en { tr!("Disable") } else { tr!("Enable") }).bold());
            items.push(MenuItem::sep());
            items.push(MenuItem::item(212, tr!("Open file location")));
            items.push(MenuItem::item(204, tr!("Search online")));
            items.push(MenuItem::item(213, tr!("Properties")));
        } else if t == T_USERS && self.tables[T_USERS].selected_row().map(|r| r.depth == 0).unwrap_or(false) {
            items.push(MenuItem::item(230, "Expand / collapse").bold());
            items.push(MenuItem::item(231, tr!("Disconnect")));
            items.push(MenuItem::item(232, tr!("Sign off")));
        } else if is_proc_table && proc_.is_some() {
            let p = proc_.clone().unwrap();
            let row = self.tables[t].selected_row().cloned();
            if let Some(r) = &row {
                if r.expandable {
                    items.push(MenuItem::item(240, if r.expanded { tr!("Collapse") } else { tr!("Expand") }).bold());
                }
            }
            if p.window.is_some() {
                items.push(MenuItem::item(241, tr!("Switch to")));
            }
            if self.selected_shell().is_some() {
                items.push(MenuItem::item(239, tr!("Restart")));
            }
            items.push(MenuItem::item(242, tr!("End task")));
            items.push(MenuItem::item(243, tr!("End process tree")));
            items.push(MenuItem::check(244, tr!("Efficiency mode"), p.status == Status::Efficiency));
            if p.status == Status::Suspended {
                items.push(MenuItem::item(246, tr!("Resume")));
            } else {
                items.push(MenuItem::item(245, tr!("Suspend")));
            }
            let prio = match p.base_prio {
                0..=4 => 0,
                5..=6 => 1,
                7..=8 => 2,
                9..=10 => 3,
                11..=15 => 4,
                _ => 5,
            };
            items.push(MenuItem::sub(
                tr!("Set priority"),
                [tr!("Low"), tr!("Below normal"), tr!("Normal"), tr!("Above normal"), tr!("High"), tr!("Realtime")].iter().enumerate().map(|(i, n)| MenuItem::radio(250 + i as u32, n, prio == i)).collect(),
            ));
            if let Some((mask, sys)) = procs::get_affinity(p.pid) {
                let mut sub = vec![MenuItem::item(299, tr!("All processors")), MenuItem::sep()];
                for i in 0..(usize::BITS as usize) {
                    if sys & (1 << i) != 0 {
                        sub.push(MenuItem::check(400 + i as u32, &format!("CPU {}", i), mask & (1 << i) != 0));
                    }
                }
                items.push(MenuItem::sub(tr!("Set affinity"), sub));
            }
            items.push(MenuItem::sep());
            items.push(MenuItem::item(247, tr!("Create memory dump file")));
            if t != T_DETAILS {
                items.push(MenuItem::item(248, tr!("Go to details")));
            }
            let has_svc = self.snap.services.iter().any(|s| s.pid == p.pid);
            items.push(MenuItem::item(249, tr!("Go to service(s)")).enabled(has_svc));
            if t != RM_CPU {
                items.push(MenuItem::item(260, tr!("Analyze in Resource Monitor")));
            }
            items.push(MenuItem::sep());
            items.push(MenuItem::item(212, tr!("Open file location")).enabled(!p.st.path.is_empty()));
            items.push(MenuItem::item(204, tr!("Search online")));
            items.push(MenuItem::item(213, tr!("Properties")).enabled(!p.st.path.is_empty()));
        }
        if !items.is_empty() {
            items.push(MenuItem::sep());
        }
        items.push(MenuItem::item(270, tr!("Copy row")));
        let id = self.popup_at_cursor(&items);
        self.menu_command(id);
    }

    pub fn view_command(&mut self, id: u32) {
        let pids = self.selection_pids();
        let pid = pids.first().copied().unwrap_or(0);
        match id {
            200 => self.view_cmd(Cmd::SvcStart),
            201 => self.view_cmd(Cmd::SvcStop),
            202 => self.view_cmd(Cmd::SvcRestart),
            203 => self.run_cmd(Cmd::OpenServices),
            204 => {
                let term = if self.page == P_SERVICES || self.focus_table == RM_SVC {
                    self.selected_service().map(|s| s.name.clone())
                } else if self.page == P_STARTUP {
                    self.selected_startup().map(|s| file_name(&s.path).to_string())
                } else {
                    self.find_proc(pid).map(|p| p.name.clone())
                };
                if let Some(t) = term {
                    let q: String = t.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '+' }).collect();
                    shell_open(self.hwnd, "open", &format!("https://www.bing.com/search?q={}", q), "");
                }
            }
            205 | 248 => {
                self.set_page(P_DETAILS);
                self.focus_table = T_DETAILS;
                self.tables[T_DETAILS].selected = Some(pid as u64);
                self.build_table(T_DETAILS);
                self.dirty[T_DETAILS] = false;
                if let Some(i) = self.tables[T_DETAILS].rows.iter().position(|r| r.key == pid as u64) {
                    self.tables[T_DETAILS].ensure_visible(i);
                    let vis = self.tables[T_DETAILS].visible_rows();
                    self.tables[T_DETAILS].scroll = (i as i32 - vis / 2).max(0);
                }
            }
            212 => self.view_cmd(Cmd::OpenLocation),
            213 => self.view_cmd(Cmd::Properties),
            220 => self.view_cmd(Cmd::StartupEnable),
            221 => self.view_cmd(Cmd::StartupDisable),
            230 | 240 => {
                let t = self.focus_table;
                if let Some(k) = self.tables[t].selected {
                    self.tables[t].toggle(k);
                    self.dirty[t] = true;
                }
            }
            231 => self.view_cmd(Cmd::UserDisconnect),
            232 => self.view_cmd(Cmd::UserSignOff),
            241 => {
                let t = self.focus_table;
                self.on_row_activate(if t == T_DETAILS { T_PROC } else { t });
            }
            239 => {
                if let Some((pid, name, path)) = self.selected_shell() {
                    let ok = crate::sys::shell::restart(pid, &name, &path, &self.proc_names());
                    self.set_status(if ok { tf!("Restarting {0}", name) } else { tf!("Could not restart {0}", name) });
                    self.ctl.wake();
                }
            }
            242 => self.view_cmd(Cmd::EndTask),
            243 => self.view_cmd(Cmd::EndTree),
            244 => self.view_cmd(Cmd::Efficiency),
            245 => self.view_cmd(Cmd::Suspend),
            246 => self.view_cmd(Cmd::Resume),
            250..=255 => {
                let class = [0x40, 0x4000, 0x20, 0x8000, 0x80, 0x100][(id - 250) as usize];
                if id == 255 && message_box(self.hwnd, tr!("Setting Realtime priority can make the system unresponsive. Continue?"), "Rusty Task Manager", MB_YESNO | MB_ICONWARNING) != IDYES {
                    return;
                }
                for p in &pids {
                    if let Err(e) = procs::set_priority(*p, class) {
                        self.set_status(procs::error_text(e));
                    }
                }
                self.ctl.wake();
            }
            247 => {
                let name = self.find_proc(pid).map(|p| p.name.clone()).unwrap_or_else(|| "process".into());
                self.set_status(tr!("Writing dump file..."));
                match procs::create_dump(pid, &name) {
                    Ok(path) => {
                        message_box(self.hwnd, &tf!("The file has been successfully created.\n\n{0}", path), tr!("Dump process"), MB_OK | MB_ICONINFORMATION);
                    }
                    Err(e) => {
                        message_box(self.hwnd, &tf!("Could not create the dump file.\n\n{0}", procs::error_text(e)), tr!("Dump process"), MB_OK | MB_ICONERROR);
                    }
                }
            }
            249 => {
                self.set_page(P_SERVICES);
                if let Some(s) = self.snap.services.iter().find(|s| s.pid == pid) {
                    let key = fnv(&s.name);
                    self.tables[T_SERVICES].selected = Some(key);
                    self.build_table(T_SERVICES);
                    self.dirty[T_SERVICES] = false;
                    if let Some(i) = self.tables[T_SERVICES].rows.iter().position(|r| r.key == key) {
                        let vis = self.tables[T_SERVICES].visible_rows();
                        self.tables[T_SERVICES].scroll = (i as i32 - vis / 2).max(0);
                    }
                }
            }
            260 => {
                self.rm_checked.insert(pid);
                self.dirty = [true; N_TABLES];
                self.set_page(P_RESMON);
                self.rm_tab = 1;
                self.refresh_worker();
            }
            270 => {
                let t = self.focus_table.min(N_TABLES - 1);
                if let Some(r) = self.tables[t].selected_row() {
                    let tb = &self.tables[t];
                    let text = tb.visible.iter().map(|&c| format!("{}: {}", tb.cols[c].title, r.cells[c])).collect::<Vec<_>>().join("\r\n");
                    copy_to_clipboard(self.hwnd, &text);
                }
            }
            299 | 400..=463 => {
                if let Some((mask, sys)) = procs::get_affinity(pid) {
                    let new = if id == 299 { sys } else { mask ^ (1usize << (id - 400)) };
                    if new != 0 {
                        if let Err(e) = procs::set_affinity(pid, new & sys) {
                            self.set_status(procs::error_text(e));
                        }
                    }
                }
            }
            300 | 301 => {
                self.cpu_logical = id == 301;
                self.s.cpu_per_core = self.cpu_logical;
                self.s.save();
            }
            302 => {
                self.s.show_kernel = !self.s.show_kernel;
                self.s.save();
            }
            303 => {
                self.s.smooth_graphs = !self.s.smooth_graphs;
                self.apply_settings(false);
            }
            _ => {}
        }
        self.invalidate();
    }
}

#[allow(dead_code)]
fn _unused(_: HashSet<u32>) {}
