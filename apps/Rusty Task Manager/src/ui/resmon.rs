//! Resource Monitor page: Overview / CPU / Memory / Disk / Network tabs with collapsible
//! sections, process checkbox filtering (like resmon.exe) and a side panel of live graphs.
use super::app::*;
use super::gfx::*;
use super::perf::{nice_max, Series};
use super::table::*;
use super::views::proc_matches;
use crate::ffi::*;
use crate::sampler::{Status, PID_INTERRUPTS};
use crate::sys::admin;
use crate::sys::hw::tcp_state_name;
use crate::util::*;
use std::collections::HashMap;

pub const RM_TABS: [&str; 5] = ["Overview", "CPU", "Memory", "Disk", "Network"];

#[derive(Clone, Copy, PartialEq)]
enum SecKind {
    Table(usize),
    PhysMem,
}

struct Section {
    title: &'static str,
    kind: SecKind,
    summary: Vec<(u32, String)>,
}

impl App {
    fn rm_sections(&self) -> Vec<Section> {
        let th = &self.th;
        let sn = &self.snap;
        let green = rgb(0, 170, 0);
        let blue = rgb(51, 133, 255);
        let mem_used_pct = sn.mem.hist.last().copied().unwrap_or(0.0);
        let disk_io: f64 = sn.disks.iter().map(|d| d.read + d.write).sum();
        let net_util = self.x_hist.net_util.last().copied().unwrap_or(0.0);
        let max_freq = if sn.cpu_static.base_mhz > 0 { sn.cpu.freq_mhz / sn.cpu_static.base_mhz as f64 * 100.0 } else { 100.0 };
        let cpu_sum = vec![(green, tf!("{0}% CPU Usage", format!("{:.0}", sn.cpu.total))), (blue, tf!("{0}% Maximum Frequency", format!("{:.0}", max_freq)))];
        let disk_sum = vec![(green, tf!("{0} Disk I/O", fmt_rate_auto(disk_io))), (blue, tf!("{0}% Highest Active Time", format!("{:.0}", sn.disk_total)))];
        let net_sum = vec![(green, tf!("{0} Network I/O", fmt_bits(sn.net_total_bps))), (blue, tf!("{0}% Network Utilization", format!("{:.0}", net_util)))];
        let mem_sum = vec![(green, tf!("{0} Hard Faults/sec", format!("{:.0}", sn.mem.hard_faults))), (blue, tf!("{0}% Used Physical Memory", format!("{:.0}", mem_used_pct)))];
        let svc_cpu = self.x_hist.svc_cpu.last().copied().unwrap_or(0.0).max(0.0);
        let _ = th;
        match self.rm_tab {
            0 => vec![
                Section { title: "CPU", kind: SecKind::Table(RM_CPU), summary: cpu_sum },
                Section { title: tr!("Disk"), kind: SecKind::Table(RM_DISK_ACT), summary: disk_sum },
                Section { title: tr!("Network"), kind: SecKind::Table(RM_NET_ACT), summary: net_sum },
                Section { title: tr!("Memory"), kind: SecKind::Table(RM_MEM), summary: mem_sum },
            ],
            1 => vec![
                Section { title: tr!("Processes"), kind: SecKind::Table(RM_CPU), summary: cpu_sum },
                Section { title: tr!("Services"), kind: SecKind::Table(RM_SVC), summary: vec![(green, tf!("{0}% CPU Usage", format!("{:.0}", svc_cpu)))] },
                Section { title: tr!("Associated Handles"), kind: SecKind::Table(RM_HANDLES), summary: vec![] },
                Section { title: tr!("Associated Modules"), kind: SecKind::Table(RM_MODULES), summary: vec![] },
            ],
            2 => {
                let in_use = sn.mem.d.total.saturating_sub(sn.mem.d.avail);
                vec![
                    Section { title: tr!("Processes"), kind: SecKind::Table(RM_MEM), summary: mem_sum },
                    Section {
                        title: tr!("Physical Memory"),
                        kind: SecKind::PhysMem,
                        summary: vec![(green, tf!("{0} MB In Use", fmt_thousands(in_use / 1048576))), (blue, tf!("{0} MB Available", fmt_thousands(sn.mem.d.avail / 1048576)))],
                    },
                ]
            }
            3 => vec![
                Section { title: tr!("Processes with Disk Activity"), kind: SecKind::Table(RM_DISK), summary: disk_sum },
                Section { title: tr!("Disk Activity"), kind: SecKind::Table(RM_DISK_ACT), summary: vec![] },
                Section { title: tr!("Storage"), kind: SecKind::Table(RM_STORAGE), summary: vec![] },
            ],
            _ => {
                let tcp = sn.conns.iter().filter(|c| c.tcp && c.state != 2).count();
                let listen = sn.conns.iter().filter(|c| !c.tcp || c.state == 2).count();
                vec![
                    Section { title: tr!("Processes with Network Activity"), kind: SecKind::Table(RM_NET), summary: net_sum },
                    Section { title: tr!("Network Activity"), kind: SecKind::Table(RM_NET_ACT), summary: vec![] },
                    Section { title: tr!("TCP Connections"), kind: SecKind::Table(RM_TCP), summary: vec![(green, tf!("{0} Connections", tcp))] },
                    Section { title: tr!("Listening Ports"), kind: SecKind::Table(RM_LISTEN), summary: vec![(green, tf!("{0} Ports", listen))] },
                ]
            }
        }
    }

