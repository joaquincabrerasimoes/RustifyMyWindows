//! Performance page: Windows 11 style resource list + detail graphs, and a Windows 7 style
//! "Overview" summary (LED meters, history graphs, memory / system group boxes).
use super::app::*;
use super::gfx::*;
use crate::settings::GraphStyle;
use crate::util::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PerfItem {
    Overview,
    Cpu,
    Mem,
    Disk(usize),
    Net(usize),
    Gpu(usize),
}

pub struct Series<'a> {
    pub data: &'a [f32],
    pub color: u32,
    pub dashed: bool,
    pub fill: bool,
}

/// One small graph of the overview grids.
struct Cell<'a> {
    label: String,
    value: String,
    series: Vec<Series<'a>>,
    max: f32,
    color: u32,
}

/// A second hue for the commit line, distinct from the memory colour in every graph style.
fn commit_color(mem: u32) -> u32 {
    let r = mem & 0xff;
    let g = (mem >> 8) & 0xff;
    let b = (mem >> 16) & 0xff;
    if r > g && r > b {
        rgb(80, 170, 255)
    } else {
        rgb(240, 150, 40)
    }
}

/// Memory a virtual machine got from its host.
const HOST_COLOR: u32 = rgb(40, 170, 110);

pub fn nice_max(v: f32) -> f32 {
    if v <= 0.0 {
        return 1.0;
    }
    let mag = 10f32.powf(v.log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if v <= m * mag {
            return m * mag;
        }
    }
    10.0 * mag
}

/// Adapters that only exist for virtual machines / containers (Hyper-V vEthernet switches, WSL,
/// Docker, VirtualBox and VMware host-only networks) rather than a real connection.
pub fn is_virtual_net(st: &crate::sys::hw::NetStatic) -> bool {
    let a = st.alias.to_lowercase();
    let d = st.description.to_lowercase();
    a.starts_with("vethernet")
        || ["hyper-v virtual", tr!("virtual ethernet"), "virtualbox", "vmware", "docker", "wsl", "host-only", "vboxnet"]
            .iter()
            .any(|k| d.contains(k) || a.contains(k))
}

pub fn is_removable_disk(st: &crate::sys::hw::DiskStatic) -> bool {
    !st.system && (st.removable || st.kind.to_lowercase().starts_with("removable"))
}

impl App {
    pub fn perf_disk_visible(&self, i: usize) -> bool {
        self.s.perf_show_removable || !self.snap.disks.get(i).is_some_and(|d| is_removable_disk(&d.st))
    }

    pub fn perf_net_visible(&self, i: usize) -> bool {
        self.s.perf_show_veth || !self.snap.nets.get(i).is_some_and(|n| is_virtual_net(&n.st))
    }

    /// "Show/Hide vEthernets" and "Show/Hide removable disks": keeps the selected item selected.
    pub fn perf_filter_cmd(&mut self, c: Cmd) {
        let items = self.perf_items();
        let cur = items.get(self.perf_sel).copied();
        if c == Cmd::PerfVeth {
            self.s.perf_show_veth = !self.s.perf_show_veth;
        } else {
            self.s.perf_show_removable = !self.s.perf_show_removable;
        }
        self.s.save();
        let items = self.perf_items();
        self.perf_sel = cur.and_then(|c| items.iter().position(|i| *i == c)).unwrap_or(1);
        let (n, what) = if c == Cmd::PerfVeth {
            (self.snap.nets.iter().filter(|n| is_virtual_net(&n.st)).count(), tr!("virtual network adapter"))
        } else {
            (self.snap.disks.iter().filter(|d| is_removable_disk(&d.st)).count(), tr!("removable disk"))
        };
        let shown = if c == Cmd::PerfVeth { self.s.perf_show_veth } else { self.s.perf_show_removable };
        self.set_status(&format!("{} {} {}{}", if shown { tr!("Showing") } else { tr!("Hiding") }, n, what, if n == 1 { "" } else { "s" }));
    }

    pub fn perf_items(&self) -> Vec<PerfItem> {
        let mut v = vec![PerfItem::Overview, PerfItem::Cpu, PerfItem::Mem];
        for i in 0..self.snap.disks.len() {
            if self.perf_disk_visible(i) {
                v.push(PerfItem::Disk(i));
            }
        }
        for i in 0..self.snap.nets.len() {
            if self.perf_net_visible(i) {
                v.push(PerfItem::Net(i));
            }
        }
        for i in 0..self.snap.gpus.len() {
            v.push(PerfItem::Gpu(i));
        }
        v
    }

    pub fn points(&self) -> usize {
        let iv = (self.s.interval_ms.max(250)) as usize;
        (60_000 / iv).max(10) + 1
    }

    /// Draws a graph frame + series. `max` scales values.
    pub fn graph(&mut self, r: Rect, accent: u32, series: &[Series], max: f32, grid: bool) {
        if r.w() < 4 || r.h() < 4 {
            return;
        }
        let (bg, gridc, _line, _fill) = self.th.graph_colors(accent);
        let classic = self.th.graph_style == GraphStyle::Classic;
        self.g.fill(r, bg);
        let inner = r.inset(1, 1);
        if grid {
            let n0 = self.g.clip(inner);
            if classic {
                // Scrolling 12px phosphor grid like the Windows 7 Task Manager
                let cell = self.g.s(12).max(6);
                let step = (inner.w() as f32 / (self.points() - 1) as f32).max(1.0);
                let off = ((self.snap.seq as f32 * step) as i32).rem_euclid(cell);
                let mut x = inner.right - off;
                while x > inner.left {
                    self.g.vline(x, inner.top, inner.bottom, gridc);
                    x -= cell;
                }
                let mut y = inner.bottom - 1;
                while y > inner.top {
                    self.g.hline(inner.left, inner.right, y, gridc);
                    y -= cell;
                }
            } else {
                for i in 1..10 {
                    let y = inner.top + inner.h() * i / 10;
                    self.g.hline(inner.left, inner.right, y, gridc);
                }
                // vertical grid scrolls with time, like Task Manager
                let cols = 20;
                let step = inner.w() as f32 / cols as f32;
                let px_per_sample = inner.w() as f32 / (self.points() - 1) as f32;
                let off = (self.snap.seq as f32 * px_per_sample) % step;
                for i in 0..=cols {
                    let x = inner.right - (i as f32 * step + off) as i32;
                    if x > inner.left && x < inner.right {
                        self.g.vline(x, inner.top, inner.bottom, gridc);
                    }
                }
            }
            self.g.unclip(n0);
        }
        let pts = self.points();
        for s in series {
            let (_, _, line, fillc) = self.th.graph_colors(s.color);
            let fill = if s.fill && self.th.graph_style != GraphStyle::Line {
                Some(if self.g.smooth { (line, if classic { 70u8 } else { 48u8 }) } else { (fillc, 255u8) })
            } else {
                None
            };
            let width = if self.th.graph_style == GraphStyle::Line { 1.6 } else { 1.0 };
            self.g.series(inner, s.data, pts, max, line, fill, s.dashed, width);
        }
        let border = if classic { rgb(0, 128, 64) } else { blend(bg, accent, 0.6) };
        self.g.frame(r, border);
    }

