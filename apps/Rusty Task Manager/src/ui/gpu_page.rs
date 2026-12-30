//! GPU page: a gputaskman-style deep view of one adapter, drawn in Rusty Task Manager's own style.
//!
//! Layout: optional adapter list (only with 2+ GPUs) | header, capability chips, live tiles,
//! engine strip, full diagnostics grid (or slim), history charts, then the per-process table
//! with an inspector panel (memory split, engines, history, runtimes, models, local servers).
use super::app::*;
use super::gfx::*;
use super::perf::{nice_max, Series};
use super::table::*;
use crate::ffi::*;
use crate::sampler::{GpuProc, GpuSnap, ENG_CLASSES};
use crate::sys::gpu::{throttle_reasons, IntroTarget, ModelInfo, ProcIntro};
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// (title, unit) — index 0 is "all charts", the rest are single metrics.
pub const CHARTS: [(&str, &str); 10] = [
    ("All charts", ""),
    ("GPU", "%"),
    ("Clock", "MHz"),
    ("VRAM", "%"),
    ("Memory activity", "%"),
    ("Temperature", "°C"),
    ("Power", ""),
    ("Encoder", "%"),
    ("Decoder", "%"),
    ("PCIe", ""),
];

// table columns (ids == indices)
const C_NAME: usize = 0;
const C_PID: usize = 1;
const C_KIND: usize = 2;
const C_RUNTIME: usize = 3;
const C_GPU: usize = 4;
const C_VRAM: usize = 5;
const C_SHARED: usize = 6;
const C_COMMIT: usize = 7;
const C_PAGED: usize = 8;
const C_ENG0: usize = 9; // 3D, Compute, Copy, Decode, Encode = 9..=13
const C_RAM: usize = 14;
const C_CPU: usize = 15;
const C_MODEL: usize = 16;
const C_CTX: usize = 17;

pub fn gpu_columns() -> Vec<ColDef> {
    vec![
        col(C_NAME as u16, tr!("Name"), 230, false, false, false, true),
        col(C_PID as u16, "PID", 64, true, true, false, true),
        col(C_KIND as u16, tr!("Kind"), 100, false, false, false, true),
        col(C_RUNTIME as u16, tr!("Runtime"), 170, false, false, false, true),
        col(C_GPU as u16, "GPU", 62, true, true, true, true),
        col(C_VRAM as u16, "VRAM", 96, true, true, true, true),
        col(C_SHARED as u16, tr!("Shared"), 90, true, true, true, true),
        col(C_COMMIT as u16, tr!("Committed"), 96, true, true, false, false),
        col(C_PAGED as u16, tr!("Paged"), 84, true, true, false, true),
        col(9, "3D", 54, true, true, true, true),
        col(10, tr!("Compute"), 66, true, true, true, true),
        col(11, tr!("Copy"), 54, true, true, true, false),
        col(12, tr!("Decode"), 62, true, true, true, true),
        col(13, tr!("Encode"), 62, true, true, true, true),
        col(C_RAM as u16, "RAM", 90, true, true, false, false),
        col(C_CPU as u16, "CPU", 56, true, true, true, false),
        col(C_MODEL as u16, tr!("Model"), 220, false, false, false, true),
        col(C_CTX as u16, tr!("NVIDIA context"), 120, false, false, false, false),
    ]
}

fn clean(v: &[f32]) -> Vec<f32> {
    v.iter().map(|x| if x.is_finite() { *x } else { 0.0 }).collect()
}
fn has_data(v: &[f32]) -> bool {
    v.iter().any(|x| x.is_finite())
}
fn last(v: &[f32]) -> Option<f32> {
    v.last().copied().filter(|x| x.is_finite())
}
fn opt<T: std::fmt::Display>(v: Option<T>, unit: &str) -> String {
    v.map(|x| format!("{}{}", x, unit)).unwrap_or_else(|| "N/A".into())
}

/// Kind shown for a process: the introspector's classification refined by live engine use.
fn refine_kind(intro: Option<&ProcIntro>, gp: &GpuProc, name: &str) -> &'static str {
    let base = intro.map(|i| i.kind).filter(|k| !k.is_empty()).unwrap_or_else(|| if name.eq_ignore_ascii_case("dwm.exe") { tr!("Compositor") } else { "" });
    if base == "Graphics" || base.is_empty() {
        if gp.eng[0] >= 30.0 {
            return "3D / game";
        }
        if gp.eng[3] + gp.eng[4] > gp.eng[0] && gp.eng[3] + gp.eng[4] > 1.0 {
            return tr!("Video");
        }
        if gp.eng[1] > gp.eng[0] && gp.eng[1] > 1.0 {
            return tr!("Compute");
        }
    }
    base
}

fn model_label(m: &ModelInfo) -> String {
    let mut s = m.name.clone();
    if !m.params.is_empty() && !s.contains(&m.params) {
        s.push(' ');
        s.push_str(&m.params);
    }
    if !m.quant.is_empty() {
        s.push(' ');
        s.push_str(&m.quant);
    }
    // gputaskman marks anything that is not confirmed by two independent sources
    if !m.confirmed() {
        s.push_str(" ?");
    }
    s
}

fn chart_color(th: &super::theme::Theme, k: usize) -> u32 {
    match k {
        1 => th.gpu,
        2 => th.cpu,
        3 | 4 => th.mem,
        5 => rgb(232, 96, 72),
        6 => rgb(230, 170, 40),
        7 | 8 => th.disk,
        _ => th.net,
    }
}

impl App {
    // ---------------------------------------------------------------------------------------------
    // Data plumbing
    // ---------------------------------------------------------------------------------------------

    /// Called for every snapshot: per-process history and introspection targets.
    pub fn gpu_feed(&mut self) {
        let sn = self.snap.clone();
        if sn.gpus.is_empty() {
            return;
        }
        let g = &sn.gpus[self.gpu_sel.min(sn.gpus.len() - 1)];
        if self.gpu_hist_luid != g.st.luid {
            self.gpu_proc_hist.clear();
            self.gpu_hist_luid = g.st.luid;
        }
        let live: HashSet<u32> = g.procs.iter().map(|p| p.pid).collect();
        self.gpu_proc_hist.retain(|k, _| live.contains(k));
        for gp in g.procs.iter() {
            let e = self.gpu_proc_hist.entry(gp.pid).or_default();
            for (h, v) in [(&mut e.0, gp.util), (&mut e.1, (gp.vram() as f64 / 1048576.0) as f32)] {
                if h.len() >= crate::sampler::HIST {
                    h.remove(0);
                }
                h.push(v);
            }
        }
        if self.page != P_GPU {
            return;
        }
        let sel = self.tables[T_GPU].selected_row().and_then(|r| r.pids.first().copied());
        let mut mem: HashMap<u32, u64> = HashMap::new();
        for g in sn.gpus.iter() {
            for gp in g.procs.iter() {
                let active = gp.vram() > 0 || gp.util >= 0.1 || gp.nonlocal.unwrap_or(0) > 1 << 20;
                if active || self.s.gpu_all || Some(gp.pid) == sel {
                    *mem.entry(gp.pid).or_default() += gp.vram();
                }
            }
        }
        let targets: Vec<IntroTarget> = sn
            .procs
            .iter()
            .filter(|p| {
                let n = p.name.to_ascii_lowercase();
                mem.contains_key(&p.pid) || n.starts_with("ollama") || n.contains("lm studio") || n.starts_with("llama-server")
            })
            .map(|p| IntroTarget { pid: p.pid, create: p.create_time, name: p.name.clone(), path: p.st.path.clone(), cmdline: p.st.cmdline.clone(), gpu_mem: mem.get(&p.pid).copied().unwrap_or(0) })
            .collect();
        *self.ctl.intro.targets.lock().unwrap() = (targets, sel);
    }

    /// The introspector published new results.
    pub fn on_intro(&mut self) {
        self.gpu_intro = self.ctl.intro.results.lock().unwrap().clone();
        self.dirty[T_GPU] = true;
        if self.page == P_GPU {
            self.invalidate();
        }
    }

    fn intro_for(&self, pid: u32, create: u64) -> Option<&ProcIntro> {
        self.gpu_intro.get(&pid).map(|a| a.as_ref()).filter(|i| i.create == create)
    }