    /// Returns the rect for the handle-search EDIT (empty when not visible).
    pub fn draw_resmon(&mut self, body: Rect) -> Rect {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let mut hedit = Rect::default();
        // ---- sub tabs ----
        let tabs = rc(body.left, body.top, body.right, body.top + s(32));
        self.g.fill(tabs, th.content);
        let mut x = tabs.left + s(10);
        for (i, name) in RM_TABS.iter().enumerate() {
            let w = self.g.text_width(name, F_UI) + s(24);
            let tr = rc(x, tabs.top + s(4), x + w, tabs.bottom - s(4));
            let sel = self.rm_tab == i;
            if sel || self.hover == Hit::RmTab(i) {
                if th.classic {
                    self.g.fill(tr, if sel { rgb(150, 150, 150) } else { th.hover });
                } else {
                    self.g.round_rect(tr, s(4), if sel { th.selected } else { th.hover }, None);
                }
            }
            if sel && !th.classic {
                self.g.round_rect(rc(tr.left + s(8), tr.bottom - s(3), tr.right - s(8), tr.bottom), s(1), th.accent, None);
            }
            self.g.text(tr, name, if sel { F_UI_SEMI } else { F_UI }, th.text, AL_CENTER);
            self.hit(tr, Hit::RmTab(i));
            x += w + s(2);
        }
        // ETW status hint
        let sn = self.snap.clone();
        let hint = if sn.etw_running {
            tr!("Kernel trace active: per-file and per-connection detail").to_string()
        } else if !sn.etw_error.is_empty() {
            sn.etw_error.clone()
        } else {
            tr!("Kernel trace disabled in Options").to_string()
        };
        self.g.text(rc(x + s(16), tabs.top, tabs.right - s(16), tabs.bottom), &hint, F_SMALL, if sn.etw_running { th.text3 } else { th.warn }, AL_RIGHT);
        self.g.hline(body.left, body.right, tabs.bottom, th.grid);

        // ---- side panel ----
        let mut main = rc(body.left, tabs.bottom + 1, body.right, body.bottom);
        let panel_w = s(290);
        if self.s.resmon_graphs && main.w() > panel_w + s(400) {
            let pr = rc(main.right - panel_w, main.top, main.right, main.bottom);
            self.draw_rm_panel(pr);
            main.right = pr.left - s(4);
        } else {
            let tb = rc(main.right - s(22), main.top + s(4), main.right - s(2), main.top + s(26));
            if self.hover == Hit::RmPanel {
                self.g.round_rect(tb, s(4), th.hover, None);
            }
            self.g.icon_glyph(tb, '\u{E76B}', 10, th.text2);
            self.hit(tb, Hit::RmPanel);
            main.right = tb.left - s(2);
        }

        // ---- sections ----
        let sections = self.rm_sections();
        let hh = s(28);
        let collapsed = self.rm_collapsed[self.rm_tab];
        let n_exp = sections.iter().enumerate().filter(|(i, _)| !collapsed[*i]).count() as i32;
        let fixed: i32 = sections.iter().enumerate().filter(|(i, sec)| !collapsed[*i] && sec.kind == SecKind::PhysMem).count() as i32 * s(200);
        let n_flex = sections.iter().enumerate().filter(|(i, sec)| !collapsed[*i] && sec.kind != SecKind::PhysMem).count() as i32;
        let avail = main.h() - hh * sections.len() as i32 - s(4) * sections.len() as i32 - fixed;
        let each = if n_flex > 0 { (avail / n_flex).max(s(60)) } else { 0 };
        let _ = n_exp;
        let mut y = main.top + s(4);
        for (i, sec) in sections.iter().enumerate() {
            let hr = rc(main.left + s(4), y, main.right, y + hh);
            // header bar
            if th.classic {
                self.g.fill(hr, th.section_bar);
                self.g.fill(rc(hr.left, hr.top + hr.h() / 2, hr.right, hr.bottom), th.section_bar2);
                self.g.frame(hr, rgb(160, 160, 160));
            } else {
                self.g.round_rect(hr, s(4), th.section_bar, None);
            }
            self.hit(hr, Hit::RmSection(i));
            self.g.text(rc(hr.left + s(8), hr.top, hr.left + s(300), hr.bottom), sec.title, F_TITLE, th.text, AL_LEFT);
            let mut sx = hr.left + s(16) + self.g.text_width(sec.title, F_TITLE).max(s(240));
            for (c, text) in &sec.summary {
                let sq = rwh(sx, hr.top + (hh - s(10)) / 2, s(10), s(10));
                self.g.fill(sq, *c);
                self.g.frame(sq, blend(*c, 0, 0.4));
                self.g.text(rc(sx + s(16), hr.top, sx + s(16) + s(240), hr.bottom), text, F_UI, th.text, AL_LEFT);
                sx += s(16) + self.g.text_width(text, F_UI) + s(60);
            }
            let chev = rc(hr.right - s(28), hr.top, hr.right - s(4), hr.bottom);
            self.g.icon_glyph(chev, if collapsed[i] { '\u{E70D}' } else { '\u{E70E}' }, 10, th.text2);
            if sec.kind == SecKind::Table(RM_HANDLES) {
                let er = rc(chev.left - s(250), hr.top + s(3), chev.left - s(36), hr.bottom - s(3));
                if er.left > sx {
                    let frame = rc(er.left, er.top, er.right + s(28), er.bottom);
                    self.g.round_rect(frame, s(3), th.input_bg, Some(th.input_border));
                    let eh = s(18);
                    hedit = rc(er.left + s(6), er.top + (er.h() - eh) / 2, er.right, er.top + (er.h() - eh) / 2 + eh);
                    let sb = rc(er.right + s(2), er.top, er.right + s(26), er.bottom);
                    self.g.icon_glyph(sb, '\u{E721}', 11, th.text2);
                    self.hit(frame, Hit::SearchBox);
                    self.hit(sb, Hit::Cmd(Cmd::HandleSearch));
                    if collapsed[i] {
                        hedit = Rect::default();
                    }
                }
                let busy = self.worker.lock().map(|w| w.busy).unwrap_or(false);
                if busy {
                    self.g.text(rc(sx, hr.top, er.left - s(8), hr.bottom), tr!("Searching..."), F_UI, th.text2, AL_RIGHT);
                }
            }
            y = hr.bottom + s(2);
            if !collapsed[i] {
                let h = if sec.kind == SecKind::PhysMem { s(200) } else { each };
                let br = rc(main.left + s(4), y, main.right, (y + h).min(main.bottom));
                match sec.kind {
                    SecKind::Table(t) => {
                        if (t == RM_DISK_ACT || t == RM_NET_ACT) && !sn.etw_running {
                            self.tables[t].empty_text = tr!("Per-file and per-connection activity needs the kernel trace: restart Rusty Task Manager as administrator.");
                        } else if t == RM_DISK_ACT || t == RM_NET_ACT {
                            self.tables[t].empty_text = tr!("No activity in the last minute.");
                        }
                        self.draw_one_table(t, br);
                        if self.th.classic {
                            self.g.frame(br, rgb(200, 200, 200));
                        }
                    }
                    SecKind::PhysMem => self.draw_physmem(br),
                }
                y = br.bottom + s(2);
            }
        }
        hedit
    }