    fn mini_graph(&mut self, r: Rect, color: u32, data: &[f32], max: f32) {
        self.graph(r, color, &[Series { data, color, dashed: false, fill: true }], max, false);
    }

    /// The Memory thumbnail: in use in front, with committed and (in a virtual machine) what the
    /// host reserved showing above it from behind.
    fn mini_memory(&mut self, r: Rect) {
        let mem = self.th.mem;
        let sn = self.snap.clone();
        let commit_c = commit_color(mem);
        let (front, mut behind, max) = match &sn.mem.guest {
            Some(g) => (&g.used, vec![(&g.commit, commit_c), (&g.host, HOST_COLOR)], g.max_gb().max(0.1)),
            None => (&sn.mem.hist, vec![(&sn.mem.commit_hist, commit_c)], 100.0),
        };
        self.graph(r, mem, &[], max, false);
        let last = |v: &[f32]| v.last().copied().unwrap_or(0.0);
        // the tallest furthest back
        behind.sort_by(|a, b| last(b.0).total_cmp(&last(a.0)));
        behind.push((front, mem));
        let (bg, _, _, _) = self.th.graph_colors(mem);
        let (pts, inner) = (self.points(), r.inset(1, 1));
        for (data, color) in behind {
            let (_, _, line, _) = self.th.graph_colors(color);
            // solid, so the ones behind don't tint the ones in front
            let fill = (self.th.graph_style != GraphStyle::Line).then(|| (blend(bg, line, 0.35), 255u8));
            self.g.series(inner, data, pts, max, line, fill, false, 1.0);
        }
    }