    pub fn build_gpu_table(&mut self) {
        let sn = self.snap.clone();
        let ncols = self.tables[T_GPU].cols.len();
        if sn.gpus.is_empty() {
            self.tables[T_GPU].set_nodes(Vec::new());
            return;
        }
        let g = &sn.gpus[self.gpu_sel.min(sn.gpus.len() - 1)];
        let q = self.search.to_lowercase();
        let procs: HashMap<u32, &crate::sampler::Proc> = sn.procs.iter().map(|p| (p.pid, p)).collect();
        let total_ram = sn.mem.all() as f64;
        let ded_total = g.st.dedicated.max(1) as f64;
        let shared_total = g.st.shared.max(1) as f64;
        let mut nodes = Vec::new();
        for gp in g.procs.iter() {
            let active = gp.vram() > 0 || gp.util >= 0.1 || gp.nonlocal.unwrap_or(0) > 1 << 20;
            if !self.s.gpu_all && !active {
                continue;
            }
            let p = procs.get(&gp.pid);
            let name = p.map(|p| p.display_name().to_string()).unwrap_or_else(|| format!("PID {}", gp.pid));
            let intro = p.and_then(|p| self.intro_for(gp.pid, p.create_time));
            let kind = refine_kind(intro, gp, p.map(|p| p.name.as_str()).unwrap_or(""));
            let model = intro.and_then(|i| i.models.first()).map(model_label).unwrap_or_default();
            if !q.is_empty() {
                let hay = format!("{} {} {} {} {}", name, p.map(|p| p.name.as_str()).unwrap_or(""), gp.pid, kind, model).to_lowercase();
                if !hay.contains(&q) {
                    continue;
                }
            }
            let mut r = Row::new(gp.pid as u64, ncols);
            r.pids = vec![gp.pid];
            r.icon = p.map(|p| p.st.icon).unwrap_or(0);
            r.set(C_NAME, name, 0.0);
            r.set(C_PID, gp.pid.to_string(), gp.pid as f64);
            r.txt(C_KIND, if kind.is_empty() { "…" } else { kind });
            r.txt(C_RUNTIME, intro.map(|i| i.runtimes.iter().take(4).copied().collect::<Vec<_>>().join(" · ")).unwrap_or_default());
            r.set(C_GPU, format!("{:.0}%", gp.util), gp.util as f64);
            r.heat[C_GPU] = gp.util / 100.0;
            // VRAM: measured (Local Usage), NVML (*), or the double-counting fallback (~)
            let (vram_txt, vram) = match (gp.local, gp.nv_mem) {
                (Some(l), _) => (fmt_mb(l), l),
                (None, Some(n)) => (format!("{} *", fmt_mb(n)), n),
                _ if gp.dedicated > 0 => (format!("{} ~", fmt_mb(gp.dedicated)), gp.dedicated),
                _ => ("n/a".into(), 0),
            };
            r.set(C_VRAM, vram_txt, vram as f64);
            r.heat[C_VRAM] = (vram as f64 / (ded_total * 0.5)).min(1.0) as f32;
            let sh = gp.nonlocal.unwrap_or(gp.shared);
            r.set(C_SHARED, if gp.nonlocal.is_some() { fmt_mb(sh) } else if sh > 0 { format!("{} ~", fmt_mb(sh)) } else { "n/a".into() }, sh as f64);
            r.heat[C_SHARED] = (sh as f64 / (shared_total * 0.25)).min(1.0) as f32;
            r.set(C_COMMIT, gp.committed.map(fmt_mb).unwrap_or_else(|| "n/a".into()), gp.committed.unwrap_or(0) as f64);
            let paged = gp.paged();
            r.set(C_PAGED, paged.map(|v| if v == 0 { "0 MB".to_string() } else { format!("{} ~", fmt_mb(v)) }).unwrap_or_else(|| "n/a".into()), paged.unwrap_or(0) as f64);
            for k in 0..5 {
                let v = gp.eng[k];
                r.set(C_ENG0 + k, if v >= 0.05 { format!("{:.0}%", v) } else { "0%".into() }, v as f64);
                r.heat[C_ENG0 + k] = v / 100.0;
            }
            if let Some(p) = p {
                r.set(C_RAM, fmt_mb(p.ws), p.ws as f64);
                r.set(C_CPU, format!("{:.1}%", p.cpu), p.cpu as f64);
                r.heat[C_CPU] = p.cpu / 100.0;
                let _ = total_ram;
            } else {
                r.style = RowStyle::Dim;
            }
            r.set(C_MODEL, model, 0.0);
            r.txt(C_CTX, gp.nv_ctx);
            if kind.starts_with("AI") {
                r.style = RowStyle::Accent;
            }
            nodes.push(Node::leaf(r));
        }
        self.tables[T_GPU].set_nodes(nodes);
    }

    // ---------------------------------------------------------------------------------------------
    // Commands / keys
    // ---------------------------------------------------------------------------------------------

    pub fn gpu_key(&mut self, vk: u32) -> bool {
        match vk {
            0x43 => {
                // C: cycle charts
                self.s.gpu_chart = (self.s.gpu_chart + 1) % CHARTS.len() as u8;
                self.s.save();
            }
            0x4D => {
                // M: full diagnostics / slim
                self.s.gpu_full = !self.s.gpu_full;
                self.s.save();
            }
            0x41 => {
                // A: active / all processes
                self.s.gpu_all = !self.s.gpu_all;
                self.s.save();
                self.dirty[T_GPU] = true;
            }
            0x53 => {
                // S: cycle sort VRAM -> GPU -> Shared -> Paged -> Name -> RAM -> CPU
                let order = [C_VRAM, C_GPU, C_SHARED, C_PAGED, C_NAME, C_RAM, C_CPU];
                let t = &mut self.tables[T_GPU];
                let cur = t.sort_col.and_then(|c| order.iter().position(|&o| o == c)).map(|i| (i + 1) % order.len()).unwrap_or(0);
                t.sort_col = Some(order[cur]);
                t.sort_desc = order[cur] != C_NAME;
                if !t.visible.contains(&order[cur]) {
                    t.visible.push(order[cur]);
                    t.visible.sort();
                }
                self.dirty[T_GPU] = true;
                self.set_status(tf!("Sorted by {0}", self.tables[T_GPU].cols[order[cur]].title));
            }
            _ => return false,
        }
        self.invalidate();
        true
    }

    pub fn gpu_cmd(&mut self, c: Cmd) {
        match c {
            Cmd::GpuCharts => {
                let r = self.hits.iter().find(|(_, h)| *h == Hit::Cmd(Cmd::GpuCharts)).map(|(r, _)| *r).unwrap_or_default();
                let items: Vec<MenuItem> = CHARTS.iter().enumerate().map(|(i, (n, _))| MenuItem::radio(500 + i as u32, n, self.s.gpu_chart as usize == i)).collect();
                let id = self.popup(&items, r.left, r.bottom);
                if (500..510).contains(&id) {
                    self.s.gpu_chart = (id - 500) as u8;
                    self.s.save();
                }
            }
            Cmd::GpuDetail => {
                self.s.gpu_full = !self.s.gpu_full;
                self.s.save();
            }
            Cmd::GpuAll => {
                self.s.gpu_all = !self.s.gpu_all;
                self.s.save();
                self.dirty[T_GPU] = true;
            }
            Cmd::GpuReport => {
                let text = self.gpu_report();
                copy_to_clipboard(self.hwnd, &text);
                self.set_status(tr!("GPU report copied to the clipboard"));
            }
            _ => {}
        }
        self.invalidate();
    }