    fn draw_physmem(&mut self, r: Rect) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        self.g.fill(r, th.content);
        let ms = &sn.mem_static;
        let total = sn.mem.d.total;
        let installed = ms.installed.max(total);
        let hw = installed - total;
        let in_use = total.saturating_sub(sn.mem.d.avail).saturating_sub(sn.mem.modified);
        let segs: [(&str, u64, u32); 5] = [
            (tr!("Hardware Reserved"), hw, rgb(128, 128, 128)),
            (tr!("In Use"), in_use, rgb(0, 160, 0)),
            (tr!("Modified"), sn.mem.modified, rgb(255, 140, 0)),
            (tr!("Standby"), sn.mem.standby, rgb(58, 110, 165)),
            (tr!("Free"), sn.mem.free, rgb(150, 190, 240)),
        ];
        let bar = rc(r.left + s(16), r.top + s(16), r.right - s(16), r.top + s(56));
        let mut x = bar.left as f64;
        for (_, v, c) in segs {
            let w = v as f64 / installed.max(1) as f64 * bar.w() as f64;
            self.g.fill(rc(x as i32, bar.top, (x + w).ceil() as i32, bar.bottom), c);
            x += w;
        }
        self.g.frame(bar, th.content_border);
        let mut ly = bar.bottom + s(14);
        let col_w = s(260);
        for (i, (name, v, c)) in segs.iter().enumerate() {
            let lx = bar.left + (i as i32 % 2) * col_w;
            if i > 0 && i % 2 == 0 {
                ly += s(20);
            }
            let sq = rwh(lx, ly + s(4), s(12), s(12));
            self.g.fill(sq, *c);
            self.g.frame(sq, blend(*c, 0, 0.4));
            self.g.text(rc(lx + s(20), ly, lx + col_w, ly + s(20)), &format!("{}   {} MB", name, fmt_thousands(v / 1048576)), F_UI, th.text, AL_LEFT);
        }
        let kx = bar.left + col_w * 2 + s(20);
        let ky = bar.bottom + s(14);
        let rows = [
            (tr!("Available"), sn.mem.d.avail),
            (tr!("Cached"), sn.mem.standby + sn.mem.modified),
            (tr!("Total"), total),
            (tr!("Installed"), installed),
        ];
        for (i, (l, v)) in rows.iter().enumerate() {
            let yy = ky + i as i32 * s(20);
            self.g.text(rc(kx, yy, kx + s(90), yy + s(20)), l, F_UI, th.text2, AL_LEFT);
            self.g.text(rc(kx + s(90), yy, kx + s(220), yy + s(20)), &format!("{} MB", fmt_thousands(v / 1048576)), F_UI, th.text, AL_RIGHT);
        }
    }

    fn draw_rm_panel(&mut self, r: Rect) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        self.g.fill(r, th.content);
        self.g.vline(r.left, r.top, r.bottom, th.grid);
        self.hit(r, Hit::RmPanelArea);
        let tb = rc(r.left + s(6), r.top + s(4), r.left + s(28), r.top + s(26));
        if self.hover == Hit::RmPanel {
            self.g.round_rect(tb, s(4), th.hover, None);
        }
        self.g.icon_glyph(tb, '\u{E76C}', 10, th.text2);
        self.hit(tb, Hit::RmPanel);
        self.g.text(rc(tb.right + s(8), tb.top, r.right, tb.bottom), tr!("Live graphs"), F_UI_SEMI, th.text, AL_LEFT);
        let area = rc(r.left + s(8), tb.bottom + s(6), r.right - s(8), r.bottom);
        // graph list for the current tab
        struct G<'a> {
            title: String,
            right: String,
            data: &'a [f32],
            data2: Option<&'a [f32]>,
            max: f32,
            color: u32,
            bottom: &'static str,
        }
        let xh = std::mem::take(&mut self.x_hist);
        let mut gs: Vec<G> = Vec::new();
        let disk_max = nice_max(xh.disk_bytes.iter().fold(0.0f32, |a, &b| a.max(b)).max(1_048_576.0));
        let net_max = nice_max(xh.net_bits.iter().fold(0.0f32, |a, &b| a.max(b)).max(1_000_000.0));
        let hf_max = nice_max(xh.hard_faults.iter().fold(0.0f32, |a, &b| a.max(b)).max(100.0));
        match self.rm_tab {
            0 => {
                gs.push(G { title: "CPU".into(), right: "100%".into(), data: &sn.cpu.hist, data2: None, max: 100.0, color: th.cpu, bottom: "0%" });
                gs.push(G { title: tr!("Disk").into(), right: fmt_rate_auto(disk_max as f64), data: &xh.disk_bytes, data2: None, max: disk_max, color: th.disk, bottom: "0" });
                gs.push(G { title: tr!("Network").into(), right: fmt_bits(net_max as f64), data: &xh.net_bits, data2: None, max: net_max, color: th.net, bottom: "0" });
                gs.push(G { title: tr!("Memory").into(), right: tf!("{0} Hard Faults/sec", format!("{:.0}", hf_max)), data: &xh.hard_faults, data2: None, max: hf_max, color: th.mem, bottom: "0" });
            }
            1 => {
                gs.push(G { title: "CPU - Total".into(), right: "100%".into(), data: &sn.cpu.hist, data2: Some(&sn.cpu.hist_kernel), max: 100.0, color: th.cpu, bottom: "0%" });
                gs.push(G { title: tr!("Service CPU Usage").into(), right: "100%".into(), data: &xh.svc_cpu, data2: None, max: 100.0, color: th.cpu, bottom: "0%" });
                for (i, h) in sn.cpu.core_hist.iter().enumerate() {
                    gs.push(G { title: format!("CPU {}", i), right: "100%".into(), data: h, data2: None, max: 100.0, color: th.cpu, bottom: "0%" });
                }
            }
            2 => {
                gs.push(G { title: tr!("Used Physical Memory").into(), right: "100%".into(), data: &sn.mem.hist, data2: None, max: 100.0, color: th.mem, bottom: "0%" });
                gs.push(G { title: tr!("Commit Charge").into(), right: "100%".into(), data: &sn.mem.commit_hist, data2: None, max: 100.0, color: th.mem, bottom: "0%" });
                gs.push(G { title: tr!("Hard Faults/sec").into(), right: format!("{:.0}", hf_max), data: &xh.hard_faults, data2: None, max: hf_max, color: th.mem, bottom: "0" });
            }
            3 => {
                gs.push(G { title: tr!("Disk").into(), right: fmt_rate_auto(disk_max as f64), data: &xh.disk_bytes, data2: None, max: disk_max, color: th.disk, bottom: "0" });
                for d in sn.disks.iter() {
                    gs.push(G { title: tf!("Disk {0} ({1}) Active Time", d.st.index, d.st.letters), right: "100%".into(), data: &d.hist, data2: None, max: 100.0, color: th.disk, bottom: "0%" });
                }
            }
            _ => {
                gs.push(G { title: tr!("Network").into(), right: fmt_bits(net_max as f64), data: &xh.net_bits, data2: None, max: net_max, color: th.net, bottom: "0" });
                let tcp_max = nice_max(xh.tcp.iter().fold(0.0f32, |a, &b| a.max(b)).max(10.0));
                gs.push(G { title: tr!("TCP Connections").into(), right: format!("{:.0}", tcp_max), data: &xh.tcp, data2: None, max: tcp_max, color: th.net, bottom: "0" });
                for n in sn.nets.iter() {
                    let m = nice_max(n.hist_recv.iter().chain(n.hist_send.iter()).fold(0.0f32, |a, &b| a.max(b)).max(100_000.0));
                    gs.push(G { title: n.st.alias.clone(), right: fmt_bits(m as f64), data: &n.hist_recv, data2: Some(&n.hist_send), max: m, color: th.net, bottom: "0" });
                }
            }
        }
        let gh = s(118);
        let total_h = gs.len() as i32 * gh;
        self.rm_panel_scroll = self.rm_panel_scroll.clamp(0, (total_h - area.h()).max(0));
        let n0 = self.g.clip(area);
        let mut y = area.top - self.rm_panel_scroll;
        for gg in &gs {
            if y + gh > area.top && y < area.bottom {
                self.g.text(rc(area.left, y, area.right, y + s(18)), &gg.title, F_UI, th.text, AL_LEFT);
                self.g.text(rc(area.left, y, area.right, y + s(18)), &gg.right, F_SMALL, th.text2, AL_RIGHT);
                let gr = rc(area.left, y + s(18), area.right, y + gh - s(22));
                let mut series = vec![Series { data: gg.data, color: gg.color, dashed: false, fill: true }];
                if let Some(d2) = gg.data2 {
                    series.push(Series { data: d2, color: blend(gg.color, 0x0000ff, 0.6), dashed: false, fill: false });
                }
                self.graph(gr, gg.color, &series, gg.max, true);
                self.g.text(rc(area.left, gr.bottom, area.right, gr.bottom + s(16)), "60 Seconds", F_SMALL, th.text2, AL_LEFT);
                self.g.text(rc(area.left, gr.bottom, area.right, gr.bottom + s(16)), gg.bottom, F_SMALL, th.text2, AL_RIGHT);
            }
            y += gh;
        }
        self.g.unclip(n0);
        drop(gs);
        self.x_hist = xh;
    }

    // ---------------------------------------------------------------------------------------------
    // Table models
    // ---------------------------------------------------------------------------------------------

    pub fn build_resmon_table(&mut self, t: usize) {
        let sn = self.snap.clone();
        let q = self.search.clone();
        let ncols = self.tables[t].cols.len();
        let checked = self.rm_checked.clone();
        let filt = |pid: u32| checked.is_empty() || checked.contains(&pid);
        let pname: HashMap<u32, &str> = sn.procs.iter().map(|p| (p.pid, p.name.as_str())).collect();
        let icon: HashMap<u32, isize> = sn.procs.iter().map(|p| (p.pid, p.st.icon)).collect();
        let image = |pid: u32| -> String {
            match pid {
                0 => tr!("System Idle Process").into(),
                4 => tr!("System").into(),
                PID_INTERRUPTS => tr!("System Interrupts").into(),
                _ => pname.get(&pid).map(|s| s.to_string()).unwrap_or_else(|| format!("PID {}", pid)),
            }
        };
        let mut nodes: Vec<Node> = Vec::new();
        let proc_base = |pid: u32, ncols: usize| -> Row {
            let mut r = Row::new(pid as u64, ncols);
            r.set(0, image(pid), 0.0);
            r.set(1, if pid == PID_INTERRUPTS { "-".into() } else { pid.to_string() }, pid as f64);
            r.icon = icon.get(&pid).copied().unwrap_or(0);
            r.pids = vec![pid];
            r
        };
        match t {
            RM_CPU => {
                for p in sn.procs.iter().filter(|p| p.pid != 0 && proc_matches(p, &q)) {
                    let mut r = proc_base(p.pid, ncols);
                    r.has_check = true;
                    r.txt(2, p.st.description.clone());
                    r.txt(3, if p.status == Status::Suspended { tr!("Suspended") } else { tr!("Running") });
                    if p.status == Status::Suspended {
                        r.style = RowStyle::Accent;
                    }
                    r.set(4, if p.pid == PID_INTERRUPTS { "-".into() } else { p.threads.to_string() }, p.threads as f64);
                    r.set(5, format!("{:.0}", p.cpu), p.cpu as f64);
                    r.set(6, format!("{:.2}", p.cpu_avg), p.cpu_avg as f64);
                    r.set(7, fmt_thousands(p.cycles), p.cycles as f64);
                    r.set(8, p.handles.to_string(), p.handles as f64);
                    r.txt(9, p.st.user.clone());
                    nodes.push(Node::leaf(r));
                }
            }
            RM_SVC => {
                let cpu: HashMap<u32, (f32, f32)> = sn.procs.iter().map(|p| (p.pid, (p.cpu, p.cpu_avg))).collect();
                for s in sn.services.iter().filter(|s| s.pid != 0 && filt(s.pid)) {
                    if !q.is_empty() && !s.name.to_lowercase().contains(&q) && !s.display.to_lowercase().contains(&q) {
                        continue;
                    }
                    let mut r = Row::new(fnv(&s.name), ncols);
                    r.set(0, s.name.clone(), 0.0);
                    r.set(1, if s.pid != 0 { s.pid.to_string() } else { String::new() }, s.pid as f64);
                    r.txt(2, s.display.clone());
                    r.txt(3, admin::state_name(s.state));
                    r.txt(4, s.group.clone());
                    let (c, a) = cpu.get(&s.pid).copied().unwrap_or_default();
                    r.set(5, if s.pid != 0 { format!("{:.0}", c) } else { String::new() }, c as f64);
                    r.set(6, if s.pid != 0 { format!("{:.2}", a) } else { String::new() }, a as f64);
                    r.pids = if s.pid != 0 { vec![s.pid] } else { vec![] };
                    if s.state == SERVICE_STOPPED {
                        r.style = RowStyle::Dim;
                    }
                    nodes.push(Node::leaf(r));
                }
            }
            RM_HANDLES => {
                let w = self.worker.lock().unwrap();
                for (i, h) in w.handles.iter().enumerate() {
                    let mut r = Row::new(i as u64, ncols);
                    r.set(0, image(h.pid), 0.0);
                    r.set(1, h.pid.to_string(), h.pid as f64);
                    r.txt(2, h.kind.clone());
                    r.txt(3, h.name.clone());
                    r.set(4, format!("0x{:X}", h.handle), h.handle as f64);
                    r.icon = icon.get(&h.pid).copied().unwrap_or(0);
                    r.pids = vec![h.pid];
                    nodes.push(Node::leaf(r));
                }
                self.tables[t].empty_text = if !self.is_admin && !checked.is_empty() && w.handles.is_empty() && !w.busy {
                    tr!("No handles visible. Some processes require administrator rights.")
                } else {
                    tr!("Check processes in the Processes section above, or search all handles by name.")
                };
            }
            RM_MODULES => {
                let w = self.worker.lock().unwrap();
                for (i, m) in w.modules.iter().enumerate() {
                    let mut r = Row::new(i as u64, ncols);
                    r.set(0, image(m.pid), 0.0);
                    r.set(1, m.pid.to_string(), m.pid as f64);
                    r.txt(2, m.name.clone());
                    r.txt(3, m.version.clone());
                    r.txt(4, m.path.clone());
                    r.set(5, format!("0x{:016X}", m.base), m.base as f64);
                    r.set(6, fmt_kb(m.size as u64), m.size as f64);
                    r.txt(7, m.description.clone());
                    r.icon = icon.get(&m.pid).copied().unwrap_or(0);
                    r.pids = vec![m.pid];
                    nodes.push(Node::leaf(r));
                }
            }
            RM_MEM => {
                for p in sn.procs.iter().filter(|p| p.pid != 0 && p.pid != PID_INTERRUPTS && proc_matches(p, &q)) {
                    let mut r = proc_base(p.pid, ncols);
                    r.has_check = true;
                    r.set(2, format!("{:.0}", p.hf_rate), p.hf_rate as f64);
                    r.set(3, fmt_thousands(p.commit / 1024), p.commit as f64);
                    r.set(4, fmt_thousands(p.ws / 1024), p.ws as f64);
                    r.set(5, fmt_thousands(p.shared_ws / 1024), p.shared_ws as f64);
                    r.set(6, fmt_thousands(p.private_ws / 1024), p.private_ws as f64);
                    r.set(7, format!("{:.0}", p.pf_rate), p.pf_rate as f64);
                    nodes.push(Node::leaf(r));
                }
            }
            RM_DISK => {
                for p in sn.procs.iter().filter(|p| p.pid != PID_INTERRUPTS && (p.disk_rate() > 0.0 || checked.contains(&p.pid)) && proc_matches(p, &q)) {
                    let mut r = proc_base(p.pid, ncols);
                    r.has_check = true;
                    r.set(2, fmt_thousands(p.disk_read as u64), p.disk_read);
                    r.set(3, fmt_thousands(p.disk_write as u64), p.disk_write);
                    r.set(4, fmt_thousands(p.disk_rate() as u64), p.disk_rate());
                    r.set(5, fmt_thousands(p.other_rate as u64), p.other_rate);
                    nodes.push(Node::leaf(r));
                }
                self.tables[t].empty_text = tr!("No disk activity.");
            }
            RM_DISK_ACT => {
                for (i, f) in sn.file_activity.iter().enumerate() {
                    if !filt(f.pid) || (!q.is_empty() && !f.file.to_lowercase().contains(&q) && !f.name.to_lowercase().contains(&q)) {
                        continue;
                    }
                    let mut r = Row::new(fnv(&f.file) ^ (f.pid as u64) << 1 ^ i as u64 >> 63, ncols);
                    r.set(0, if f.name.is_empty() { image(f.pid) } else { f.name.clone() }, 0.0);
                    r.set(1, f.pid.to_string(), f.pid as f64);
                    r.txt(2, f.file.clone());
                    r.set(3, fmt_thousands(f.read as u64), f.read);
                    r.set(4, fmt_thousands(f.write as u64), f.write);
                    r.set(5, fmt_thousands((f.read + f.write) as u64), f.read + f.write);
                    r.set(6, format!("{:.0}", f.resp_ms), f.resp_ms);
                    r.icon = icon.get(&f.pid).copied().unwrap_or(0);
                    r.pids = vec![f.pid];
                    nodes.push(Node::leaf(r));
                }
            }
            RM_STORAGE => {
                for v in sn.volumes.iter() {
                    let disk = sn.disks.iter().find(|d| d.st.letters.split_whitespace().any(|l| l.eq_ignore_ascii_case(&v.letter)));
                    let mut r = Row::new(fnv(&v.letter), ncols);
                    r.set(0, v.letter.clone(), 0.0);
                    r.txt(1, disk.map(|d| format!("{}. {}", d.st.index, d.st.model)).unwrap_or_default());
                    let act = disk.map(|d| d.active).unwrap_or(0.0);
                    r.set(2, format!("{:.2}", act), act as f64);
                    r.set(3, fmt_thousands(v.free / 1048576), v.free as f64);
                    r.set(4, fmt_thousands(v.total / 1048576), v.total as f64);
                    let ql = disk.map(|d| d.queue).unwrap_or(0.0);
                    r.set(5, format!("{:.2}", ql), ql);
                    r.txt(6, v.fs.clone());
                    r.txt(7, v.label.clone());
                    nodes.push(Node::leaf(r));
                }
            }
            RM_NET => {
                let mut conns: HashMap<u32, usize> = HashMap::new();
                for c in sn.conns.iter().filter(|c| c.tcp && c.state == 5) {
                    *conns.entry(c.pid).or_default() += 1;
                }
                for p in sn.procs.iter().filter(|p| p.pid != PID_INTERRUPTS && (p.net_rate() > 0.0 || conns.contains_key(&p.pid) || checked.contains(&p.pid)) && proc_matches(p, &q)) {
                    let mut r = proc_base(p.pid, ncols);
                    r.has_check = true;
                    r.set(2, fmt_thousands(p.net_send as u64), p.net_send);
                    r.set(3, fmt_thousands(p.net_recv as u64), p.net_recv);
                    r.set(4, fmt_thousands(p.net_rate() as u64), p.net_rate());
                    let c = conns.get(&p.pid).copied().unwrap_or(0);
                    r.set(5, c.to_string(), c as f64);
                    nodes.push(Node::leaf(r));
                }
            }
            RM_NET_ACT => {
                for a in sn.net_activity.iter() {
                    if !filt(a.pid) || (!q.is_empty() && !a.addr.contains(&q) && !a.name.to_lowercase().contains(&q)) {
                        continue;
                    }
                    let mut r = Row::new(fnv(&a.addr) ^ (a.pid as u64) << 20, ncols);
                    r.set(0, if a.name.is_empty() { image(a.pid) } else { a.name.clone() }, 0.0);
                    r.set(1, a.pid.to_string(), a.pid as f64);
                    r.txt(2, a.addr.clone());
                    r.set(3, fmt_thousands(a.send as u64), a.send);
                    r.set(4, fmt_thousands(a.recv as u64), a.recv);
                    r.set(5, fmt_thousands((a.send + a.recv) as u64), a.send + a.recv);
                    r.txt(6, if a.tcp { "TCP" } else { "UDP" });
                    r.icon = icon.get(&a.pid).copied().unwrap_or(0);
                    r.pids = vec![a.pid];
                    nodes.push(Node::leaf(r));
                }
            }
            RM_TCP | RM_LISTEN => {
                for (i, c) in sn.conns.iter().enumerate() {
                    let listening = !c.tcp || c.state == 2;
                    if (t == RM_TCP) == listening || !filt(c.pid) {
                        continue;
                    }
                    let nm = image(c.pid);
                    if !q.is_empty() && !nm.to_lowercase().contains(&q) && !c.remote.contains(&q) && !c.local.contains(&q) {
                        continue;
                    }
                    let mut r = Row::new(i as u64 | (c.pid as u64) << 32, ncols);
                    r.set(0, nm, 0.0);
                    r.set(1, c.pid.to_string(), c.pid as f64);
                    if t == RM_TCP {
                        r.txt(2, c.local.clone());
                        r.set(3, c.local_port.to_string(), c.local_port as f64);
                        r.txt(4, c.remote.clone());
                        r.set(5, c.remote_port.to_string(), c.remote_port as f64);
                        r.txt(6, tcp_state_name(c.state));
                    } else {
                        r.txt(2, if c.v6 { format!("IPv6 {}", c.local) } else { format!("IPv4 {}", c.local) });
                        r.set(3, c.local_port.to_string(), c.local_port as f64);
                        r.txt(4, if c.tcp { "TCP" } else { "UDP" });
                    }
                    r.icon = icon.get(&c.pid).copied().unwrap_or(0);
                    r.pids = vec![c.pid];
                    nodes.push(Node::leaf(r));
                }
            }
            _ => {}
        }
        if self.tables[t].checks {
            self.tables[t].checked = checked.iter().map(|&p| p as u64).collect();
        }
        self.tables[t].set_nodes(nodes);
    }
}