    pub fn draw_perf(&mut self, body: Rect) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let items = self.perf_items();
        // only reset the selection once real data exists (devices appear with the first sample)
        if self.perf_sel >= items.len() && self.snap.seq > 2 {
            self.perf_sel = 1;
        }
        let sel_idx = self.perf_sel.min(items.len() - 1);
        // ---------------- left list ----------------
        let list_w = s(240);
        let list = rc(body.left, body.top, body.left + list_w, body.bottom);
        self.hit(list, Hit::PerfList);
        let item_h = s(66);
        let total_h = item_h * items.len() as i32 + s(16);
        self.perf_scroll = self.perf_scroll.clamp(0, (total_h - list.h()).max(0));
        let n0 = self.g.clip(list);
        let sn = self.snap.clone();
        let mut y = list.top + s(8) - self.perf_scroll;
        for (i, it) in items.iter().enumerate() {
            let ir = rc(list.left + s(6), y, list.right - s(6), y + item_h - s(4));
            let sel = i == sel_idx;
            if sel || self.hover == Hit::PerfItem(i) {
                self.g.round_rect(ir, s(4), if sel { th.selected } else { th.hover }, None);
            }
            let gr = rc(ir.left + s(8), ir.top + s(8), ir.left + s(78), ir.bottom - s(8));
            let tx = gr.right + s(12);
            let (title, sub1, sub2, color): (String, String, String, u32) = match *it {
                PerfItem::Overview => {
                    self.overview_glyph(gr);
                    (tr!("Overview").into(), tr!("All resources").into(), tr!("Classic summary").into(), th.accent)
                }
                PerfItem::Cpu => {
                    self.mini_graph(gr, th.cpu, &sn.cpu.hist, 100.0);
                    ("CPU".into(), format!("{:.0}%  {}", sn.cpu.total, fmt_freq_mhz(sn.cpu.freq_mhz)), String::new(), th.cpu)
                }
                PerfItem::Mem => {
                    let used = sn.mem.d.total - sn.mem.d.avail;
                    // in a virtual machine, of all its memory and not only what the host gave it so far
                    let total = match &sn.mem.guest {
                        Some(g) => {
                            self.mini_memory(gr);
                            g.max.max(1)
                        }
                        None => {
                            self.mini_memory(gr);
                            sn.mem.d.total.max(1)
                        }
                    };
                    (
                        tr!("Memory").into(),
                        tf!("{0}/{1} GB ({2}%)", format!("{:.1}", used as f64 / 1073741824.0), format!("{:.1}", total as f64 / 1073741824.0), format!("{:.0}", used as f64 / total as f64 * 100.0)),
                        String::new(),
                        th.mem,
                    )
                }
                PerfItem::Disk(d) => {
                    let dk = &sn.disks[d];
                    self.mini_graph(gr, th.disk, &dk.hist, 100.0);
                    (tf!("Disk {0} ({1})", dk.st.index, dk.st.letters), dk.st.kind.clone(), format!("{:.0}%", dk.active), th.disk)
                }
                PerfItem::Net(n) => {
                    let nt = &sn.nets[n];
                    let mx = nice_max(nt.hist_send.iter().chain(nt.hist_recv.iter()).fold(0.0f32, |a, &b| a.max(b)).max(100_000.0));
                    self.graph(gr, th.net, &[Series { data: &nt.hist_recv, color: th.net, dashed: false, fill: true }, Series { data: &nt.hist_send, color: th.net, dashed: true, fill: false }], mx, false);
                    (nt.st.kind.to_string(), nt.st.alias.clone(), format!("S: {} R: {}", fmt_bits(nt.send), fmt_bits(nt.recv)), th.net)
                }
                PerfItem::Gpu(gi) => {
                    let gp = &sn.gpus[gi];
                    self.mini_graph(gr, th.gpu, &gp.hist, 100.0);
                    (format!("GPU {}", gi), gp.st.name.clone(), format!("{:.0}%", gp.util), th.gpu)
                }
            };
            let _ = color;
            self.g.text(rc(tx, ir.top + s(6), ir.right - s(4), ir.top + s(28)), &title, F_SECTION, th.text, AL_LEFT);
            self.g.text(rc(tx, ir.top + s(27), ir.right - s(4), ir.top + s(43)), &sub1, F_SMALL, th.text2, AL_LEFT);
            if !sub2.is_empty() {
                self.g.text(rc(tx, ir.top + s(42), ir.right - s(4), ir.top + s(58)), &sub2, F_SMALL, th.text2, AL_LEFT);
            }
            self.hit(ir, Hit::PerfItem(i));
            y += item_h;
        }
        self.g.unclip(n0);
        // ---------------- detail ----------------
        let detail = rc(list.right + s(12), body.top + s(12), body.right - s(20), body.bottom - s(12));
        match items[sel_idx] {
            PerfItem::Overview => self.draw_overview(detail),
            PerfItem::Cpu => self.draw_cpu_detail(detail),
            PerfItem::Mem => self.draw_mem_detail(detail),
            PerfItem::Disk(d) => self.draw_disk_detail(detail, d),
            PerfItem::Net(n) => self.draw_net_detail(detail, n),
            PerfItem::Gpu(gi) => self.draw_gpu_detail(detail, gi),
        }
    }

    fn overview_glyph(&mut self, r: Rect) {
        let th = self.th.clone();
        let (bg, _, _, _) = th.graph_colors(th.cpu);
        self.g.fill(r, bg);
        let sn = self.snap.clone();
        let mem = match &sn.mem.guest {
            Some(g) => g.used.last().copied().unwrap_or(0.0) / g.max_gb().max(0.1) * 100.0,
            None => sn.mem.hist.last().copied().unwrap_or(0.0),
        };
        let vals = [sn.cpu.total, mem, sn.disk_total, sn.gpu_total];
        let cols = [th.cpu, th.mem, th.disk, th.gpu];
        let bw = (r.w() - self.g.s(10)) / 4;
        for i in 0..4 {
            let x = r.left + self.g.s(2) + i as i32 * (bw + self.g.s(2));
            let h = ((r.h() - self.g.s(4)) as f32 * vals[i] / 100.0).max(1.0) as i32;
            let (_, _, line, _) = th.graph_colors(cols[i]);
            self.g.fill(rc(x, r.bottom - self.g.s(2) - h, x + bw, r.bottom - self.g.s(2)), line);
        }
        self.g.frame(r, blend(bg, th.accent, 0.6));
    }

    fn detail_header(&mut self, r: Rect, title: &str, right: &str) -> Rect {
        let th = self.th.clone();
        let h = self.g.s(44);
        self.g.text(rc(r.left, r.top, r.left + self.g.s(400), r.top + h), title, F_BIG, th.text, AL_LEFT);
        self.g.text(rc(r.left + self.g.s(200), r.top, r.right, r.top + h), right, F_SECTION, th.text, AL_RIGHT);
        rc(r.left, r.top + h + self.g.s(4), r.right, r.bottom)
    }

    fn graph_labels(&mut self, r: Rect, left: &str, right: &str) {
        let th = self.th.clone();
        self.g.text(rc(r.left, r.top, r.right, r.bottom), left, F_SMALL, th.text2, AL_LEFT);
        self.g.text(rc(r.left, r.top, r.right, r.bottom), right, F_SMALL, th.text2, AL_RIGHT);
    }

    /// Stat blocks (label + large value) laid out in rows; returns used height.
    fn stats(&mut self, x: i32, y: i32, rows: &[&[(&str, String)]]) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let mut yy = y;
        for row in rows {
            let mut xx = x;
            for (label, value) in row.iter() {
                let w = (self.g.text_width(value, F_STAT).max(self.g.text_width(label, F_SMALL)) + s(22)).max(s(70));
                self.g.text(rc(xx, yy, xx + w, yy + s(18)), label, F_SMALL, th.text2, AL_LEFT);
                self.g.text(rc(xx, yy + s(16), xx + w + s(40), yy + s(46)), value, F_STAT, th.text, AL_LEFT);
                xx += w;
            }
            yy += s(54);
        }
        yy - y
    }

    fn kv_table(&mut self, x: i32, y: i32, rows: &[(&str, String)]) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let lw = rows.iter().map(|(l, _)| self.g.text_width(l, F_SMALL)).max().unwrap_or(0) + s(18);
        let mut yy = y;
        for (l, v) in rows {
            self.g.text(rc(x, yy, x + lw, yy + s(18)), l, F_SMALL, th.text2, AL_LEFT);
            self.g.text(rc(x + lw, yy, x + lw + s(260), yy + s(18)), v, F_SMALL, th.text, AL_LEFT);
            yy += s(18);
        }
    }

    fn draw_cpu_detail(&mut self, r: Rect) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let r = self.detail_header(r, "CPU", &sn.cpu_static.name);
        let stats_h = s(190);
        self.graph_labels(rc(r.left, r.top, r.right, r.top + s(18)), "% Utilization over 60 seconds", "100%");
        let ga = rc(r.left, r.top + s(20), r.right, r.bottom - stats_h - s(20));
        self.hit(ga, Hit::PerfGraph);
        let kernel = self.s.show_kernel;
        if self.cpu_logical && sn.cpu.core_hist.len() > 1 {
            let n = sn.cpu.core_hist.len();
            let rows = ((n as f32).sqrt().floor() as usize).max(1);
            let cols = (n + rows - 1) / rows;
            let gap = s(4);
            let cw = (ga.w() - gap * (cols as i32 - 1)) / cols as i32;
            let ch = (ga.h() - gap * (rows as i32 - 1)) / rows as i32;
            for i in 0..n {
                let (cx, cy) = ((i % cols) as i32, (i / cols) as i32);
                let gr = rwh(ga.left + cx * (cw + gap), ga.top + cy * (ch + gap), cw, ch);
                let mut series = vec![Series { data: &sn.cpu.core_hist[i], color: th.cpu, dashed: false, fill: true }];
                if kernel {
                    series.push(Series { data: &sn.cpu.core_kernel_hist[i], color: blend(th.cpu, 0, 0.35), dashed: false, fill: true });
                }
                self.graph(gr, th.cpu, &series, 100.0, true);
            }
        } else {
            let mut series = vec![Series { data: &sn.cpu.hist, color: th.cpu, dashed: false, fill: true }];
            if kernel {
                series.push(Series { data: &sn.cpu.hist_kernel, color: blend(th.cpu, 0, 0.35), dashed: false, fill: true });
            }
            self.graph(ga, th.cpu, &series, 100.0, true);
        }
        self.graph_labels(rc(ga.left, ga.bottom + s(2), ga.right, ga.bottom + s(18)), "60 seconds", "0");
        let sy = ga.bottom + s(28);
        let procs = sn.procs.len().saturating_sub(1);
        self.stats(
            r.left,
            sy,
            &[
                &[(tr!("Utilization"), format!("{:.0}%", sn.cpu.total)), (tr!("Speed"), fmt_freq_mhz(sn.cpu.freq_mhz))],
                &[(tr!("Processes"), procs.to_string()), (tr!("Threads"), sn.thread_count.to_string()), (tr!("Handles"), sn.handle_count.to_string())],
                &[(tr!("Up time"), fmt_uptime_ms(sn.uptime_ms))],
            ],
        );
        let cs = &sn.cpu_static;
        let kx = r.left + s(330).max(r.w() / 2 - s(40));
        self.kv_table(
            kx,
            sy,
            &[
                (tr!("Base speed:"), format!("{:.2} GHz", cs.base_mhz as f64 / 1000.0)),
                (tr!("Sockets:"), cs.sockets.to_string()),
                (tr!("Cores:"), cs.cores.to_string()),
                (tr!("Logical processors:"), cs.logical.to_string()),
                (tr!("Virtualization:"), if cs.virtualization { tr!("Enabled").into() } else { tr!("Disabled").into() }),
                ("L1 cache:", fmt_bytes(cs.l1)),
                ("L2 cache:", fmt_bytes(cs.l2)),
                ("L3 cache:", fmt_bytes(cs.l3)),
                (tr!("Kernel time:"), format!("{:.1}%", sn.cpu.kernel)),
                ("Interrupts / DPCs:", format!("{:.1}%", sn.cpu.interrupts)),
            ],
        );
    }

    fn draw_mem_detail(&mut self, r: Rect) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let ms = &sn.mem_static;
        let all = sn.mem.guest.as_ref().map_or(sn.mem.d.total, |g| g.max).max(1);
        let total_gb = all as f64 / 1073741824.0;
        let right = if ms.mem_type.is_empty() { format!("{:.1} GB", ms.installed as f64 / 1073741824.0) } else { format!("{:.1} GB {}", ms.installed as f64 / 1073741824.0, ms.mem_type) };
        let r = self.detail_header(r, tr!("Memory"), &right);
        let stats_h = s(200);
        self.graph_labels(rc(r.left, r.top, r.right, r.top + s(18)), tr!("Memory usage"), &format!("{:.1} GB", total_gb));
        let comp_h = s(44);
        let ga = rc(r.left, r.top + s(20), r.right, r.bottom - stats_h - comp_h - s(44));
        self.hit(ga, Hit::PerfGraph);
        self.memory_graph(ga);
        self.graph_labels(rc(ga.left, ga.bottom + s(2), ga.right, ga.bottom + s(18)), "60 seconds", "0");
        // composition bar
        let cy = ga.bottom + s(24);
        self.graph_labels(rc(r.left, cy, r.right, cy + s(18)), tr!("Memory composition"), "");
        let bar = rc(r.left, cy + s(20), r.right, cy + s(20) + comp_h - s(8));
        let total = all as f64;
        let in_use = sn.mem.d.total.saturating_sub(sn.mem.d.avail).saturating_sub(sn.mem.modified);
        let segs = [(in_use, 0.55f32, tr!("In use")), (sn.mem.modified, 0.3, tr!("Modified")), (sn.mem.standby, 0.15, tr!("Standby")), (sn.mem.free, 0.0, tr!("Free"))];
        let (gbg, _, line, _) = th.graph_colors(th.mem);
        let mut x = bar.left as f64;
        for (v, a, _) in segs {
            let w = v as f64 / total * bar.w() as f64;
            let sr = rc(x as i32, bar.top, (x + w) as i32, bar.bottom);
            self.g.fill(sr, blend(gbg, line, a));
            self.g.vline(sr.right, bar.top, bar.bottom, blend(gbg, line, 0.7));
            x += w;
        }
        self.g.frame(bar, blend(gbg, line, 0.7));
        if sn.mem.guest.is_some() {
            // the rest of the bar: what the host hasn't given
            let sr = rc(x as i32, bar.top, bar.right, bar.bottom);
            let label = tr!("Not reserved from the host");
            if sr.w() > self.g.text_width(label, F_SMALL) + s(16) {
                self.g.text(rc(sr.left + s(8), sr.top, sr.right, sr.bottom), label, F_SMALL, th.text2, AL_LEFT);
            }
        }
        let sy = bar.bottom + s(16);
        let gb = |b: u64| format!("{:.1} GB", b as f64 / 1073741824.0);
        let mb = |b: u64| format!("{} MB", fmt_thousands(b / 1048576));
        let mut pools = vec![(tr!("Paged pool"), mb(sn.mem.d.paged_pool)), (tr!("Non-paged pool"), mb(sn.mem.d.nonpaged_pool))];
        if sn.mem.guest.is_some() {
            pools.push((tr!("Reserved from host"), format!("{:.1}/{}", sn.mem.d.total as f64 / 1073741824.0, gb(all))));
        }
        self.stats(
            r.left,
            sy,
            &[
                &[(tr!("In use (Compressed)"), format!("{} ({})", gb(sn.mem.d.total - sn.mem.d.avail), mb(sn.mem.compressed))), (tr!("Available"), gb(sn.mem.d.avail))],
                &[(tr!("Committed"), format!("{}/{}", gb(sn.mem.d.commit), gb(sn.mem.d.commit_limit))), (tr!("Cached"), gb(sn.mem.standby + sn.mem.modified))],
                &pools,
            ],
        );
        let kx = r.left + s(380).max(r.w() / 2);
        let hw_res = ms.installed.saturating_sub(sn.mem.d.total);
        self.kv_table(
            kx,
            sy,
            &[
                (tr!("Speed:"), if ms.speed_mts > 0 { format!("{} MT/s", ms.speed_mts) } else { tr!("Unknown").into() }),
                (tr!("Slots used:"), if ms.slots_total > 0 { format!("{} of {}", ms.slots_used, ms.slots_total) } else { tr!("Unknown").into() }),
                (tr!("Form factor:"), if ms.form_factor.is_empty() { tr!("Unknown").into() } else { ms.form_factor.clone() }),
                (if sn.mem.guest.is_some() { tr!("Not given by host:") } else { tr!("Hardware reserved:") }, mb(hw_res)),
                ("VMs & containers:", mb(sn.virt.acct.vms())),
                (tr!("Modified:"), mb(sn.mem.modified)),
                (tr!("Standby:"), mb(sn.mem.standby)),
                (tr!("Free:"), mb(sn.mem.free)),
                (tr!("Page faults/sec:"), fmt_thousands(sn.mem.page_faults as u64)),
                (tr!("Hard faults/sec:"), fmt_thousands(sn.mem.hard_faults as u64)),
            ],
        );
        let _ = th;
    }

    fn draw_disk_detail(&mut self, r: Rect, d: usize) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let dk = &sn.disks[d];
        let r = self.detail_header(r, &tf!("Disk {0} ({1})", dk.st.index, dk.st.letters), &dk.st.model);
        let stats_h = s(130);
        let avail = r.h() - stats_h - s(80);
        let g1h = avail * 6 / 10;
        self.graph_labels(rc(r.left, r.top, r.right, r.top + s(18)), tr!("Active time"), "100%");
        let g1 = rc(r.left, r.top + s(20), r.right, r.top + s(20) + g1h);
        self.hit(g1, Hit::PerfGraph);
        self.graph(g1, th.disk, &[Series { data: &dk.hist, color: th.disk, dashed: false, fill: true }], 100.0, true);
        self.graph_labels(rc(g1.left, g1.bottom + s(2), g1.right, g1.bottom + s(18)), "60 seconds", "0");
        let mx = nice_max(dk.hist_read.iter().chain(dk.hist_write.iter()).fold(0.0f32, |a, &b| a.max(b)).max(102400.0));
        let y2 = g1.bottom + s(22);
        self.graph_labels(rc(r.left, y2, r.right, y2 + s(18)), tr!("Disk transfer rate"), &fmt_rate_auto(mx as f64));
        let g2 = rc(r.left, y2 + s(20), r.right, r.bottom - stats_h - s(20));
        self.graph(g2, th.disk, &[Series { data: &dk.hist_read, color: th.disk, dashed: false, fill: true }, Series { data: &dk.hist_write, color: th.disk, dashed: true, fill: false }], mx, true);
        self.graph_labels(rc(g2.left, g2.bottom + s(2), g2.right, g2.bottom + s(18)), "60 seconds", "0");
        let sy = g2.bottom + s(26);
        self.stats(
            r.left,
            sy,
            &[
                &[(tr!("Active time"), format!("{:.0}%", dk.active)), (tr!("Average response time"), format!("{:.1} ms", dk.resp_ms))],
                &[(tr!("Read speed"), fmt_rate_auto(dk.read)), (tr!("Write speed"), fmt_rate_auto(dk.write))],
            ],
        );
        let vols: Vec<_> = sn.volumes.iter().filter(|v| dk.st.letters.split_whitespace().any(|l| l.eq_ignore_ascii_case(&v.letter))).collect();
        let formatted: u64 = vols.iter().map(|v| v.total).sum();
        let free: u64 = vols.iter().map(|v| v.free).sum();
        let kx = r.left + s(380).max(r.w() / 2);
        self.kv_table(
            kx,
            sy,
            &[
                (tr!("Capacity:"), if dk.st.size > 0 { fmt_gb(dk.st.size) } else { tr!("Unknown").into() }),
                (tr!("Formatted:"), if formatted > 0 { fmt_gb(formatted) } else { "-".into() }),
                (tr!("Free space:"), if formatted > 0 { fmt_gb(free) } else { "-".into() }),
                (tr!("System disk:"), if dk.st.system { tr!("Yes").into() } else { tr!("No").into() }),
                (tr!("Page file:"), if dk.st.pagefile { tr!("Yes").into() } else { tr!("No").into() }),
                (tr!("Type:"), dk.st.kind.clone()),
                (tr!("Queue length:"), format!("{:.0}", dk.queue)),
            ],
        );
    }

    fn draw_net_detail(&mut self, r: Rect, n: usize) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let nt = &sn.nets[n];
        let r = self.detail_header(r, nt.st.kind, &nt.st.description);
        let stats_h = s(140);
        let mx = nice_max(nt.hist_send.iter().chain(nt.hist_recv.iter()).fold(0.0f32, |a, &b| a.max(b)).max(100_000.0));
        self.graph_labels(rc(r.left, r.top, r.right, r.top + s(18)), tr!("Throughput"), &fmt_bits(mx as f64));
        let ga = rc(r.left, r.top + s(20), r.right, r.bottom - stats_h - s(24));
        self.hit(ga, Hit::PerfGraph);
        self.graph(ga, th.net, &[Series { data: &nt.hist_recv, color: th.net, dashed: false, fill: true }, Series { data: &nt.hist_send, color: th.net, dashed: true, fill: false }], mx, true);
        self.graph_labels(rc(ga.left, ga.bottom + s(2), ga.right, ga.bottom + s(18)), tr!("60 seconds  (solid: receive, dashed: send)"), "0");
        let sy = ga.bottom + s(28);
        self.stats(r.left, sy, &[&[(tr!("Send"), fmt_bits(nt.send)), (tr!("Receive"), fmt_bits(nt.recv))], &[(tr!("Total sent"), fmt_bytes(nt.total_sent)), (tr!("Total received"), fmt_bytes(nt.total_recv))]]);
        let kx = r.left + s(380).max(r.w() / 2);
        self.kv_table(
            kx,
            sy,
            &[
                (tr!("Adapter name:"), nt.st.alias.clone()),
                (tr!("Connection type:"), nt.st.kind.to_string()),
                (tr!("Link speed:"), if nt.st.link_speed > 0 { fmt_bits(nt.st.link_speed as f64) } else { "-".into() }),
                ("IPv4 address:", if nt.st.ipv4.is_empty() { "-".into() } else { nt.st.ipv4.clone() }),
                ("IPv6 address:", if nt.st.ipv6.is_empty() { "-".into() } else { nt.st.ipv6.clone() }),
                (tr!("Physical address:"), nt.st.mac.clone()),
            ],
        );
    }

    fn draw_gpu_detail(&mut self, r: Rect, gi: usize) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let gp = &sn.gpus[gi];
        let r = self.detail_header(r, &format!("GPU {}", gi), &gp.st.name);
        let stats_h = s(130);
        let avail = r.h() - stats_h - s(40);
        let eng_h = avail * 45 / 100;
        let mem_h = (avail - eng_h - s(80)) / 2;
        // 4 engine graphs
        let engines: Vec<_> = gp.engines.iter().take(4).collect();
        let n = engines.len().max(1) as i32;
        let gap = s(12);
        let ew = (r.w() - gap * (n - 1)) / n;
        for (i, e) in engines.iter().enumerate() {
            let x = r.left + i as i32 * (ew + gap);
            self.graph_labels(rc(x, r.top, x + ew, r.top + s(18)), &e.name, &format!("{:.0}%", e.util));
            let gr = rc(x, r.top + s(20), x + ew, r.top + s(20) + eng_h);
            self.graph(gr, th.gpu, &[Series { data: &e.hist, color: th.gpu, dashed: false, fill: true }], 100.0, true);
        }
        let y = r.top + s(28) + eng_h;
        self.graph_labels(rc(r.left, y, r.right, y + s(18)), tr!("Dedicated GPU memory usage"), &fmt_gb(gp.st.dedicated));
        let g1 = rc(r.left, y + s(20), r.right, y + s(20) + mem_h);
        self.graph(g1, th.gpu, &[Series { data: &gp.hist_dedicated, color: th.gpu, dashed: false, fill: true }], 100.0, true);
        let y = g1.bottom + s(8);
        self.graph_labels(rc(r.left, y, r.right, y + s(18)), tr!("Shared GPU memory usage"), &fmt_gb(gp.st.shared));
        let g2 = rc(r.left, y + s(20), r.right, y + s(20) + mem_h);
        self.graph(g2, th.gpu, &[Series { data: &gp.hist_shared, color: th.gpu, dashed: false, fill: true }], 100.0, true);
        let sy = g2.bottom + s(16);
        self.stats(
            r.left,
            sy,
            &[
                &[(tr!("Utilization"), format!("{:.0}%", gp.util)), (tr!("Dedicated GPU memory"), format!("{:.1}/{:.1} GB", gp.dedicated_used as f64 / 1073741824.0, gp.st.dedicated as f64 / 1073741824.0))],
                &[(tr!("GPU memory"), format!("{:.1}/{:.1} GB", (gp.dedicated_used + gp.shared_used) as f64 / 1073741824.0, (gp.st.dedicated + gp.st.shared) as f64 / 1073741824.0)), (tr!("Shared GPU memory"), format!("{:.1}/{:.1} GB", gp.shared_used as f64 / 1073741824.0, gp.st.shared as f64 / 1073741824.0))],
            ],
        );
        let kx = r.left + s(420).max(r.w() / 2 + s(40));
        self.kv_table(kx, sy, &[(tr!("Driver version:"), gp.st.driver_version.clone()), (tr!("Driver date:"), gp.st.driver_date.clone()), (tr!("Engines:"), gp.engines.len().to_string()), ("LUID:", format!("0x{:X}", gp.st.luid))]);
    }

    // ---------------------------------------------------------------------------------------------
    // Classic overview (Windows 7 Performance tab, extended with disk/network/GPU)
    // ---------------------------------------------------------------------------------------------

    /// Small graphs laid out like the per-core CPU history, each labelled in its top-left corner.
    fn graph_grid(&mut self, r: Rect, cells: Vec<Cell>) {
        let n = cells.len().max(1) as i32;
        let cols = if n <= 4 { n } else { (n + 1) / 2 };
        self.graph_grid_cols(r, cells, cols);
    }

    fn graph_grid_cols(&mut self, r: Rect, cells: Vec<Cell>, cols: i32) {
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let n = cells.len() as i32;
        if n == 0 {
            return;
        }
        let cols = cols.clamp(1, n);
        let rows = (n + cols - 1) / cols;
        let gap = s(4);
        let cw = (r.w() - gap * (cols - 1)) / cols;
        let ch = (r.h() - gap * (rows - 1)) / rows;
        for (k, c) in cells.iter().enumerate() {
            let k = k as i32;
            let gr = rwh(r.left + (k % cols) * (cw + gap), r.top + (k / cols) * (ch + gap), cw, ch);
            self.graph(gr, c.color, &c.series, c.max, true);
            let (bg, _, line, _) = self.th.graph_colors(c.color);
            let tr = rc(gr.left + s(5), gr.top + s(3), gr.right - s(5), gr.top + s(17));
            let fg = blend(bg, line, 0.9);
            self.g.text(tr, &c.label, F_SMALL, fg, AL_LEFT);
            let lw = self.g.text_width(&c.label, F_SMALL);
            if gr.w() > lw + self.g.text_width(&c.value, F_SMALL) + s(24) {
                self.g.text(tr, &c.value, F_SMALL, fg, AL_RIGHT);
            }
        }
        self.hit(r, Hit::PerfGraph);
    }

    /// In use and committed; in a virtual machine also what the host reserved for it, all three in
    /// GB on the scale of all the memory the machine was set up with.
    fn memory_graph(&mut self, r: Rect) {
        let mem = self.th.mem;
        let sn = self.snap.clone();
        let commit_c = commit_color(mem);
        let last = |v: &[f32]| v.last().copied().unwrap_or(0.0);
        let line = |data, color| Series { data, color, dashed: false, fill: false };
        if let Some(g) = &sn.mem.guest {
            let max = g.max_gb().max(0.1);
            self.graph(r, mem, &[Series { data: &g.used, color: mem, dashed: false, fill: true }, line(&g.commit, commit_c), line(&g.host, HOST_COLOR)], max, true);
            self.legend(r, &[(mem, tf!("In use {0} GB", format!("{:.1}", last(&g.used)))), (commit_c, tf!("Committed {0} GB", format!("{:.1}", last(&g.commit)))), (HOST_COLOR, tf!("Reserved from host {0}/{1} GB", format!("{:.1}", last(&g.host)), format!("{:.1}", max)))]);
        } else {
            self.graph(r, mem, &[Series { data: &sn.mem.hist, color: mem, dashed: false, fill: true }, line(&sn.mem.commit_hist, commit_c)], 100.0, true);
            self.legend(r, &[(mem, tf!("In use {0}%", format!("{:.0}", last(&sn.mem.hist)))), (commit_c, tf!("Committed {0}%", format!("{:.0}", last(&sn.mem.commit_hist))))]);
        }
    }

    /// Colour swatches with labels in the top-left corner of a graph.
    fn legend(&mut self, r: Rect, items: &[(u32, String)]) {
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let (bg, _, _, _) = self.th.graph_colors(items.first().map_or(0, |i| i.0));
        let mut x = r.left + s(6);
        let y = r.top + s(4);
        for (c, label) in items {
            let (_, _, line, _) = self.th.graph_colors(*c);
            self.g.fill(rc(x, y + s(6), x + s(12), y + s(9)), line);
            x += s(16);
            let w = self.g.text_width(label, F_SMALL);
            self.g.text(rc(x, y, x + w + s(2), y + s(15)), label, F_SMALL, blend(bg, line, 0.9), AL_LEFT);
            x += w + s(14);
        }
    }

    pub fn group_box(&mut self, r: Rect, title: &str) -> Rect {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let ty = r.top + s(8);
        if th.classic {
            let c = rgb(213, 223, 229);
            self.g.frame(rc(r.left, ty, r.right, r.bottom), c);
            let tw = self.g.text_width(title, F_UI) + s(8);
            self.g.fill(rc(r.left + s(6), r.top, r.left + s(6) + tw, r.top + s(16)), th.content);
            self.g.text(rc(r.left + s(10), r.top, r.left + s(6) + tw + s(4), r.top + s(16)), title, F_UI, rgb(0, 51, 153), AL_LEFT);
        } else {
            self.g.round_rect(rc(r.left, ty, r.right, r.bottom), s(6), blend(th.content, th.text, 0.03), Some(th.content_border));
            let tw = self.g.text_width(title, F_UI_SEMI) + s(10);
            self.g.fill(rc(r.left + s(8), r.top, r.left + s(8) + tw, r.top + s(16)), th.content);
            self.g.text(rc(r.left + s(12), r.top, r.left + s(8) + tw + s(4), r.top + s(16)), title, F_UI_SEMI, th.text, AL_LEFT);
        }
        rc(r.left + s(8), ty + s(14), r.right - s(8), r.bottom - s(8))
    }

    fn meter(&mut self, r: Rect, pct: f32, label: &str, color: u32) {
        self.meter_over(r, pct, label, color, &[]);
    }

    /// A gauge with other levels (percent, colour) behind the main one.
    fn meter_over(&mut self, r: Rect, pct: f32, label: &str, color: u32, behind: &[(f32, u32)]) {
        let mut behind: Vec<(f32, u32)> = behind.iter().map(|&(p, c)| (p, self.th.graph_colors(c).2)).collect();
        behind.sort_by(|a, b| b.0.total_cmp(&a.0));
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let (bg, _, line, _) = th.graph_colors(color);
        if th.graph_style == GraphStyle::Classic {
            // LED bar meter
            self.g.fill(r, 0);
            let text_h = s(18);
            let area = rc(r.left + s(14), r.top + s(6), r.right - s(14), r.bottom - text_h - s(4));
            let seg_h = s(3).max(2);
            let n = (area.h() / seg_h).max(1);
            let lit = ((pct / 100.0) * n as f32).round() as i32;
            let half = (area.w() - s(4)) / 2;
            for i in 0..n {
                let y = area.bottom - (i + 1) * seg_h;
                // the lowest level that reaches this segment
                let back = behind.iter().rev().find(|b| i < ((b.0 / 100.0) * n as f32).round() as i32);
                let c = if i < lit { line } else { back.map_or(rgb(0, 90, 0), |b| b.1) };
                self.g.fill(rc(area.left, y, area.left + half, y + seg_h - 1), c);
                self.g.fill(rc(area.left + half + s(4), y, area.right, y + seg_h - 1), c);
            }
            self.g.text(rc(r.left, r.bottom - text_h - s(2), r.right, r.bottom - s(2)), label, F_UI, line, AL_CENTER);
        } else {
            // modern gauge: rounded track with a filled level
            self.g.fill(r, th.content);
            let text_h = s(22);
            let track = rc(r.left + r.w() / 2 - s(14), r.top + s(4), r.left + r.w() / 2 + s(14), r.bottom - text_h - s(4));
            self.g.round_rect(track, s(6), blend(bg, line, 0.15), None);
            for (pct, line) in behind.into_iter().chain([(pct, line)]) {
                let fh = (track.h() as f32 * pct.clamp(0.0, 100.0) / 100.0) as i32;
                if fh > s(2) {
                    self.g.round_rect(rc(track.left, track.bottom - fh, track.right, track.bottom), s(6), line, None);
                }
            }
            self.g.text(rc(r.left, r.bottom - text_h, r.right, r.bottom), label, F_UI_SEMI, th.text, AL_CENTER);
        }
    }

    fn draw_overview(&mut self, r: Rect) {
        let th = self.th.clone();
        let sn = self.snap.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let bottom_h = s(150);
        let rows_area = rc(r.left, r.top, r.right, r.bottom - bottom_h - s(8));
        let has_gpu = !sn.gpus.is_empty();
        let nrows = if has_gpu { 5 } else { 4 };
        let row_h = (rows_area.h() / nrows).max(s(70));
        let meter_w = s(120);
        let gap = s(8);
        let mem_used_pct = sn.mem.hist.last().copied().unwrap_or(0.0);
        let used = sn.mem.d.total.saturating_sub(sn.mem.d.avail);
        let net_max = nice_max(self.x_hist.net_bits.iter().fold(0.0f32, |a, &b| a.max(b)).max(1_000_000.0));
        let disk_max = nice_max(self.x_hist.disk_bytes.iter().fold(0.0f32, |a, &b| a.max(b)).max(1_048_576.0));
        let xh = std::mem::take(&mut self.x_hist);
        // the overview follows the list's vEthernet / removable-disk filters
        let disks: Vec<usize> = (0..sn.disks.len()).filter(|&d| self.perf_disk_visible(d)).collect();
        let nets: Vec<usize> = (0..sn.nets.len()).filter(|&n| self.perf_net_visible(n)).collect();
        let disk_active = disks.iter().map(|&d| sn.disks[d].active).fold(0.0f32, f32::max);
        let net_bps: f64 = nets.iter().map(|&n| sn.nets[n].send + sn.nets[n].recv).sum();
        for i in 0..nrows {
            let y = rows_area.top + i * row_h;
            let mr = rc(r.left, y, r.left + meter_w, y + row_h - gap);
            let hr = rc(mr.right + gap, y, r.right, y + row_h - gap);
            match i {
                0 => {
                    let inner = self.group_box(mr, tr!("CPU Usage"));
                    self.meter(inner, sn.cpu.total, &format!("{:.0} %", sn.cpu.total), th.cpu);
                    let inner = self.group_box(hr, tr!("CPU Usage History"));
                    if self.cpu_logical && sn.cpu.core_hist.len() > 1 {
                        let n = sn.cpu.core_hist.len() as i32;
                        let per_row = if n > 8 { (n + 1) / 2 } else { n };
                        let rows = (n + per_row - 1) / per_row;
                        let cw = (inner.w() - s(4) * (per_row - 1)) / per_row;
                        let ch = (inner.h() - s(4) * (rows - 1)) / rows;
                        for k in 0..n {
                            let gr = rwh(inner.left + (k % per_row) * (cw + s(4)), inner.top + (k / per_row) * (ch + s(4)), cw, ch);
                            let mut series = vec![Series { data: &sn.cpu.core_hist[k as usize], color: th.cpu, dashed: false, fill: true }];
                            if self.s.show_kernel {
                                series.push(Series { data: &sn.cpu.core_kernel_hist[k as usize], color: rgb(255, 0, 0), dashed: false, fill: false });
                            }
                            self.graph(gr, th.cpu, &series, 100.0, true);
                        }
                    } else {
                        self.graph(inner, th.cpu, &[Series { data: &sn.cpu.hist, color: th.cpu, dashed: false, fill: true }], 100.0, true);
                    }
                    self.hit(inner, Hit::PerfGraph);
                }
                1 => {
                    let inner = self.group_box(mr, tr!("Memory"));
                    let pct = sn.mem.guest.as_ref().map_or(mem_used_pct, |g| used as f32 / g.max.max(1) as f32 * 100.0);
                    let last = |v: &[f32]| v.last().copied().unwrap_or(0.0);
                    let commit_c = commit_color(th.mem);
                    let behind = match &sn.mem.guest {
                        Some(g) => {
                            let max = g.max_gb().max(0.1) / 100.0;
                            vec![(last(&g.commit) / max, commit_c), (last(&g.host) / max, HOST_COLOR)]
                        }
                        None => vec![(last(&sn.mem.commit_hist), commit_c)],
                    };
                    self.meter_over(inner, pct, &format!("{:.2} GB", used as f64 / 1073741824.0), th.mem, &behind);
                    let inner = self.group_box(hr, tr!("Physical Memory Usage History"));
                    self.memory_graph(inner);
                    self.hit(inner, Hit::PerfGraph);
                }
                2 => {
                    let inner = self.group_box(mr, tr!("Disk"));
                    self.meter(inner, disk_active, &format!("{:.0} %", disk_active), th.disk);
                    let inner = self.group_box(hr, tr!("Disk Active Time History"));
                    let cells: Vec<Cell> = disks
                        .iter()
                        .map(|&d| {
                            let dk = &sn.disks[d];
                            let name = if dk.st.letters.is_empty() { tf!("Disk {0}", dk.st.index) } else { tf!("Disk {0} ({1})", dk.st.index, dk.st.letters) };
                            Cell { label: name, value: format!("{:.0}%", dk.active), series: vec![Series { data: &dk.hist, color: th.disk, dashed: false, fill: true }], max: 100.0, color: th.disk }
                        })
                        .collect();
                    if cells.is_empty() {
                        self.graph(inner, th.disk, &[Series { data: &xh.disk_bytes, color: th.disk, dashed: false, fill: true }], disk_max, true);
                    } else {
                        self.graph_grid(inner, cells);
                    }
                }
                3 => {
                    let inner = self.group_box(mr, tr!("Network"));
                    let util = xh.net_util.last().copied().unwrap_or(0.0);
                    self.meter(inner, util, &fmt_bits(net_bps), th.net);
                    let inner = self.group_box(hr, tr!("Network Throughput History (solid: receive, dashed: send)"));
                    let cells: Vec<Cell> = nets
                        .iter()
                        .map(|&n| {
                            let nt = &sn.nets[n];
                            let mx = nice_max(nt.hist_send.iter().chain(nt.hist_recv.iter()).fold(0.0f32, |a, &b| a.max(b)).max(100_000.0));
                            Cell {
                                label: nt.st.alias.clone(),
                                value: tf!("S {0}  R {1}  ({2} max)", fmt_bits(nt.send), fmt_bits(nt.recv), fmt_bits(mx as f64)),
                                series: vec![Series { data: &nt.hist_recv, color: th.net, dashed: false, fill: true }, Series { data: &nt.hist_send, color: th.net, dashed: true, fill: false }],
                                max: mx,
                                color: th.net,
                            }
                        })
                        .collect();
                    if cells.is_empty() {
                        self.graph(inner, th.net, &[Series { data: &xh.net_bits, color: th.net, dashed: false, fill: true }], net_max, true);
                    } else {
                        self.graph_grid(inner, cells);
                    }
                }
                _ => {
                    let inner = self.group_box(mr, "GPU");
                    self.meter(inner, sn.gpu_total, &format!("{:.0} %", sn.gpu_total), th.gpu);
                    let inner = self.group_box(hr, tr!("GPU Usage History"));
                    let multi = sn.gpus.len() > 1;
                    let mut cells: Vec<Cell> = Vec::new();
                    for (gi, gp) in sn.gpus.iter().enumerate() {
                        let pre = if multi { format!("GPU {} · ", gi) } else { String::new() };
                        // the 3D engine is what games and the desktop load; fall back to the busiest engine
                        let (ename, edata, eval) = match gp.engines.iter().find(|e| e.name == "3D") {
                            Some(e) => ("3D", &e.hist, e.util),
                            None => (tr!("Utilization"), &gp.hist, gp.util),
                        };
                        cells.push(Cell { label: format!("{}{}", pre, ename), value: format!("{:.0}%", eval), series: vec![Series { data: edata, color: th.gpu, dashed: false, fill: true }], max: 100.0, color: th.gpu });
                        cells.push(Cell {
                            label: tf!("{0}Dedicated memory", pre),
                            value: format!("{:.1} / {:.1} GB", gp.dedicated_used as f64 / 1073741824.0, gp.st.dedicated as f64 / 1073741824.0),
                            series: vec![Series { data: &gp.hist_dedicated, color: th.gpu, dashed: false, fill: true }],
                            max: 100.0,
                            color: th.gpu,
                        });
                        cells.push(Cell {
                            label: tf!("{0}Shared memory", pre),
                            value: format!("{:.1} / {:.1} GB", gp.shared_used as f64 / 1073741824.0, gp.st.shared as f64 / 1073741824.0),
                            series: vec![Series { data: &gp.hist_shared, color: th.gpu, dashed: false, fill: true }],
                            max: 100.0,
                            color: th.gpu,
                        });
                    }
                    self.graph_grid_cols(inner, cells, 3);
                }
            }
        }
        self.x_hist = xh;
        // bottom group boxes
        let by = r.bottom - bottom_h;
        let bw = (r.w() - gap * 2) / 3;
        let mb = |b: u64| fmt_thousands(b / 1048576);
        let boxes: [(&str, Vec<(&str, String)>); 3] = [
            (
                tr!("Physical Memory (MB)"),
                vec![(tr!("Total"), mb(sn.mem.d.total)), (tr!("Cached"), mb(sn.mem.standby + sn.mem.modified)), (tr!("Available"), mb(sn.mem.d.avail)), (tr!("Free"), mb(sn.mem.free))],
            ),
            (
                tr!("Kernel Memory (MB)"),
                vec![(tr!("Paged"), mb(sn.mem.d.paged_pool)), (tr!("Nonpaged"), mb(sn.mem.d.nonpaged_pool)), (tr!("Compressed"), mb(sn.mem.compressed))],
            ),
            (
                tr!("System"),
                vec![
                    (tr!("Handles"), sn.handle_count.to_string()),
                    (tr!("Threads"), sn.thread_count.to_string()),
                    (tr!("Processes"), sn.procs.len().saturating_sub(1).to_string()),
                    (tr!("Up Time"), fmt_uptime_ms(sn.uptime_ms)),
                    (tr!("Commit (MB)"), format!("{} / {}", mb(sn.mem.d.commit), mb(sn.mem.d.commit_limit))),
                ],
            ),
        ];
        for (i, (title, rows)) in boxes.iter().enumerate() {
            let br = rc(r.left + i as i32 * (bw + gap), by, r.left + i as i32 * (bw + gap) + bw, if i == 1 { r.bottom - s(40) } else { r.bottom });
            let inner = self.group_box(br, title);
            let mut y = inner.top;
            for (l, v) in rows {
                self.g.text(rc(inner.left + s(4), y, inner.right, y + s(19)), l, F_UI, th.text, AL_LEFT);
                self.g.text(rc(inner.left, y, inner.right - s(4), y + s(19)), v, F_UI, th.text, AL_RIGHT);
                y += s(19);
            }
        }
        // "Resource Monitor..." button (bottom of the middle column, like Windows 7)
        let br = rc(r.left + bw + gap + s(10), r.bottom - s(32), r.left + 2 * bw + gap - s(10), r.bottom - s(4));
        self.draw_button(br, tr!("Resource Monitor..."), Some('\u{E9D9}'), Hit::Cmd(Cmd::OpenResmon), true, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::hw::{DiskStatic, NetStatic};
    #[test]
    fn virtual_nets_and_removable_disks() {
        let net = |alias: &str, desc: &str| NetStatic { alias: alias.into(), description: desc.into(), ..Default::default() };
        assert!(is_virtual_net(&net("vEthernet (Default Switch)", "Hyper-V Virtual Ethernet Adapter")));
        assert!(is_virtual_net(&net("vEthernet (WSL (Hyper-V firewall))", "Hyper-V Virtual Ethernet Adapter #2")));
        assert!(is_virtual_net(&net("Ethernet 3", "VirtualBox Host-Only Ethernet Adapter")));
        assert!(is_virtual_net(&net("VMware Network Adapter VMnet8", "VMware Virtual Ethernet Adapter for VMnet8")));
        assert!(!is_virtual_net(&net("Ethernet", "Realtek PCIe 2.5GbE Family Controller")));
        assert!(!is_virtual_net(&net("Wi-Fi", "Intel(R) Wi-Fi 6E AX211 160MHz")));
        let usb = DiskStatic { kind: "Removable (USB)".into(), ..Default::default() };
        assert!(is_removable_disk(&usb));
        assert!(!is_removable_disk(&DiskStatic { kind: "SSD (NVMe)".into(), ..Default::default() }));
        assert!(!is_removable_disk(&DiskStatic { kind: "Removable (USB)".into(), system: true, ..Default::default() }));
    }
}