    /// Plain-text snapshot of every adapter and its processes (like `gputaskman --once`).
    pub fn gpu_report(&self) -> String {
        use std::fmt::Write;
        let sn = &self.snap;
        let mut o = String::new();
        let procs: HashMap<u32, &crate::sampler::Proc> = sn.procs.iter().map(|p| (p.pid, p)).collect();
        let _ = writeln!(o, "Rusty Task Manager GPU report");
        for g in sn.gpus.iter() {
            let i = &g.info;
            let t = &g.tel;
            let _ = writeln!(o, "\nGPU {}: {}  [{} · {} · {}]", g.index, g.st.name, i.vendor, i.kind, if i.wddm.is_empty() { "WDDM ?" } else { &i.wddm });
            if let Some((b, d, f)) = i.pci {
                let _ = writeln!(o, "  PCI {:02X}:{:02X}.{}  device {:04X}:{:04X} rev {:02X}", b, d, f, i.vendor_id, g.st.device_id, g.st.revision);
            }
            let _ = writeln!(o, "  Driver {} ({})", g.st.driver_version, g.st.driver_date);
            if let Some(nv) = &i.nv {
                let _ = writeln!(o, "  NVML driver {}  CUDA {}  model {}  compute {}  VBIOS {}", nv.driver, nv.cuda, nv.driver_model, nv.compute_cap, nv.vbios);
            }
            let _ = writeln!(o, "  Telemetry: {}", t.source);
            let _ = writeln!(
                o,
                "  Utilization {:.0}%  Memory activity {}  Temperature {}  Power {}  Fan {}  P-state {}",
                g.util,
                opt(t.util_mem.map(|v| format!("{:.0}", v)), "%"),
                opt(t.temp.map(|v| format!("{:.0}", v)), " °C"),
                match (t.power_w, t.power_limit_w, t.power_pct) {
                    (Some(w), Some(l), _) => format!("{:.1}/{:.0} W", w, l),
                    (Some(w), None, _) => format!("{:.1} W", w),
                    (None, _, Some(p)) => format!("{:.0}%", p),
                    _ => "N/A".into(),
                },
                t.fan_pct.map(|v| format!("{:.0}%", v)).or(t.fan_rpm.map(|r| format!("{} RPM", r))).unwrap_or_else(|| "N/A".into()),
                opt(t.pstate.map(|v| format!("P{}", v)), "")
            );
            let _ = writeln!(o, "  Clocks: graphics {}  SM {}  memory {}  video {}", opt(t.clock_gfx, " MHz"), opt(t.clock_sm, " MHz"), opt(t.clock_mem, " MHz"), opt(t.clock_video, " MHz"));
            if t.pcie_gen.is_some() || t.pcie_rx.is_some() {
                let _ = writeln!(o, "  PCIe Gen{} x{}  RX {}  TX {}", opt(t.pcie_gen, ""), opt(t.pcie_width, ""), t.pcie_rx.map(fmt_rate_auto).unwrap_or_else(|| "N/A".into()), t.pcie_tx.map(fmt_rate_auto).unwrap_or_else(|| "N/A".into()));
            }
            if let Some(m) = t.throttle {
                let r = throttle_reasons(m);
                let _ = writeln!(o, "  Throttle: {}", if r.is_empty() { "none".to_string() } else { r.join(", ") });
            }
            let attributed: u64 = g.procs.iter().filter_map(|p| p.local).sum();
            let _ = writeln!(o, "  VRAM {} / {} in use, {} attributed to processes; shared {} / {}", fmt_mb(g.dedicated_used), fmt_mb(g.st.dedicated), fmt_mb(attributed), fmt_mb(g.shared_used), fmt_mb(g.st.shared));
            let eng: Vec<String> = g.engines.iter().map(|e| format!("{} {:.0}%", e.name, e.util)).collect();
            let _ = writeln!(o, "  Engines: {}", eng.join(", "));
            let _ = writeln!(o, "  {:>7}  {:<28} {:<11} {:>11} {:>11} {:>10} {:>5} {:>5} {:>5} {:>5} {:>5}  {:<28} {}", "PID", "Name", "Kind", "VRAM", "Shared", "Paged", "GPU", "3D", "Comp", "Dec", "Enc", "Runtime", "Model");
            let mut list: Vec<&GpuProc> = g.procs.iter().filter(|p| p.vram() > 0 || p.util >= 0.1).collect();
            list.sort_by(|a, b| b.vram().cmp(&a.vram()));
            for gp in list {
                let p = procs.get(&gp.pid);
                let name = p.map(|p| p.name.as_str()).unwrap_or("?");
                let intro = p.and_then(|p| self.intro_for(gp.pid, p.create_time));
                let kind = refine_kind(intro, gp, name);
                let _ = writeln!(
                    o,
                    "  {:>7}  {:<28} {:<11} {:>11} {:>11} {:>10} {:>4.0}% {:>4.0}% {:>4.0}% {:>4.0}% {:>4.0}%  {:<28} {}",
                    gp.pid,
                    name.chars().take(28).collect::<String>(),
                    kind,
                    gp.local.map(fmt_mb).unwrap_or_else(|| "n/a".into()),
                    gp.nonlocal.map(fmt_mb).unwrap_or_else(|| "n/a".into()),
                    gp.paged().map(fmt_mb).unwrap_or_else(|| "n/a".into()),
                    gp.util,
                    gp.eng[0],
                    gp.eng[1],
                    gp.eng[3],
                    gp.eng[4],
                    intro.map(|i| i.runtimes.join(",")).unwrap_or_default().chars().take(28).collect::<String>(),
                    intro.and_then(|i| i.models.first()).map(model_label).unwrap_or_default()
                );
            }
        }
        o
    }

    // ---------------------------------------------------------------------------------------------
    // Drawing
    // ---------------------------------------------------------------------------------------------

    pub fn draw_gpu(&mut self, body: Rect) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let sn = self.snap.clone();
        if sn.gpus.is_empty() {
            let msg = if self.s.collect_gpu { tr!("No GPU adapters reported yet.") } else { tr!("GPU statistics are turned off (Settings → Data collection → GPU statistics).") };
            self.g.text(body, msg, F_UI, th.text2, AL_CENTER);
            return;
        }
        let gi = self.gpu_sel.min(sn.gpus.len() - 1);
        let mut area = body;
        // ---- adapter list, only with more than one GPU ----
        if sn.gpus.len() > 1 {
            let list = rc(body.left, body.top, body.left + s(230), body.bottom);
            self.draw_gpu_list(list, &sn.gpus, gi);
            area.left = list.right;
        }
        let g = &sn.gpus[gi];
        let r = rc(area.left + s(16), body.top + s(10), body.right - s(16), body.bottom - s(8));
        let mut y = r.top;
        // ---- header: "GPU 0" | two rows of capability chips | adapter name, all on one line ----
        let head_h = s(40);
        let title = format!("GPU {}", g.index);
        let title_w = self.g.text_width(&title, F_BIG);
        self.g.text(rc(r.left, y, r.left + title_w + s(4), y + head_h), &title, F_BIG, th.text, AL_LEFT);
        let name_w = self.g.text_width(&g.st.name, F_SECTION).min(r.w() / 3);
        self.g.text(rc(r.right - name_w, y, r.right, y + head_h), &g.st.name, F_SECTION, th.text, AL_RIGHT);
        let info = g.info.clone();
        let tel = g.tel.clone();
        let mut chips: Vec<(String, u32)> = vec![(info.vendor.to_string(), th.accent), (info.kind.to_string(), th.text2)];
        if !info.wddm.is_empty() {
            chips.push((info.wddm.clone(), th.text2));
        }
        if let Some(nv) = &info.nv {
            if !nv.driver_model.is_empty() {
                chips.push((tf!("{0} driver model", nv.driver_model), th.text2));
            }
            if !nv.cuda.is_empty() {
                chips.push((format!("CUDA {}", nv.cuda), th.gpu));
            }
            if !nv.compute_cap.is_empty() {
                chips.push((format!("SM {}", nv.compute_cap), th.text2));
            }
        }
        if let Some((sup, on)) = info.hags {
            if sup {
                chips.push((tf!("HW scheduling {0}", if on { tr!("on") } else { tr!("off") }), th.text2));
            }
        }
        if !info.arch.is_empty() {
            chips.push((info.arch.clone(), th.text2));
        }
        if let Some(m) = tel.throttle {
            let reasons = throttle_reasons(m);
            if !reasons.is_empty() {
                chips.push((tf!("Throttled: {0}", reasons.join(", ")), th.warn));
            }
        }
        chips.push((tf!("Telemetry: {0}", tel.source), th.text3));
        let chip_l = r.left + title_w + s(16);
        let chip_r = r.right - name_w - s(16);
        y = self.gpu_chip_rows(chip_l, y, chip_r, head_h, &chips).max(y + head_h) + s(8);

        // ---- live tiles ----
        let tile_h = s(66);
        let tiles = self.gpu_tiles(g);
        let n = tiles.len() as i32;
        let gap = s(8);
        let tw = (r.w() - gap * (n - 1)) / n;
        for (i, (label, value, sub, frac, color)) in tiles.iter().enumerate() {
            let tr = rwh(r.left + i as i32 * (tw + gap), y, tw, tile_h);
            self.gpu_tile(tr, label, value, sub, *frac, *color);
        }
        y += tile_h + s(8);

        // ---- engine strip ----
        y = self.gpu_engine_strip(r.left, y, r.right, g) + s(6);

        // ---- full diagnostics grid ----
        if self.s.gpu_full {
            y = self.gpu_info_grid(rc(r.left, y, r.right, r.bottom), g) + s(6);
        }

        // ---- charts ----
        let remaining = r.bottom - y;
        let ch = ((remaining as f32 * 0.42) as i32).clamp(s(110), s(330)).min(remaining - s(150)).max(s(80));
        self.gpu_charts(rc(r.left, y, r.right, y + ch), g);
        y += ch + s(8);

        // ---- summary + table + inspector ----
        let attributed: u64 = g.procs.iter().filter_map(|p| p.local).sum();
        let pct = if g.dedicated_used > 0 { attributed as f64 / g.dedicated_used as f64 * 100.0 } else { 0.0 };
        let active = g.procs.iter().filter(|p| p.vram() > 0 || p.util >= 0.1).count();
        let summary = tf!("{0} processes with a GPU context, {1} active  ·  {2} of {3} VRAM in use attributed to processes ({4}%)  ·  * NVML  ~ estimate / fallback counter", g.procs.len(), active, fmt_mb(attributed), fmt_mb(g.dedicated_used), format!("{:.0}", pct.min(999.0)));
        self.g.text(rc(r.left, y, r.right, y + s(20)), &summary, F_SMALL, th.text2, AL_LEFT);
        y += s(22);
        let bottom = rc(r.left, y, r.right, r.bottom);
        if bottom.h() < s(60) {
            return;
        }
        let insp_w = if bottom.w() > s(960) { s(370) } else { 0 };
        let tr = rc(bottom.left, bottom.top, bottom.right - insp_w - if insp_w > 0 { s(10) } else { 0 }, bottom.bottom);
        self.draw_one_table(T_GPU, tr);
        if insp_w > 0 {
            let ir = rc(bottom.right - insp_w, bottom.top, bottom.right, bottom.bottom);
            self.draw_gpu_inspector(ir, g);
        }
    }

    fn draw_gpu_list(&mut self, list: Rect, gpus: &[GpuSnap], sel: usize) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        self.hit(list, Hit::GpuList);
        let item_h = s(70);
        let total = item_h * gpus.len() as i32 + s(16);
        self.gpu_list_scroll = self.gpu_list_scroll.clamp(0, (total - list.h()).max(0));
        let n0 = self.g.clip(list);
        let mut y = list.top + s(8) - self.gpu_list_scroll;
        for (i, g) in gpus.iter().enumerate() {
            let ir = rc(list.left + s(6), y, list.right - s(6), y + item_h - s(4));
            let selected = i == sel;
            if selected || self.hover == Hit::GpuItem(i) {
                self.g.round_rect(ir, s(4), if selected { th.selected } else { th.hover }, None);
            }
            let gr = rc(ir.left + s(8), ir.top + s(8), ir.left + s(72), ir.bottom - s(8));
            self.graph(gr, th.gpu, &[Series { data: &g.hist, color: th.gpu, dashed: false, fill: true }], 100.0, false);
            let tx = gr.right + s(10);
            self.g.text(rc(tx, ir.top + s(5), ir.right - s(4), ir.top + s(25)), &format!("GPU {}", g.index), F_SECTION, th.text, AL_LEFT);
            self.g.text(rc(tx, ir.top + s(24), ir.right - s(4), ir.top + s(40)), &g.st.name, F_SMALL, th.text2, AL_LEFT);
            let mut sub = format!("{:.0}%  ·  {:.1}/{:.1} GB", g.util, g.dedicated_used as f64 / 1073741824.0, g.st.dedicated as f64 / 1073741824.0);
            if let Some(t) = g.tel.temp {
                sub.push_str(&format!("  ·  {:.0} °C", t));
            }
            self.g.text(rc(tx, ir.top + s(40), ir.right - s(4), ir.top + s(56)), &sub, F_SMALL, th.text2, AL_LEFT);
            self.hit(ir, Hit::GpuItem(i));
            y += item_h;
        }
        self.g.unclip(n0);
        self.g.vline(list.right - 1, list.top + s(8), list.bottom - s(8), th.grid);
    }

    /// Chips laid out in two balanced rows whose combined height is `height` (the header line).
    /// Falls back to more rows when the space is too narrow; returns the y below the last row.
    fn gpu_chip_rows(&mut self, left: i32, top: i32, right: i32, height: i32, chips: &[(String, u32)]) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let gap = s(4);
        let h = (height - gap) / 2;
        let avail = (right - left).max(s(60));
        let items: Vec<(&str, u32, i32)> = chips.iter().filter(|c| !c.0.is_empty()).map(|(t, c)| (t.as_str(), *c, (self.g.text_width(t, F_SMALL) + s(14)).min(avail))).collect();
        let total: i32 = items.iter().map(|i| i.2 + s(5)).sum();
        // first row takes chips until about half of the total width, so both rows look even
        let mut rows: Vec<Vec<usize>> = vec![Vec::new()];
        let mut w = 0;
        for (k, it) in items.iter().enumerate() {
            let wi = it.2 + s(5);
            let row_full = w + it.2 > avail || (rows.len() == 1 && w > 0 && w + wi / 2 > (total + 1) / 2 && total <= avail * 2);
            if row_full && !rows.last().unwrap().is_empty() {
                rows.push(Vec::new());
                w = 0;
            }
            rows.last_mut().unwrap().push(k);
            w += wi;
        }
        let mut y = top;
        for row in &rows {
            let mut x = left;
            for &k in row {
                let (text, color, cw) = items[k];
                let cr = rwh(x, y, cw, h);
                let bg = blend(th.content, color, if th.dark { 0.18 } else { 0.12 });
                if th.classic {
                    self.g.fill(cr, bg);
                    self.g.frame(cr, blend(th.content, color, 0.5));
                } else {
                    self.g.round_rect(cr, h / 2, bg, None);
                }
                let fg = if color == th.text3 || color == th.text2 { th.text2 } else { blend(color, th.text, 0.35) };
                self.g.text(cr, text, F_SMALL, fg, AL_CENTER);
                x += cw + s(5);
            }
            y += h + gap;
        }
        y - gap
    }

    /// Rounded "chips" that wrap; returns the y below the last line.
    pub fn gpu_chips(&mut self, left: i32, top: i32, right: i32, chips: &[(String, u32)]) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let h = s(22);
        let (mut x, mut y) = (left, top);
        for (text, color) in chips {
            if text.is_empty() {
                continue;
            }
            let w = self.g.text_width(text, F_SMALL) + s(16);
            if x + w > right && x > left {
                x = left;
                y += h + s(4);
            }
            let cr = rwh(x, y, w.min(right - left), h);
            let bg = blend(th.content, *color, if th.dark { 0.18 } else { 0.12 });
            if th.classic {
                self.g.fill(cr, bg);
                self.g.frame(cr, blend(th.content, *color, 0.5));
            } else {
                self.g.round_rect(cr, h / 2, bg, None);
            }
            let fg = if *color == th.text3 || *color == th.text2 { th.text2 } else { blend(*color, th.text, 0.35) };
            self.g.text(cr, text, F_SMALL, fg, AL_CENTER);
            x += w + s(6);
        }
        y + h
    }

    fn gpu_tiles(&self, g: &GpuSnap) -> Vec<(String, String, String, Option<f32>, u32)> {
        let th = &self.th;
        let t = &g.tel;
        let mut v = Vec::new();
        v.push((tr!("Utilization").to_string(), format!("{:.0}%", g.util), g.engines.iter().max_by(|a, b| a.util.total_cmp(&b.util)).map(|e| tf!("busiest: {0}", e.name)).unwrap_or_default(), Some(g.util / 100.0), th.gpu));
        let ded = g.st.dedicated.max(1);
        v.push((
            tr!("Dedicated memory").to_string(),
            format!("{:.1} / {:.1} GB", g.dedicated_used as f64 / 1073741824.0, g.st.dedicated as f64 / 1073741824.0),
            t.mem_reserved.map(|r| tf!("{0} reserved by driver", fmt_mb(r))).unwrap_or_else(|| tf!("{0}% used", format!("{:.0}", g.dedicated_used as f64 / ded as f64 * 100.0))),
            Some(g.dedicated_used as f32 / ded as f32),
            th.mem,
        ));
        v.push((
            tr!("Shared memory").to_string(),
            format!("{:.1} / {:.1} GB", g.shared_used as f64 / 1073741824.0, g.st.shared as f64 / 1073741824.0),
            tr!("system RAM usable by the GPU").to_string(),
            Some(g.shared_used as f32 / g.st.shared.max(1) as f32),
            th.mem,
        ));
        let tmax = g.info.nv.as_ref().and_then(|n| n.temp_slowdown).or(g.info.temp_max).unwrap_or(100.0);
        v.push((
            tr!("Temperature").to_string(),
            t.temp.map(|x| format!("{:.0} °C", x)).unwrap_or_else(|| "N/A".into()),
            if t.temp.is_some() { tf!("slowdown at {0} °C", format!("{:.0}", tmax)) } else { tr!("not reported by driver").into() },
            t.temp.map(|x| x / tmax),
            rgb(232, 96, 72),
        ));
        let (pv, ps, pf) = match (t.power_w, t.power_limit_w, t.power_pct) {
            (Some(w), Some(l), _) => (format!("{:.0} W", w), tf!("limit {0} W", format!("{:.0}", l)), Some(w / l.max(1.0))),
            (Some(w), None, _) => (format!("{:.0} W", w), String::new(), None),
            (None, _, Some(p)) => (format!("{:.0}%", p), tr!("of rated power").into(), Some(p / 100.0)),
            _ => ("N/A".into(), tr!("not reported by driver").into(), None),
        };
        v.push((tr!("Power").to_string(), pv, ps, pf, rgb(230, 170, 40)));
        let clk = t.clock_sm.or(t.clock_gfx);
        let cmax = g.info.nv.as_ref().and_then(|n| n.sm_clock_max);
        v.push((
            tr!("Clock").to_string(),
            clk.map(|c| format!("{} MHz", c)).unwrap_or_else(|| "N/A".into()),
            match (t.clock_mem, t.pstate) {
                (Some(m), Some(p)) => tf!("mem {0} MHz · P{1}", m, p),
                (Some(m), None) => tf!("mem {0} MHz", m),
                (None, Some(p)) => format!("P{}", p),
                _ => String::new(),
            },
            clk.zip(cmax).map(|(c, m)| c as f32 / m.max(1) as f32),
            th.cpu,
        ));
        v
    }

    pub fn gpu_tile(&mut self, r: Rect, label: &str, value: &str, sub: &str, frac: Option<f32>, color: u32) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        if th.classic {
            self.g.fill(r, th.content);
            self.g.frame(r, th.content_border);
        } else {
            self.g.round_rect(r, s(6), blend(th.content, th.text, 0.035), Some(th.content_border));
        }
        let inner = r.inset(s(10), s(6));
        self.g.text(rc(inner.left, inner.top, inner.right, inner.top + s(16)), label, F_SMALL, th.text2, AL_LEFT);
        self.g.text(rc(inner.left, inner.top + s(14), inner.right, inner.top + s(40)), value, F_STAT, th.text, AL_LEFT);
        self.g.text(rc(inner.left, inner.bottom - s(16), inner.right, inner.bottom - s(4)), sub, F_SMALL, th.text3, AL_LEFT);
        if let Some(f) = frac {
            let bar = rc(r.left + s(1), r.bottom - s(4), r.right - s(1), r.bottom - s(1));
            let w = (bar.w() as f32 * f.clamp(0.0, 1.0)) as i32;
            let (_, _, line, _) = th.graph_colors(color);
            self.g.fill(rc(bar.left, bar.top, bar.left + w, bar.bottom), line);
        }
    }

    fn gpu_engine_strip(&mut self, left: i32, top: i32, right: i32, g: &GpuSnap) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let h = s(20);
        self.g.text(rc(left, top, left + s(70), top + h), tr!("Engines"), F_UI_SEMI, th.text2, AL_LEFT);
        let (mut x, mut y) = (left + s(70), top);
        let (_, _, line, _) = th.graph_colors(th.gpu);
        // node clocks by engine name (D3DKMT), when the driver reports them
        let clocks: HashMap<String, f32> = g
            .info
            .nodes
            .iter()
            .filter_map(|n| g.tel.node_clocks.iter().find(|c| c.0 == n.ordinal).map(|c| (n.name.clone(), c.1)))
            .collect();
        for e in g.engines.iter() {
            let label = match clocks.get(&e.name) {
                Some(c) if *c > 0.0 => format!("{} {:.0}% · {:.0} MHz", e.name, e.util, c),
                _ => format!("{} {:.0}%", e.name, e.util),
            };
            let w = self.g.text_width(&label, F_SMALL) + s(58);
            if x + w > right && x > left + s(70) {
                x = left + s(70);
                y += h + s(2);
            }
            let bar = rc(x, y + h / 2 - s(3), x + s(40), y + h / 2 + s(3));
            self.g.round_rect(bar, s(3), blend(th.content, line, 0.2), None);
            let fw = (bar.w() as f32 * (e.util / 100.0).clamp(0.0, 1.0)) as i32;
            if fw > 0 {
                self.g.round_rect(rc(bar.left, bar.top, bar.left + fw.max(s(3)), bar.bottom), s(3), line, None);
            }
            self.g.text(rc(bar.right + s(6), y, x + w, y + h), &label, F_SMALL, th.text, AL_LEFT);
            x += w + s(8);
        }
        y + h
    }

    fn gpu_info_grid(&mut self, r: Rect, g: &GpuSnap) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let i = &g.info;
        let t = &g.tel;
        let nv = i.nv.clone().unwrap_or_default();
        let has_nv = i.nv.is_some();
        let mut adapter: Vec<(&str, String)> = vec![(tr!("Vendor"), format!("{} ({:04X})", i.vendor, g.st.vendor_id)), (tr!("Device"), tf!("{0} rev {1} · subsys {2}", format!("{:04X}", g.st.device_id), format!("{:02X}", g.st.revision), format!("{:08X}", g.st.subsys_id)))];
        if let Some((b, d, f)) = i.pci {
            adapter.push((tr!("PCI location"), tf!("bus {0}, device {1}, function {2}", b, d, f)));
        }
        adapter.push((tr!("Type"), i.kind.to_string()));
        if !i.wddm.is_empty() {
            adapter.push((tr!("Display driver"), i.wddm.clone()));
        }
        if let Some((sup, on)) = i.hags {
            adapter.push((tr!("HW scheduling"), if !sup { tr!("not supported").into() } else if on { "enabled".into() } else { tr!("supported, off").into() }));
        }
        let bios = if !nv.vbios.is_empty() { nv.vbios.clone() } else { i.bios.clone() };
        if !bios.is_empty() {
            adapter.push(("BIOS", bios));
        }
        let mut driver: Vec<(&str, String)> = vec![(tr!("Driver version"), g.st.driver_version.clone()), (tr!("Driver date"), g.st.driver_date.clone())];
        if has_nv {
            driver.push((tr!("NVIDIA driver"), nv.driver.clone()));
            driver.push((tr!("CUDA driver"), nv.cuda.clone()));
            driver.push((tr!("Driver model"), nv.driver_model.to_string()));
            driver.push((tr!("Compute capability"), nv.compute_cap.clone()));
        }
        driver.push((tr!("Engines (nodes)"), if i.nodes.is_empty() { g.engines.len().to_string() } else { i.nodes.len().to_string() }));
        driver.push((tr!("Telemetry"), t.source.clone()));
        let mut memory: Vec<(&str, String)> = vec![(tr!("Dedicated"), fmt_mb(g.st.dedicated)), (tr!("Shared"), fmt_mb(g.st.shared))];
        if i.seg_dedicated_sys > 0 {
            memory.push((tr!("Dedicated system"), fmt_mb(i.seg_dedicated_sys)));
        }
        if let (Some(tot), Some(used)) = (t.mem_total, t.mem_used) {
            memory.push((tr!("NVML used / total"), format!("{} / {}", fmt_mb(used), fmt_mb(tot))));
        }
        if let Some(rsv) = t.mem_reserved {
            memory.push((tr!("Driver reserved"), fmt_mb(rsv)));
        }
        if let Some(bw) = nv.bus_width {
            memory.push((tr!("Memory bus"), format!("{}-bit", bw)));
        }
        if let Some(c) = nv.cores {
            memory.push((tr!("CUDA cores"), fmt_thousands(c as u64)));
        }
        if let Some(bw) = t.mem_bw {
            memory.push((tr!("Memory traffic"), fmt_rate_auto(bw)));
        }
        if let Some(a) = t.util_mem {
            memory.push((tr!("Memory activity"), format!("{:.0}%", a)));
        }
        let mut limits: Vec<(&str, String)> = Vec::new();
        if t.pcie_gen.is_some() || t.pcie_width.is_some() {
            let max = match (nv.pcie_gen_max, nv.pcie_width_max) {
                (Some(gm), Some(wm)) => tf!(" (max Gen{0} x{1})", gm, wm),
                _ => String::new(),
            };
            limits.push((tr!("PCIe link"), tf!("Gen{0} x{1}{2}", opt(t.pcie_gen, ""), opt(t.pcie_width, ""), max)));
        }
        if t.pcie_rx.is_some() {
            limits.push((tr!("PCIe RX / TX"), format!("{} / {}", t.pcie_rx.map(fmt_rate_auto).unwrap_or_default(), t.pcie_tx.map(fmt_rate_auto).unwrap_or_default())));
        }
        if let Some(l) = t.power_limit_w {
            limits.push((tr!("Power limit"), match nv.power_default_w {
                Some(d) if (d - l).abs() > 1.0 => tf!("{0} W (default {1} W)", format!("{:.0}", l), format!("{:.0}", d)),
                _ => format!("{:.0} W", l),
            }));
        }
        if let Some(e) = t.energy_j {
            limits.push((tr!("Energy (this session)"), format!("{:.2} Wh", e / 3600.0)));
        }
        match (nv.temp_slowdown, nv.temp_shutdown, i.temp_max) {
            (Some(a), Some(b), _) => limits.push((tr!("Temp slowdown / shutdown"), format!("{:.0} / {:.0} °C", a, b))),
            (_, _, Some(m)) => limits.push((tr!("Max temperature"), format!("{:.0} °C", m))),
            _ => {}
        }
        if t.fan_pct.is_some() || t.fan_rpm.is_some() {
            limits.push((tr!("Fan"), match (t.fan_pct, t.fan_rpm) {
                (Some(p), Some(rpm)) => format!("{:.0}% · {} RPM", p, rpm),
                (Some(p), None) => format!("{:.0}%", p),
                (None, Some(rpm)) => format!("{} RPM", rpm),
                _ => String::new(),
            }));
        }
        if let Some(c) = t.clock_video {
            limits.push((tr!("Video clock"), format!("{} MHz", c)));
        }
        if let (Some(n), Some(f)) = (t.enc_sessions, t.enc_fps) {
            limits.push((tr!("Encoder sessions"), tf!("{0} · {1} fps", n, f)));
        }
        if let Some(m) = t.throttle {
            let rs = throttle_reasons(m);
            limits.push((tr!("Throttle reasons"), if rs.is_empty() { "none".into() } else { rs.join(", ") }));
        }
        let cols: [(&str, Vec<(&str, String)>); 4] = [(tr!("Adapter"), adapter), (tr!("Driver"), driver), (tr!("Memory"), memory), ("Link & limits", limits)];
        let line = s(17);
        let max_rows = cols.iter().map(|c| c.1.len()).max().unwrap_or(0).min(9) as i32;
        let h = s(20) + max_rows * line;
        let gap = s(14);
        let cw = (r.w() - gap * 3) / 4;
        for (k, (title, rows)) in cols.iter().enumerate() {
            let x = r.left + k as i32 * (cw + gap);
            self.g.text(rc(x, r.top, x + cw, r.top + s(18)), title, F_UI_SEMI, th.text, AL_LEFT);
            self.g.hline(x, x + cw, r.top + s(18), th.grid);
            let lw = (cw * 45 / 100).min(s(150));
            for (j, (l, v)) in rows.iter().take(max_rows as usize).enumerate() {
                let yy = r.top + s(20) + j as i32 * line;
                self.g.text(rc(x, yy, x + lw, yy + line), l, F_SMALL, th.text2, AL_LEFT);
                self.g.text(rc(x + lw, yy, x + cw, yy + line), if v.is_empty() { "N/A" } else { v }, F_SMALL, th.text, AL_LEFT);
            }
        }
        r.top + h
    }

    /// (index, title, data, data2, max, current value text)
    fn gpu_chart_specs(&self, g: &GpuSnap) -> Vec<(usize, String, Vec<f32>, Option<Vec<f32>>, f32, String)> {
        let t = &g.tel;
        let h = &g.tel_hist;
        let mut v = Vec::new();
        v.push((1, "GPU".to_string(), g.hist.clone(), None, 100.0, format!("{:.0}%", g.util)));
        if has_data(&h.clock) {
            let mx = g.info.nv.as_ref().and_then(|n| n.sm_clock_max).map(|m| m as f32).unwrap_or_else(|| nice_max(clean(&h.clock).iter().fold(0.0f32, |a, &b| a.max(b)).max(500.0)));
            v.push((2, tr!("Clock").to_string(), clean(&h.clock), None, mx, last(&h.clock).map(|c| format!("{:.0} MHz", c)).unwrap_or_default()));
        } else {
            v.push((2, tr!("Clock").to_string(), Vec::new(), None, 100.0, "N/A".into()));
        }
        v.push((3, "VRAM".to_string(), g.hist_dedicated.clone(), Some(g.hist_shared.clone()), 100.0, format!("{:.1} GB", g.dedicated_used as f64 / 1073741824.0)));
        v.push((4, tr!("Memory activity").to_string(), clean(&h.mem_act), None, 100.0, last(&h.mem_act).map(|x| format!("{:.0}%", x)).unwrap_or_else(|| "N/A".into())));
        let tmax = g.info.nv.as_ref().and_then(|n| n.temp_shutdown).or(g.info.temp_max).unwrap_or(110.0).max(60.0);
        v.push((5, tr!("Temperature").to_string(), clean(&h.temp), None, tmax, last(&h.temp).map(|x| format!("{:.0} °C", x)).unwrap_or_else(|| "N/A".into())));
        let (pmax, pu) = match (t.power_w, t.power_limit_w) {
            (Some(_), Some(l)) => (l.max(1.0), " W"),
            (Some(_), None) => (nice_max(clean(&h.power).iter().fold(0.0f32, |a, &b| a.max(b)).max(50.0)), " W"),
            _ => (100.0, "%"),
        };
        v.push((6, tr!("Power").to_string(), clean(&h.power), None, pmax, last(&h.power).map(|x| format!("{:.0}{}", x, pu)).unwrap_or_else(|| "N/A".into())));
        v.push((7, tr!("Encoder").to_string(), clean(&h.enc), None, 100.0, last(&h.enc).map(|x| format!("{:.0}%", x)).unwrap_or_else(|| "N/A".into())));
        v.push((8, tr!("Decoder").to_string(), clean(&h.dec), None, 100.0, last(&h.dec).map(|x| format!("{:.0}%", x)).unwrap_or_else(|| "N/A".into())));
        let pc = clean(&h.pcie_rx).iter().chain(clean(&h.pcie_tx).iter()).fold(0.0f32, |a, &b| a.max(b));
        v.push((
            9,
            "PCIe".to_string(),
            clean(&h.pcie_rx),
            Some(clean(&h.pcie_tx)),
            nice_max(pc.max(1_048_576.0)),
            match (t.pcie_rx, t.pcie_tx) {
                (Some(r), Some(x)) => tf!("RX {0}  TX {1}", fmt_rate_auto(r), fmt_rate_auto(x)),
                _ => "N/A".into(),
            },
        ));
        // remember which metrics have any data at all
        let present = |k: usize| match k {
            2 => has_data(&h.clock),
            4 => has_data(&h.mem_act),
            5 => has_data(&h.temp),
            6 => has_data(&h.power),
            7 => has_data(&h.enc),
            8 => has_data(&h.dec),
            9 => has_data(&h.pcie_rx),
            _ => true,
        };
        v.into_iter().map(|mut c| {
            if !present(c.0) {
                c.5 = "N/A".into();
            }
            c
        }).collect()
    }

    fn gpu_charts(&mut self, r: Rect, g: &GpuSnap) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let specs = self.gpu_chart_specs(g);
        let sel = self.s.gpu_chart as usize;
        let shown: Vec<_> = if sel == 0 {
            // all charts: those with data first, at most 8 (gputaskman's default set)
            let mut v: Vec<_> = specs.iter().filter(|c| c.5 != "N/A").cloned().collect();
            v.truncate(8);
            v
        } else {
            specs.iter().filter(|c| c.0 == sel).cloned().collect()
        };
        if shown.is_empty() {
            return;
        }
        let n = shown.len() as i32;
        let (cols, rows) = if n == 1 { (1, 1) } else if n <= 4 { (n, 1) } else { ((n + 1) / 2, 2) };
        let gap = s(10);
        let cw = (r.w() - gap * (cols - 1)) / cols;
        let chh = (r.h() - gap * (rows - 1)) / rows;
        for (i, (k, title, data, data2, max, value)) in shown.iter().enumerate() {
            let cx = r.left + (i as i32 % cols) * (cw + gap);
            let cy = r.top + (i as i32 / cols) * (chh + gap);
            let cr = rwh(cx, cy, cw, chh);
            let color = chart_color(&th, *k);
            let title_txt = if sel == *k { tf!("{0}  (click to show all)", title) } else { title.clone() };
            self.g.text(rc(cr.left, cr.top, cr.right, cr.top + s(18)), &title_txt, F_UI, th.text, AL_LEFT);
            self.g.text(rc(cr.left, cr.top, cr.right, cr.top + s(18)), value, F_UI_SEMI, th.text, AL_RIGHT);
            let gr = rc(cr.left, cr.top + s(20), cr.right, cr.bottom);
            let mut series = vec![Series { data, color, dashed: false, fill: true }];
            if let Some(d2) = data2 {
                series.push(Series { data: d2, color, dashed: true, fill: false });
            }
            self.graph(gr, color, &series, *max, true);
            if value == "N/A" {
                self.g.text(gr, tr!("Not reported by this adapter's driver"), F_SMALL, th.text3, AL_CENTER);
            }
            self.hit(cr, Hit::GpuChart(*k as u8));
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Inspector
    // ---------------------------------------------------------------------------------------------

    fn draw_gpu_inspector(&mut self, r: Rect, g: &GpuSnap) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        if th.classic {
            self.g.fill(r, th.content);
            self.g.frame(r, th.content_border);
        } else {
            self.g.round_rect(r, s(6), blend(th.content, th.text, 0.025), Some(th.content_border));
        }
        self.hit(r, Hit::GpuInspector);
        let pid = self.tables[T_GPU].selected_row().and_then(|row| row.pids.first().copied());
        let Some(pid) = pid else {
            self.g.text(r.inset(s(16), s(16)), tr!("Select a process to inspect its GPU memory, engines, runtimes and the models it holds."), F_UI, th.text2, DT_WORDBREAK | DT_NOPREFIX | DT_CENTER | DT_VCENTER);
            self.gpu_insp_h = 0;
            return;
        };
        let sn = self.snap.clone();
        let Some(gp) = g.procs.iter().find(|p| p.pid == pid).cloned() else {
            self.g.text(r, tr!("Process no longer uses this GPU."), F_UI, th.text2, AL_CENTER);
            return;
        };
        let p = sn.procs.iter().find(|p| p.pid == pid).cloned();
        let intro = p.as_ref().and_then(|p| self.intro_for(pid, p.create_time)).cloned();
        let inner = r.inset(s(14), s(10));
        let n0 = self.g.clip(r.inset(1, 1));
        let x = inner.left;
        let w = inner.w();
        let mut y = inner.top - self.gpu_insp_scroll;
        let y0 = y;

        // ---- identity ----
        if let Some(p) = &p {
            if p.st.icon != 0 {
                self.g.draw_icon(p.st.icon, x, y + s(3), s(20));
            }
        }
        let name = p.as_ref().map(|p| p.display_name().to_string()).unwrap_or_else(|| format!("PID {}", pid));
        self.g.text(rc(x + s(28), y, x + w, y + s(26)), &name, F_TITLE, th.text, AL_LEFT);
        y += s(26);
        let exe = p.as_ref().map(|p| format!("{}  ·  PID {}", p.name, pid)).unwrap_or_default();
        self.g.text(rc(x, y, x + w, y + s(16)), &exe, F_SMALL, th.text2, AL_LEFT);
        y += s(20);
        let kind = refine_kind(intro.as_ref(), &gp, p.as_ref().map(|p| p.name.as_str()).unwrap_or(""));
        let mut chips: Vec<(String, u32)> = Vec::new();
        if !kind.is_empty() {
            chips.push((kind.to_string(), if kind.starts_with("AI") { th.accent } else { th.gpu }));
        }
        if !gp.nv_ctx.is_empty() {
            chips.push((tf!("NVIDIA {0} context", gp.nv_ctx), th.gpu));
        }
        if let Some(i) = &intro {
            for rt in i.runtimes.iter() {
                chips.push((rt.to_string(), th.text2));
            }
        } else {
            chips.push((tr!("Inspecting…").into(), th.text3));
        }
        y = self.gpu_chips(x, y, x + w, &chips) + s(8);
        if let Some(p) = &p {
            if !p.st.path.is_empty() {
                self.g.text(rc(x, y, x + w, y + s(16)), &p.st.path, F_SMALL, th.text3, AL_LEFT | DT_PATH_ELLIPSIS);
                y += s(18);
            }
        }

        // ---- memory ----
        y = self.insp_section(x, y, w, tr!("GPU memory"));
        let ded = g.st.dedicated.max(1) as f32;
        let shr = g.st.shared.max(1) as f32;
        let mem_rows: Vec<(&str, Option<u64>, f32, u32)> = vec![
            (tr!("VRAM (local)"), gp.local.or(gp.nv_mem), ded, th.mem),
            (tr!("Shared (system)"), gp.nonlocal, shr, th.mem),
            (tr!("Committed"), gp.committed, ded + shr, th.text2),
            (tr!("Paged out (est.)"), gp.paged(), ded, th.warn),
        ];
        for (label, v, total, color) in mem_rows {
            y = self.insp_bar(x, y, w, label, v.map(fmt_mb).unwrap_or_else(|| "n/a".into()), v.map(|b| b as f32 / total), color);
        }
        if gp.local.is_none() && gp.dedicated > 0 {
            self.g.text(rc(x, y, x + w, y + s(16)), &tf!("Fallback counters: dedicated {0} · shared {1} (may double-count shared surfaces)", fmt_mb(gp.dedicated), fmt_mb(gp.shared)), F_SMALL, th.text3, AL_LEFT);
            y += s(18);
        }

        // ---- engines ----
        y = self.insp_section(x, y, w, tr!("Engines"));
        for k in 0..5 {
            y = self.insp_bar(x, y, w, ENG_CLASSES[k], format!("{:.1}%", gp.eng[k]), Some(gp.eng[k] / 100.0), th.gpu);
        }

        // ---- history ----
        y = self.insp_section(x, y, w, "Last 60 seconds");
        if let Some((hu, hv)) = self.gpu_proc_hist.get(&pid).cloned() {
            let half = (w - s(10)) / 2;
            let gh = s(56);
            self.g.text(rc(x, y, x + half, y + s(16)), "GPU %", F_SMALL, th.text2, AL_LEFT);
            let vmax = nice_max(hv.iter().fold(0.0f32, |a, &b| a.max(b)).max(64.0));
            self.g.text(rc(x + half + s(10), y, x + w, y + s(16)), &tf!("VRAM (max {0} MB)", format!("{:.0}", vmax)), F_SMALL, th.text2, AL_LEFT);
            y += s(16);
            self.graph(rwh(x, y, half, gh), th.gpu, &[Series { data: &hu, color: th.gpu, dashed: false, fill: true }], 100.0, true);
            self.graph(rwh(x + half + s(10), y, half, gh), th.mem, &[Series { data: &hv, color: th.mem, dashed: false, fill: true }], vmax, true);
            y += gh + s(8);
        }

        // ---- models ----
        if let Some(i) = &intro {
            let ai = kind.starts_with("AI") || !i.models.is_empty();
            if ai {
                y = self.insp_section(x, y, w, tr!("Models"));
                if i.models.is_empty() {
                    self.g.text(rc(x, y, x + w, y + s(34)), tr!("No model found in the command line, mapped files or local model servers."), F_SMALL, th.text2, DT_WORDBREAK | DT_NOPREFIX);
                    y += s(36);
                }
                for m in i.models.iter() {
                    y = self.insp_model(x, y, w, m);
                }
            }
            if !i.servers.is_empty() {
                y = self.insp_section(x, y, w, tr!("Local servers"));
                for sv in i.servers.iter() {
                    self.g.text(rc(x, y, x + w, y + s(18)), &tf!("{0}  ·  localhost:{1}", sv.kind, sv.port), F_UI_SEMI, th.text, AL_LEFT);
                    y += s(18);
                    for (k, v) in sv.detail.iter() {
                        self.g.text(rc(x + s(8), y, x + w / 2, y + s(16)), k, F_SMALL, th.text2, AL_LEFT);
                        self.g.text(rc(x + w / 2, y, x + w, y + s(16)), v, F_SMALL, th.text, AL_LEFT);
                        y += s(16);
                    }
                    y += s(4);
                }
            }
            if !i.gpu_modules.is_empty() {
                y = self.insp_section(x, y, w, tr!("GPU-related modules"));
                let text = i.gpu_modules.join(", ");
                let lines = (self.g.text_width(&text, F_SMALL) / w.max(1) + 1).min(8);
                self.g.text(rc(x, y, x + w, y + lines * s(15) + s(4)), &text, F_SMALL, th.text2, DT_WORDBREAK | DT_NOPREFIX);
                y += lines * s(15) + s(8);
            }
            if !i.error.is_empty() {
                self.g.text(rc(x, y, x + w, y + s(32)), &i.error, F_SMALL, th.warn, DT_WORDBREAK | DT_NOPREFIX);
                y += s(34);
            }
        }
        if let Some(p) = &p {
            if !p.st.cmdline.is_empty() {
                y = self.insp_section(x, y, w, tr!("Command line"));
                self.g.text(rc(x, y, x + w, y + s(48)), &p.st.cmdline, F_SMALL, th.text2, DT_WORDBREAK | DT_NOPREFIX | DT_EDITCONTROL | DT_END_ELLIPSIS);
                y += s(50);
            }
        }
        self.g.unclip(n0);
        self.gpu_insp_h = (y - y0) - inner.h() + s(10);
        self.gpu_insp_scroll = self.gpu_insp_scroll.clamp(0, self.gpu_insp_h.max(0));
    }

    pub fn insp_section(&mut self, x: i32, y: i32, w: i32, title: &str) -> i32 {
        let th = self.th.clone();
        let y = y + self.g.s(6);
        self.g.text(rc(x, y, x + w, y + self.g.s(18)), title, F_UI_SEMI, th.text, AL_LEFT);
        self.g.hline(x, x + w, y + self.g.s(19), th.grid);
        y + self.g.s(23)
    }

    pub fn insp_bar(&mut self, x: i32, y: i32, w: i32, label: &str, value: String, frac: Option<f32>, color: u32) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let h = s(18);
        let lw = s(112);
        let vw = s(86);
        self.g.text(rc(x, y, x + lw, y + h), label, F_SMALL, th.text2, AL_LEFT);
        let bar = rc(x + lw, y + h / 2 - s(3), x + w - vw - s(6), y + h / 2 + s(3));
        let (_, _, line, _) = th.graph_colors(color);
        self.g.round_rect(bar, s(3), blend(th.content, line, 0.18), None);
        if let Some(f) = frac {
            let fw = (bar.w() as f32 * f.clamp(0.0, 1.0)) as i32;
            if fw > 0 {
                self.g.round_rect(rc(bar.left, bar.top, bar.left + fw.max(s(3)), bar.bottom), s(3), line, None);
            }
        }
        self.g.text(rc(x + w - vw, y, x + w, y + h), &value, F_SMALL, th.text, AL_RIGHT);
        y + h + s(2)
    }

    fn insp_model(&mut self, x: i32, y: i32, w: i32, m: &ModelInfo) -> i32 {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let mut lines: Vec<String> = Vec::new();
        let mut l1 = vec![m.kind.to_string()];
        for v in [&m.arch, &m.params, &m.quant] {
            if !v.is_empty() {
                l1.push(v.clone());
            }
        }
        l1.push(m.format.to_string());
        lines.push(l1.into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" · "));
        let mut l2 = Vec::new();
        if let Some(l) = m.layers {
            l2.push(tf!("{0} layers", l));
        }
        match (m.ctx, m.ctx_train) {
            (Some(c), Some(t)) => l2.push(tf!("ctx {0} (trained {1})", c, t)),
            (Some(c), None) => l2.push(tf!("ctx {0}", c)),
            (None, Some(t)) => l2.push(tf!("trained ctx {0}", t)),
            _ => {}
        }
        if let Some(e) = m.embd {
            l2.push(tf!("embd {0}", e));
        }
        if let (Some(h), Some(kv)) = (m.heads, m.heads_kv) {
            l2.push(format!("heads {}/{} kv", h, kv));
        }
        if !l2.is_empty() {
            lines.push(l2.join(" · "));
        }
        let mut l3 = Vec::new();
        if m.file_size > 0 {
            l3.push(tf!("weights {0}", fmt_gb(m.file_size)));
        }
        if let Some(kv) = m.kv_bytes {
            l3.push(tf!("KV cache ≈ {0} at ctx {1}", fmt_mb(kv), m.ctx.or(m.ctx_train).unwrap_or(0)));
        }
        if let Some(v) = m.vram {
            l3.push(tf!("{0} in VRAM (server)", fmt_gb(v)));
        }
        if !l3.is_empty() {
            lines.push(l3.join(" · "));
        }
        if !m.source.is_empty() || !m.state.is_empty() {
            lines.push([m.source.as_str(), m.state.as_str()].iter().filter(|v| !v.is_empty()).copied().collect::<Vec<_>>().join(" · "));
        }
        let h = s(22) + lines.len() as i32 * s(16) + s(30) + if m.path.is_empty() { 0 } else { s(16) };
        let card = rc(x, y, x + w, y + h);
        self.g.round_rect(card, s(5), blend(th.content, th.accent, if th.dark { 0.08 } else { 0.05 }), Some(blend(th.content, th.accent, 0.35)));
        let ix = x + s(10);
        let iw = w - s(20);
        let mut yy = y + s(4);
        let badge = if m.confirmed() { tr!("Confirmed") } else { tr!("Likely") };
        let bw = self.g.text_width(badge, F_SMALL) + s(14);
        self.g.text(rc(ix, yy, ix + iw - bw - s(6), yy + s(20)), &m.name, F_UI_SEMI, th.text, AL_LEFT);
        let br = rc(ix + iw - bw, yy + s(2), ix + iw, yy + s(18));
        let bc = if m.confirmed() { th.accent } else { th.warn };
        self.g.round_rect(br, s(8), blend(th.content, bc, 0.25), None);
        self.g.text(br, badge, F_SMALL, th.text, AL_CENTER);
        yy += s(22);
        for l in lines.iter() {
            self.g.text(rc(ix, yy, ix + iw, yy + s(16)), l, F_SMALL, th.text2, AL_LEFT);
            yy += s(16);
        }
        if !m.path.is_empty() {
            self.g.text(rc(ix, yy, ix + iw, yy + s(16)), &m.path, F_SMALL, th.text3, AL_LEFT | DT_PATH_ELLIPSIS);
            yy += s(16);
        }
        let ev: Vec<(String, u32)> = m.evidence.iter().map(|e| (tf!("evidence: {0}", e), th.text2)).collect();
        self.gpu_chips(ix, yy + s(4), ix + iw, &ev);
        y + h + s(6)
    }
}

#[allow(dead_code)]
fn _assert_send(_: Arc<ProcIntro>) {}
