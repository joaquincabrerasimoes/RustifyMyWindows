//! Virtualization page: where the memory that no process accounts for goes — Hyper-V / WSL 2 VMs,
//! WSL distributions, Docker / Podman containers, VMware / VirtualBox / QEMU guests and the Host
//! Compute Service — plus the whole-system memory accounting that explains why the Processes tab
//! does not add up to "In use".
use super::app::*;
use super::gfx::*;
use super::perf::{nice_max, Series};
use super::table::*;
use super::views::{PC_CPU, PC_MEM, PC_NAME, PC_PNAME, PC_TYPE};
use crate::ffi::*;
use crate::sampler::Proc;
use crate::sys::virt::{vm_role, Container, VirtAction, VirtProbe};
use crate::util::*;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const C_NAME: usize = 0;
const C_TYPE: usize = 1;
const C_STATE: usize = 2;
const C_MEM: usize = 3;
const C_LIMIT: usize = 4;
const C_CPU: usize = 5;
const C_NET: usize = 6;
const C_DISK: usize = 7;
const C_PIDS: usize = 8;
const C_DETAILS: usize = 9;

pub fn virt_columns() -> Vec<ColDef> {
    vec![
        col(C_NAME as u16, tr!("Name"), 280, false, false, false, true),
        col(C_TYPE as u16, tr!("Type"), 150, false, false, false, true),
        col(C_STATE as u16, tr!("State"), 110, false, false, false, true),
        col(C_MEM as u16, tr!("Memory"), 96, true, true, true, true),
        col(C_LIMIT as u16, "Limit / assigned", 110, true, true, false, true),
        col(C_CPU as u16, "CPU", 62, true, true, true, true),
        col(C_NET as u16, tr!("Network"), 90, true, true, true, true),
        col(C_DISK as u16, tr!("Disk"), 90, true, true, true, true),
        col(C_PIDS as u16, tr!("Processes"), 76, true, true, false, true),
        col(C_DETAILS as u16, tr!("Details"), 320, false, false, false, true),
    ]
}

/// What a row of the Virtualization table stands for (indices refer to the probe / snapshot the
/// table was built from; the table is rebuilt whenever either changes).
#[derive(Clone, Debug)]
pub enum VirtItem {
    WslVm,
    Distro(usize),
    GuestProc(String, u32, u64, String),
    Engine(usize),
    Project(usize, String),
    Container(usize),
    Partition(usize),
    GuestProcess(u32),
    HostGroup,
    HostProc(u32),
    HcsGroup,
    Hcs(usize),
}

#[derive(Default)]
struct V {
    name: String,
    ty: String,
    state: String,
    mem: Option<u64>,
    limit: Option<u64>,
    cpu: Option<f32>,
    net: Option<f64>,
    disk: Option<f64>,
    pids: Option<u32>,
    details: String,
}

fn fill(r: &mut Row, v: V, total: f64) {
    r.set(C_NAME, v.name, 0.0);
    r.txt(C_TYPE, v.ty);
    r.txt(C_STATE, v.state);
    match v.mem {
        Some(m) => {
            r.set(C_MEM, fmt_mb(m), m as f64);
            r.heat[C_MEM] = (m as f64 / (total * 0.15)).min(1.0) as f32;
        }
        None => r.set(C_MEM, "", -1.0),
    }
    match v.limit {
        Some(l) if l > 0 => r.set(C_LIMIT, fmt_gb(l), l as f64),
        _ => r.set(C_LIMIT, "", -1.0),
    }
    match v.cpu {
        Some(c) => {
            r.set(C_CPU, fmt_pct(c), c as f64);
            r.heat[C_CPU] = c / 100.0;
        }
        None => r.set(C_CPU, "", -1.0),
    }
    match v.net {
        Some(n) => {
            r.set(C_NET, fmt_rate_auto(n), n);
            r.heat[C_NET] = (n * 8.0 / 10_000_000.0).min(1.0) as f32;
        }
        None => r.set(C_NET, "", -1.0),
    }
    match v.disk {
        Some(d) => {
            r.set(C_DISK, fmt_rate_auto(d), d);
            r.heat[C_DISK] = (d / (20.0 * 1048576.0)).min(1.0) as f32;
        }
        None => r.set(C_DISK, "", -1.0),
    }
    match v.pids {
        Some(p) => r.set(C_PIDS, p.to_string(), p as f64),
        None => r.set(C_PIDS, "", -1.0),
    }
    r.txt(C_DETAILS, v.details);
}

fn tokens(cmd: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    for c in cmd.chars() {
        match c {
            '"' => q = !q,
            ' ' | '\t' if !q => {
                if !cur.is_empty() {
                    v.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        v.push(cur);
    }
    v
}

/// Best-effort VM name of a third-party hypervisor process from its command line.
fn guest_name(p: &Proc) -> String {
    let t = tokens(&p.st.cmdline);
    let n = p.name.to_ascii_lowercase();
    if n.starts_with("vmware-vmx") {
        if let Some(vmx) = t.iter().rev().find(|x| x.to_ascii_lowercase().ends_with(".vmx")) {
            let file = vmx.rsplit(['\\', '/']).next().unwrap_or(vmx);
            return file.trim_end_matches(".vmx").to_string();
        }
    }
    for (i, a) in t.iter().enumerate() {
        let al = a.to_ascii_lowercase();
        if (al == "--comment" || al == "--startvm" || al == "-name") && i + 1 < t.len() {
            let v = &t[i + 1];
            let v = v.strip_prefix("guest=").unwrap_or(v);
            return v.split(',').next().unwrap_or(v).to_string();
        }
    }
    String::new()
}

fn ago(unix: i64) -> String {
    if unix <= 0 {
        return String::new();
    }
    // FILETIME (100 ns since 1601) -> unix seconds
    let now = (now_100ns() / 10_000_000) as i64 - 11_644_473_600;
    let d = (now - unix).max(0);
    if d < 3600 {
        tf!("{0} min ago", d / 60)
    } else if d < 86400 * 2 {
        tf!("{0} h ago", d / 3600)
    } else {
        tf!("{0} days ago", d / 86400)
    }
}

fn parse_size(s: &str) -> Option<u64> {
    let t = s.trim().to_ascii_uppercase();
    let (num, mul) = if let Some(x) = t.strip_suffix("GB") {
        (x, 1u64 << 30)
    } else if let Some(x) = t.strip_suffix("MB") {
        (x, 1 << 20)
    } else if let Some(x) = t.strip_suffix("TB") {
        (x, 1 << 40)
    } else if let Some(x) = t.strip_suffix("KB") {
        (x, 1 << 10)
    } else {
        (t.as_str(), 1)
    };
    num.trim().parse::<f64>().ok().map(|n| (n * mul as f64) as u64)
}

fn filter(nodes: Vec<Node>, q: &str) -> Vec<Node> {
    nodes
        .into_iter()
        .filter_map(|mut n| {
            let hit = [C_NAME, C_TYPE, C_STATE, C_DETAILS].iter().any(|&c| n.row.cells.get(c).map(|s| s.to_lowercase().contains(q)).unwrap_or(false));
            if hit {
                return Some(n);
            }
            n.children = filter(std::mem::take(&mut n.children), q);
            if n.children.is_empty() {
                None
            } else {
                Some(n)
            }
        })
        .collect()
}

impl App {
    // ---------------------------------------------------------------------------------------------
    // Data plumbing
    // ---------------------------------------------------------------------------------------------

    pub fn on_virt(&mut self) {
        self.virt = self.ctl.virt.results.lock().unwrap().clone();
        let msg = self.ctl.virt.action_result.lock().unwrap().take();
        if let Some(msg) = msg {
            self.set_status(msg);
        }
        self.dirty[T_VIRT] = true;
        if self.page == P_VIRT {
            self.invalidate();
        }
    }

    pub fn virt_selected(&self) -> Option<VirtItem> {
        self.tables[T_VIRT].selected_row().and_then(|r| self.virt_items.get(r.data).cloned())
    }

    /// Processes tab: one row for VM memory that no process owns, so the tab adds up.
    pub fn vm_memory_node(&self, ncols: usize) -> Option<Node> {
        let a = &self.snap.virt.acct;
        if a.vm_hidden < 32 << 20 {
            return None;
        }
        let total = self.snap.mem.all() as f64;
        let mut r = Row::new(1 << 59, ncols);
        r.set(PC_NAME as usize, "Virtual machine memory (not owned by a process)", 0.0);
        r.txt(PC_TYPE as usize, tr!("Virtual machines"));
        r.txt(PC_PNAME as usize, "Hyper-V partitions");
        r.set(PC_MEM as usize, fmt_mb(a.vm_hidden), a.vm_hidden as f64);
        r.heat[PC_MEM as usize] = (a.vm_hidden as f64 / (total * 0.15)).min(1.0) as f32;
        let cpu: f32 = self.snap.virt.parts.iter().filter_map(|p| p.cpu).sum::<f32>().min(100.0);
        r.set(PC_CPU as usize, fmt_pct(cpu), cpu as f64);
        r.heat[PC_CPU as usize] = cpu / 100.0;
        let kids = self
            .snap
            .virt
            .parts
            .iter()
            .enumerate()
            .filter(|(_, p)| p.resident.is_none())
            .map(|(i, p)| {
                let mut c = Row::new((1 << 59) | (i as u64 + 1), ncols);
                c.depth = 1;
                c.set(PC_NAME as usize, format!("{} ({})", p.name, p.platform), 0.0);
                c.txt(PC_TYPE as usize, tr!("Virtual machine"));
                c.set(PC_MEM as usize, fmt_mb(p.bytes), p.bytes as f64);
                c.heat[PC_MEM as usize] = (p.bytes as f64 / (total * 0.15)).min(1.0) as f32;
                if let Some(cp) = p.cpu {
                    c.set(PC_CPU as usize, fmt_pct(cp), cp as f64);
                    c.heat[PC_CPU as usize] = cp / 100.0;
                }
                Node::leaf(c)
            })
            .collect();
        Some(Node { row: r, children: kids })
    }

    pub fn build_virt_table(&mut self) {
        let sn = self.snap.clone();
        let pr = self.virt.clone();
        let ncols = self.tables[T_VIRT].cols.len();
        let total = sn.mem.all() as f64;
        let mut items: Vec<VirtItem> = Vec::new();
        let mut mk = |items: &mut Vec<VirtItem>, it: VirtItem, id: &str, v: V| -> Row {
            let mut r = Row::new(fnv(id) & ((1u64 << 58) - 1), ncols);
            r.data = items.len();
            items.push(it);
            fill(&mut r, v, total);
            r
        };
        let procs: Vec<&Proc> = sn.procs.iter().collect();
        let mut used_engines = vec![false; pr.engines.len()];
        let mut nodes: Vec<Node> = Vec::new();

        // engine -> node with containers (grouped by compose project)
        let engine_node = |items: &mut Vec<VirtItem>, mk: &mut dyn FnMut(&mut Vec<VirtItem>, VirtItem, &str, V) -> Row, ei: usize, depth: u8| -> Node {
            let e = &pr.engines[ei];
            let cs: Vec<(usize, &Container)> = pr.containers.iter().enumerate().filter(|(_, c)| c.engine == ei).collect();
            let crow = |items: &mut Vec<VirtItem>, mk: &mut dyn FnMut(&mut Vec<VirtItem>, VirtItem, &str, V) -> Row, ci: usize, c: &Container, d: u8| -> Node {
                let running = c.state == "running";
                let mut r = mk(
                    items,
                    VirtItem::Container(ci),
                    &format!("ct:{}", c.id),
                    V {
                        name: c.name.clone(),
                        ty: tr!("Container").into(),
                        state: c.state.clone(),
                        mem: if running { Some(c.mem) } else { None },
                        limit: if c.mem_limit > 0 && (e.mem_total == 0 || c.mem_limit < e.mem_total) { Some(c.mem_limit) } else { None },
                        cpu: c.cpu.filter(|_| running),
                        net: if running { Some(c.net_rx + c.net_tx) } else { None },
                        disk: if running { Some(c.blk_r + c.blk_w) } else { None },
                        pids: if running { Some(c.pids) } else { None },
                        details: if c.ports.is_empty() { format!("{} · {}", c.image, c.status) } else { tf!("{0} · {1} · ports {2}", c.image, c.status, c.ports) },
                    },
                );
                r.depth = d;
                if !running {
                    r.style = RowStyle::Dim;
                } else if c.state == "paused" {
                    r.style = RowStyle::Warn;
                }
                Node::leaf(r)
            };
            let mut kids = Vec::new();
            let mut projects: Vec<(String, Vec<(usize, &Container)>)> = Vec::new();
            for (ci, c) in cs.iter().copied() {
                if c.project.is_empty() {
                    kids.push(crow(items, mk, ci, c, depth + 1));
                } else if let Some(p) = projects.iter_mut().find(|p| p.0 == c.project) {
                    p.1.push((ci, c));
                } else {
                    projects.push((c.project.clone(), vec![(ci, c)]));
                }
            }
            for (name, list) in projects {
                let run: Vec<&&Container> = list.iter().map(|(_, c)| c).filter(|c| c.state == "running").collect();
                let mut r = mk(
                    items,
                    VirtItem::Project(ei, name.clone()),
                    &format!("proj:{0}:{1}", e.id, name),
                    V {
                        name: format!("{} ({})", name, list.len()),
                        ty: tr!("Compose project").into(),
                        state: format!("{}/{} running", run.len(), list.len()),
                        mem: Some(run.iter().map(|c| c.mem).sum()),
                        cpu: Some(run.iter().filter_map(|c| c.cpu).sum::<f32>().min(100.0)),
                        net: Some(run.iter().map(|c| c.net_rx + c.net_tx).sum()),
                        disk: Some(run.iter().map(|c| c.blk_r + c.blk_w).sum()),
                        pids: Some(run.iter().map(|c| c.pids).sum()),
                        ..Default::default()
                    },
                );
                r.depth = depth + 1;
                let ch = list.iter().map(|(ci, c)| crow(items, mk, *ci, c, depth + 2)).collect();
                kids.push(Node { row: r, children: ch });
            }
            let run: Vec<&Container> = cs.iter().map(|(_, c)| *c).filter(|c| c.state == "running").collect();
            let mut r = mk(
                items,
                VirtItem::Engine(ei),
                &format!("engine:{0}:{1}", e.pipe, e.id),
                V {
                    name: format!("{} {}", e.product, e.version),
                    ty: tf!("Container engine ({0})", if e.os_type.is_empty() { "?" } else { &e.os_type }),
                    state: format!("{}/{} running", e.running, e.containers),
                    mem: Some(run.iter().map(|c| c.mem).sum()),
                    limit: Some(e.mem_total),
                    cpu: Some(run.iter().filter_map(|c| c.cpu).sum::<f32>().min(100.0)),
                    net: Some(run.iter().map(|c| c.net_rx + c.net_tx).sum()),
                    disk: Some(run.iter().map(|c| c.blk_r + c.blk_w).sum()),
                    pids: Some(run.iter().map(|c| c.pids).sum()),
                    details: format!("{} · {} images · \\\\.\\pipe\\{}{}", e.os, e.images, e.pipe, if e.error.is_empty() { String::new() } else { format!(" · {}", e.error) }),
                },
            );
            r.depth = depth;
            Node { row: r, children: kids }
        };

        // ---- WSL 2 VM ----
        let wsl_procs: Vec<&&Proc> = procs.iter().filter(|p| p.name.eq_ignore_ascii_case("vmmemWSL")).collect();
        let wsl_part = sn.virt.parts.iter().position(|p| p.platform == "WSL 2");
        let any_running = pr.distros.iter().any(|d| d.running);
        if !wsl_procs.is_empty() || wsl_part.is_some() || any_running || (pr.wsl_installed && !pr.distros.is_empty()) {
            let pmem: u64 = wsl_procs.iter().map(|p| p.ws.max(p.private_ws)).sum();
            let mem = if pmem > 0 { pmem } else { wsl_part.map(|i| sn.virt.parts[i].mem()).unwrap_or(0) };
            let cpu = if !wsl_procs.is_empty() { Some(wsl_procs.iter().map(|p| p.cpu).sum::<f32>()) } else { wsl_part.and_then(|i| sn.virt.parts[i].cpu) };
            let running = mem > 0 || any_running;
            let limit = pr.guest.as_ref().map(|g| g.total).or_else(|| parse_size(&pr.wslcfg.memory)).unwrap_or(sn.mem.d.total / 2);
            let details = match &pr.guest {
                Some(g) => tf!("guest: {0} used · {1} page cache · {2} free", fmt_gb(g.used()), fmt_gb(g.cache()), fmt_gb(g.free)),
                None if !running => tr!("Not running — uses no memory").into(),
                None if !self.s.virt_probe => tr!("Guest details are off (toolbar)").into(),
                None => tr!("One VM shared by every WSL 2 distribution and Docker Desktop's WSL backend").into(),
            };
            let mut r = mk(
                &mut items,
                VirtItem::WslVm,
                "vm:wsl",
                V {
                    name: tr!("WSL 2 virtual machine").into(),
                    ty: tr!("Utility VM (WSL 2)").into(),
                    state: if running { tr!("Running").into() } else { tr!("Stopped").into() },
                    mem: if running { Some(mem) } else { None },
                    limit: Some(limit),
                    cpu: cpu.filter(|_| running),
                    pids: Some(pr.distros.iter().filter(|d| d.running).map(|d| d.nprocs).sum()),
                    details,
                    ..Default::default()
                },
            );
            r.pids = wsl_procs.iter().map(|p| p.pid).collect();
            if !running {
                r.style = RowStyle::Dim;
            }
            let mut kids = Vec::new();
            for (di, d) in pr.distros.iter().enumerate() {
                let mut dr = mk(
                    &mut items,
                    VirtItem::Distro(di),
                    &format!("wsl:{0}", d.name),
                    V {
                        name: if d.default { tf!("{0} (default)", d.name) } else { d.name.clone() },
                        ty: tf!("WSL {0} distribution", d.version),
                        state: if d.running { tr!("Running").into() } else { tr!("Stopped").into() },
                        mem: if d.running && d.probed { Some(d.rss) } else { None },
                        pids: if d.running && d.probed { Some(d.nprocs) } else { None },
                        details: if d.version == 1 { tr!("WSL 1 runs as Windows processes (no VM)").into() } else if d.running && !d.probed { tr!("Memory inside the VM: turn on guest details").into() } else { String::new() },
                        ..Default::default()
                    },
                );
                dr.depth = 1;
                if !d.running {
                    dr.style = RowStyle::Dim;
                }
                let gk = d
                    .top
                    .iter()
                    .map(|(pid, rss, name)| {
                        let mut gr = mk(
                            &mut items,
                            VirtItem::GuestProc(d.name.clone(), *pid, *rss, name.clone()),
                            &format!("wslp:{0}:{1}", d.name, pid),
                            V { name: name.clone(), ty: tr!("Linux process").into(), state: format!("PID {}", pid), mem: Some(*rss), ..Default::default() },
                        );
                        gr.depth = 2;
                        Node::leaf(gr)
                    })
                    .collect();
                kids.push(Node { row: dr, children: gk });
            }
            for ei in 0..pr.engines.len() {
                if pr.engines[ei].wsl {
                    used_engines[ei] = true;
                    kids.push(engine_node(&mut items, &mut mk, ei, 1));
                }
            }
            nodes.push(Node { row: r, children: kids });
        }

        // ---- other Hyper-V partitions ----
        for (pi, p) in sn.virt.parts.iter().enumerate() {
            if p.platform == "WSL 2" {
                continue;
            }
            let mut details = Vec::new();
            if let Some(v) = p.dm_visible {
                details.push(tf!("guest sees {0}", fmt_gb(v)));
            }
            if let Some(pp) = p.pressure {
                details.push(tf!("memory pressure {0}%", format!("{:.0}", pp)));
            }
            if p.vps > 0 {
                details.push(tf!("{0} virtual processors", p.vps));
            }
            if p.remote_bytes > 0 {
                details.push(tf!("{0} on a remote NUMA node", fmt_mb(p.remote_bytes)));
            }
            let mut r = mk(
                &mut items,
                VirtItem::Partition(pi),
                &format!("vm:{}", p.name),
                V {
                    name: p.name.clone(),
                    ty: format!("{} VM", p.platform),
                    state: tr!("Running").into(),
                    mem: Some(p.mem()),
                    limit: if p.resident.is_some() { Some(p.bytes) } else { p.dm_visible },
                    cpu: p.cpu,
                    details: details.join(" · "),
                    ..Default::default()
                },
            );
            r.depth = 0;
            let mut kids = Vec::new();
            if p.platform == "Docker Desktop" {
                for ei in 0..pr.engines.len() {
                    if !used_engines[ei] && pr.engines[ei].os_type == "linux" {
                        used_engines[ei] = true;
                        kids.push(engine_node(&mut items, &mut mk, ei, 1));
                    }
                }
            }
            nodes.push(Node { row: r, children: kids });
        }

        // ---- guest-memory processes (vmmem without counters, VMware, VirtualBox, QEMU) ----
        let has_hv_parts = sn.virt.parts.iter().any(|p| p.platform != "WSL 2");
        for p in procs.iter() {
            let Some(role) = vm_role(&p.name) else { continue };
            if !role.guest || p.name.eq_ignore_ascii_case("vmmemWSL") || (has_hv_parts && role.platform == "Hyper-V") {
                continue;
            }
            let gname = guest_name(p);
            let mut r = mk(
                &mut items,
                VirtItem::GuestProcess(p.pid),
                &format!("gp:{}:{}", p.pid, p.create_time),
                V {
                    name: if gname.is_empty() { tf!("{0} VM (PID {1})", role.platform, p.pid) } else { gname },
                    ty: format!("{} VM", role.platform),
                    state: tr!("Running").into(),
                    mem: Some(p.ws.max(p.private_ws)),
                    limit: Some(p.commit),
                    cpu: Some(p.cpu),
                    disk: Some(p.disk_rate()),
                    net: Some(p.net_rate()),
                    details: tf!("{0} · commit {1}", p.name, fmt_mb(p.commit)),
                    ..Default::default()
                },
            );
            r.pids = vec![p.pid];
            r.icon = p.st.icon;
            nodes.push(Node::leaf(r));
        }

        // ---- engines not attached to a VM (Windows containers, Podman, remote) ----
        for ei in 0..pr.engines.len() {
            if !used_engines[ei] {
                nodes.push(engine_node(&mut items, &mut mk, ei, 0));
            }
        }

        // ---- Host Compute Service ----
        if !pr.hcs.is_empty() {
            let mut kids = Vec::new();
            for (hi, h) in pr.hcs.iter().enumerate() {
                let mut r = mk(
                    &mut items,
                    VirtItem::Hcs(hi),
                    &format!("hcs:{0}", h.id),
                    V {
                        name: if h.name.is_empty() { h.id.chars().take(13).collect() } else { h.name.clone() },
                        ty: format!("{} ({})", h.kind, if h.owner.is_empty() { "?" } else { &h.owner }),
                        state: h.state.clone(),
                        mem: h.mem_ws,
                        limit: h.mem_commit,
                        cpu: h.cpu,
                        details: format!("{} · {}", h.os, h.id),
                        ..Default::default()
                    },
                );
                r.depth = 1;
                kids.push(Node::leaf(r));
            }
            let r = mk(
                &mut items,
                VirtItem::HcsGroup,
                "hcs-group",
                V {
                    name: tf!("Host Compute Service ({0})", pr.hcs.len()),
                    ty: tr!("Compute systems").into(),
                    mem: Some(pr.hcs.iter().filter_map(|h| h.mem_ws).sum()),
                    cpu: Some(pr.hcs.iter().filter_map(|h| h.cpu).sum::<f32>().min(100.0)),
                    details: tr!("VMs and containers as Windows' container platform sees them").into(),
                    ..Default::default()
                },
            );
            nodes.push(Node { row: r, children: kids });
        }

        // ---- host-side services and tools ----
        let host: Vec<&&Proc> = procs.iter().filter(|p| vm_role(&p.name).map(|r| !r.guest).unwrap_or(false)).collect();
        if !host.is_empty() {
            let mut kids = Vec::new();
            for p in host.iter() {
                let role = vm_role(&p.name).unwrap();
                let mut r = mk(
                    &mut items,
                    VirtItem::HostProc(p.pid),
                    &format!("host:{0}:{1}", p.pid, p.create_time),
                    V {
                        name: p.display_name().to_string(),
                        ty: role.platform.to_string(),
                        state: format!("PID {}", p.pid),
                        mem: Some(p.private_ws),
                        cpu: Some(p.cpu),
                        disk: Some(p.disk_rate()),
                        net: Some(p.net_rate()),
                        details: format!("{} · {}", role.role, p.name),
                        ..Default::default()
                    },
                );
                r.depth = 1;
                r.pids = vec![p.pid];
                r.icon = p.st.icon;
                kids.push(Node::leaf(r));
            }
            let r = mk(
                &mut items,
                VirtItem::HostGroup,
                "host-group",
                V {
                    name: tf!("Host services & tools ({0})", host.len()),
                    ty: tr!("Windows processes").into(),
                    mem: Some(host.iter().map(|p| p.private_ws).sum()),
                    cpu: Some(host.iter().map(|p| p.cpu).sum::<f32>().min(100.0)),
                    disk: Some(host.iter().map(|p| p.disk_rate()).sum()),
                    net: Some(host.iter().map(|p| p.net_rate()).sum()),
                    details: tr!("Counted in the Processes tab; the VMs they manage are not").into(),
                    ..Default::default()
                },
            );
            nodes.push(Node { row: r, children: kids });
        }

        let q = self.search.to_lowercase();
        let nodes = if q.is_empty() { nodes } else { filter(nodes, &q) };
        self.virt_items = items;
        self.tables[T_VIRT].set_nodes(nodes);
    }

    // ---------------------------------------------------------------------------------------------
    // Commands
    // ---------------------------------------------------------------------------------------------

    pub fn virt_toolbar(&self) -> Vec<(&'static str, Option<char>, Cmd, bool)> {
        let mut v: Vec<(&'static str, Option<char>, Cmd, bool)> = Vec::new();
        let sel = self.virt_selected();
        let host_pid = !self.selection_pids().is_empty() && matches!(sel, Some(VirtItem::HostProc(_)) | Some(VirtItem::GuestProcess(_)));
        v.push((tr!("End task"), Some('\u{E733}'), Cmd::EndTask, host_pid));
        match &sel {
            Some(VirtItem::Container(ci)) => {
                let st = self.virt.containers.get(*ci).map(|c| c.state.as_str()).unwrap_or("");
                match st {
                    "running" => {
                        v.push((tr!("Stop"), Some('\u{E71A}'), Cmd::VirtStop, true));
                        v.push((tr!("Restart"), Some('\u{E72C}'), Cmd::VirtRestart, true));
                        v.push((tr!("Pause"), Some('\u{E769}'), Cmd::VirtPause, true));
                    }
                    "paused" => v.push((tr!("Resume"), Some('\u{E768}'), Cmd::VirtPause, true)),
                    _ => v.push((tr!("Start"), Some('\u{E768}'), Cmd::VirtStart, true)),
                }
            }
            Some(VirtItem::Distro(di)) => {
                let run = self.virt.distros.get(*di).map(|d| d.running).unwrap_or(false);
                v.push((tr!("Terminate distribution"), Some('\u{E71A}'), Cmd::WslTerminate, run));
            }
            _ => {}
        }
        if self.virt.distros.iter().any(|d| d.running) {
            v.push((tr!("Shut down WSL"), Some('\u{E7E8}'), Cmd::WslShutdown, true));
        }
        v.push((if self.s.virt_probe { tr!("Guest details: on") } else { tr!("Guest details: off") }, Some('\u{E9D9}'), Cmd::VirtProbe, true));
        v
    }

    pub fn virt_cmd(&mut self, c: Cmd) {
        let sel = self.virt_selected();
        let queue = |a: VirtAction| self.ctl.virt.actions.lock().unwrap().push(a);
        match (c, sel) {
            (Cmd::VirtProbe, _) => {
                self.s.virt_probe = !self.s.virt_probe;
                self.s.save();
                self.ctl.virt.probe_guests.store(self.s.virt_probe, Ordering::Relaxed);
                self.set_status(if self.s.virt_probe {
                    tr!("Guest details on: Rusty Task Manager reads /proc inside running WSL distributions (read-only)")
                } else {
                    tr!("Guest details off: no commands are run inside WSL distributions")
                });
            }
            (Cmd::WslShutdown, _) => {
                if message_box(self.hwnd, tr!("Shut down WSL?\n\nEvery running WSL distribution and Docker Desktop's WSL backend will stop, and the VM's memory is returned to Windows."), "Rusty Task Manager", MB_YESNO | MB_ICONWARNING) == IDYES {
                    queue(VirtAction::WslShutdown);
                    self.set_status(tr!("Shutting down WSL…"));
                }
            }
            (Cmd::WslTerminate, Some(VirtItem::Distro(di))) => {
                let Some(d) = self.virt.distros.get(di).cloned() else { return };
                if message_box(self.hwnd, &tf!("Terminate the WSL distribution {0}?\n\nPrograms running in it will be closed.", d.name), "Rusty Task Manager", MB_YESNO | MB_ICONWARNING) == IDYES {
                    queue(VirtAction::WslTerminate(d.name.clone()));
                    self.set_status(tf!("Terminating {0}…", d.name));
                }
            }
            (Cmd::VirtStop | Cmd::VirtRestart | Cmd::VirtPause | Cmd::VirtStart, Some(VirtItem::Container(ci))) => {
                let Some(ct) = self.virt.containers.get(ci).cloned() else { return };
                let Some(e) = self.virt.engines.get(ct.engine) else { return };
                let verb: &'static str = match c {
                    Cmd::VirtStop => "stop",
                    Cmd::VirtRestart => "restart",
                    Cmd::VirtStart => "start",
                    _ if ct.state == "paused" => "unpause",
                    _ => "pause",
                };
                if matches!(verb, "stop" | "restart")
                    && message_box(self.hwnd, &if verb == "stop" { tf!("Stop the container {0}?", ct.name) } else { tf!("Restart the container {0}?", ct.name) }, "Rusty Task Manager", MB_YESNO | MB_ICONWARNING) != IDYES
                {
                    return;
                }
                queue(VirtAction::Container(e.pipe.clone(), ct.id.clone(), verb));
                self.set_status(format!("{} {}…", verb, ct.name));
            }
            _ => {}
        }
        self.invalidate();
    }

    // ---------------------------------------------------------------------------------------------
    // Drawing
    // ---------------------------------------------------------------------------------------------

    fn acct_segments(&self) -> Vec<(&'static str, u64, u32, &'static str)> {
        let th = &self.th;
        let a = &self.snap.virt.acct;
        vec![
            (tr!("Processes"), a.procs_private, th.mem, tr!("Private working sets — what the Processes tab's Memory column adds up")),
            ("VMs & containers", a.vms(), rgb(150, 100, 225), tr!("vmmem / VM processes plus VM memory owned by no process")),
            ("Kernel & drivers", a.kernel(), rgb(230, 150, 40), tr!("Paged pool (resident), non-paged pool, kernel and driver code")),
            (tr!("File cache"), a.sys_cache, rgb(70, 170, 120), tr!("System cache working set (in use, not standby)")),
            (tr!("Compressed"), a.compression, rgb(80, 160, 225), tr!("Memory Compression store")),
            (tr!("Modified"), a.modified, rgb(220, 95, 95), tr!("Changed pages waiting to be written to disk")),
            ("Shared & other", a.other, rgb(150, 150, 150), tr!("Shared DLL / mapped-file pages, page tables, kernel stacks, driver-locked memory")),
            (tr!("Standby"), a.standby, blend(th.content, th.mem, 0.30), tr!("Cached, immediately available")),
            (tr!("Free"), a.free, blend(th.content, th.text, 0.06), tr!("Unused")),
        ]
    }

    pub fn draw_virt(&mut self, body: Rect) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        let sn = self.snap.clone();
        let pr = self.virt.clone();
        let a = sn.virt.acct.clone();
        let r = rc(body.left + s(16), body.top + s(10), body.right - s(16), body.bottom - s(8));
        let mut y = r.top;

        // ---- header + chips ----
        self.g.text(rc(r.left, y, r.right, y + s(40)), tr!("Virtualization"), F_BIG, th.text, AL_LEFT);
        let hv = if sn.virt.hypervisor { tf!("{0} hypervisor running", sn.virt.hv_vendor) } else { tr!("No hypervisor").to_string() };
        self.g.text(rc(r.left + s(240), y, r.right, y + s(40)), &hv, F_SECTION, th.text2, AL_RIGHT);
        y += s(42);
        let mut chips: Vec<(String, u32)> = Vec::new();
        let vms = sn.virt.parts.len() + sn.procs.iter().filter(|p| vm_role(&p.name).map(|r| r.guest && r.platform != "Hyper-V" && r.platform != "WSL 2").unwrap_or(false)).count();
        chips.push((tn!(vms, "{0} VM running", "{0} VMs running", vms), th.accent));
        for e in pr.engines.iter() {
            chips.push((format!("{} {} · {}/{} containers", e.product, e.version, e.running, e.containers), th.disk));
        }
        if pr.wsl_installed {
            let run = pr.distros.iter().filter(|d| d.running).count();
            chips.push((tf!("WSL · {0} of {1} distributions running", run, pr.distros.len()), th.cpu));
        }
        if pr.wslcfg.exists {
            let mut c = vec![];
            if !pr.wslcfg.memory.is_empty() {
                c.push(format!("memory={}", pr.wslcfg.memory));
            }
            if !pr.wslcfg.processors.is_empty() {
                c.push(format!("processors={}", pr.wslcfg.processors));
            }
            if !pr.wslcfg.reclaim.is_empty() {
                c.push(format!("autoMemoryReclaim={}", pr.wslcfg.reclaim));
            }
            if !c.is_empty() {
                chips.push((format!(".wslconfig: {}", c.join(" ")), th.text2));
            }
        }
        if sn.virt.parts.is_empty() && sn.virt.hypervisor {
            chips.push((tr!("Hyper-V partition counters unavailable — VM memory is estimated from processes").into(), th.text3));
        }
        if !pr.docker_error.is_empty() {
            chips.push((pr.docker_error.clone(), th.warn));
        }
        if !pr.hcs_error.is_empty() && pr.hcs_error != tr!("Host Compute Service is not available on this system.") {
            chips.push((pr.hcs_error.clone(), th.text3));
        }
        y = self.gpu_chips(r.left, y, r.right, &chips) + s(10);

        // ---- memory accounting ----
        self.g.text(rc(r.left, y, r.right, y + s(20)), tr!("Where your memory is"), F_TITLE, th.text, AL_LEFT);
        let tot_txt = tf!("{0} in use of {1}{2}", fmt_gb(a.in_use), fmt_gb(a.total), if a.hardware_reserved() > 64 << 20 { tf!(" · {0} hardware reserved", fmt_mb(a.hardware_reserved())) } else { String::new() });
        self.g.text(rc(r.left, y, r.right, y + s(20)), &tot_txt, F_UI, th.text2, AL_RIGHT);
        y += s(24);
        let segs = self.acct_segments();
        let bar = rc(r.left, y, r.right, y + s(26));
        let total = a.total.max(1) as f64;
        let mut x = bar.left as f64;
        for (_, v, color, _) in segs.iter() {
            let w = *v as f64 / total * bar.w() as f64;
            let x0 = x.round() as i32;
            x += w;
            let x1 = (x.round() as i32).min(bar.right);
            if x1 > x0 {
                self.g.fill(rc(x0, bar.top, x1, bar.bottom), *color);
                if x1 - x0 > s(3) {
                    self.g.vline(x1 - 1, bar.top, bar.bottom, th.content);
                }
            }
        }
        // the "in use" boundary
        let iu = bar.left + (a.in_use as f64 / total * bar.w() as f64) as i32;
        self.g.vline(iu, bar.top - s(3), bar.bottom + s(3), th.text);
        self.g.frame(bar, th.content_border);
        y = bar.bottom + s(6);
        // legend
        let (mut lx, mut ly) = (r.left, y);
        let lh = s(18);
        for (label, v, color, _) in segs.iter() {
            let txt = format!("{}  {}", label, fmt_gb(*v));
            let w = self.g.text_width(&txt, F_SMALL) + s(26);
            if lx + w > r.right {
                lx = r.left;
                ly += lh;
            }
            self.g.fill(rc(lx, ly + s(5), lx + s(10), ly + s(15)), *color);
            self.g.text(rc(lx + s(14), ly, lx + w, ly + lh), &txt, F_SMALL, th.text, AL_LEFT);
            lx += w + s(8);
        }
        y = ly + lh + s(2);
        let gap = a.in_use.saturating_sub(a.procs_private);
        let sentence = tf!("The Processes tab adds up to {0} of the {1} in use. The other {2} is held by VMs & containers ({3}), the kernel and drivers ({4}), the file cache ({5}), modified pages ({6}), memory compression ({7}) and shared / unattributed memory ({8}).", fmt_gb(a.procs_private), fmt_gb(a.in_use), fmt_gb(gap), fmt_gb(a.vms()), fmt_gb(a.kernel()), fmt_gb(a.sys_cache), fmt_gb(a.modified), fmt_gb(a.compression), fmt_gb(a.other));
        self.g.text(rc(r.left, y, r.right, y + s(34)), &sentence, F_SMALL, th.text2, DT_WORDBREAK | DT_NOPREFIX);
        y += s(38);

        // ---- tiles ----
        let ct_run: Vec<&Container> = pr.containers.iter().filter(|c| c.state == "running").collect();
        let ct_mem: u64 = ct_run.iter().map(|c| c.mem).sum();
        let mut tiles: Vec<(String, String, String, Option<f32>, u32)> = vec![
            (
                "VMs & containers".into(),
                fmt_gb(a.vms()),
                tf!("{0} in vmmem / VM processes · {1} owned by no process", fmt_gb(a.vm_procs), fmt_gb(a.vm_hidden)),
                Some((a.vms() as f64 / total) as f32),
                rgb(150, 100, 225),
            ),
            (
                tr!("Containers").into(),
                tf!("{0} running", ct_run.len()),
                if pr.engines.is_empty() { tr!("No Docker / Podman engine found").into() } else { tf!("{0} used inside the VM · {1} total", fmt_gb(ct_mem), pr.containers.len()) },
                None,
                th.disk,
            ),
        ];
        match &pr.guest {
            Some(g) => tiles.push((
                tr!("WSL guest memory").into(),
                format!("{} / {}", fmt_gb(g.used()), fmt_gb(g.total)),
                tf!("+ {0} page cache the VM keeps from Windows", fmt_gb(g.cache())),
                Some(((g.total - g.free) as f64 / g.total.max(1) as f64) as f32),
                th.cpu,
            )),
            None => tiles.push((
                "WSL".into(),
                if pr.distros.iter().any(|d| d.running) { tr!("Running").into() } else if pr.wsl_installed { tr!("Stopped").into() } else { tr!("Not installed").into() },
                if !self.s.virt_probe { tr!("Guest details are off").into() } else { tf!("{0} distributions", pr.distros.len()) },
                None,
                th.cpu,
            )),
        }
        tiles.push(("Kernel & drivers".into(), fmt_gb(a.kernel()), format!("non-paged pool {}", fmt_mb(a.kernel_np)), Some((a.kernel() as f64 / total) as f32), rgb(230, 150, 40)));
        let n = tiles.len() as i32;
        let gapx = s(8);
        let tw = (r.w() - gapx * (n - 1)) / n;
        let tile_h = s(66);
        for (i, (l, v, sub, f, c)) in tiles.iter().enumerate() {
            self.gpu_tile(rwh(r.left + i as i32 * (tw + gapx), y, tw, tile_h), l, v, sub, *f, *c);
        }
        y += tile_h + s(10);

        // ---- table + inspector ----
        let bottom = rc(r.left, y, r.right, r.bottom);
        if bottom.h() < s(60) {
            return;
        }
        let insp_w = if bottom.w() > s(980) { s(360) } else { 0 };
        let tr = rc(bottom.left, bottom.top, bottom.right - insp_w - if insp_w > 0 { s(10) } else { 0 }, bottom.bottom);
        self.draw_one_table(T_VIRT, tr);
        if insp_w > 0 {
            self.draw_virt_inspector(rc(bottom.right - insp_w, bottom.top, bottom.right, bottom.bottom));
        }
    }

    fn draw_virt_inspector(&mut self, r: Rect) {
        let th = self.th.clone();
        let sc = self.g.scale;
        let s = move |v: i32| (v as f32 * sc).round() as i32;
        if th.classic {
            self.g.fill(r, th.content);
            self.g.frame(r, th.content_border);
        } else {
            self.g.round_rect(r, s(6), blend(th.content, th.text, 0.025), Some(th.content_border));
        }
        let inner = r.inset(s(14), s(10));
        let (x, w) = (inner.left, inner.w());
        let mut y = inner.top;
        let n0 = self.g.clip(r.inset(1, 1));
        let pr = self.virt.clone();
        let sn = self.snap.clone();
        let sel = self.virt_selected();
        let mut props: Vec<(String, String)> = Vec::new();
        let mut hist: Option<(Vec<f32>, Vec<f32>)> = None;
        let title: String;
        let mut note = String::new();
        match &sel {
            None => {
                let msg = tr!("Select a VM, WSL distribution or container.\n\nWindows charges VM memory to minimal \"vmmem\" processes that Task Manager hides, and Hyper-V VMs with physically backed memory (Docker Desktop's Hyper-V backend, classic Hyper-V VMs) to no process at all. This page puts it all in one place.");
                self.g.text(inner, msg, F_UI, th.text2, DT_WORDBREAK | DT_NOPREFIX);
                self.g.unclip(n0);
                return;
            }
            Some(VirtItem::WslVm) => {
                title = tr!("WSL 2 virtual machine").into();
                if let Some(g) = &pr.guest {
                    props.push((tr!("Guest total").into(), fmt_gb(g.total)));
                    props.push((tr!("Used by programs").into(), fmt_gb(g.used())));
                    props.push((tr!("Page cache").into(), fmt_gb(g.cache())));
                    props.push((tr!("Free in guest").into(), fmt_gb(g.free)));
                    if g.swap_total > 0 {
                        props.push((tr!("Swap used").into(), format!("{} of {}", fmt_gb(g.swap_total - g.swap_free), fmt_gb(g.swap_total))));
                    }
                    hist = Some((pr.guest_hist.clone(), Vec::new()));
                    if g.cache() > g.total / 5 && pr.wslcfg.reclaim.is_empty() {
                        note = tf!("The guest's page cache ({0}) stays charged to vmmemWSL on Windows. Add autoMemoryReclaim=gradual under [experimental] in .wslconfig, or use Shut down WSL to hand the memory back.", fmt_gb(g.cache()));
                    }
                }
                props.push((tr!(".wslconfig memory").into(), if pr.wslcfg.memory.is_empty() { tf!("default (50% = {0})", fmt_gb(sn.mem.d.total / 2)) } else { pr.wslcfg.memory.clone() }));
                if !pr.wslcfg.processors.is_empty() {
                    props.push((tr!(".wslconfig processors").into(), pr.wslcfg.processors.clone()));
                }
                if !pr.wslcfg.swap.is_empty() {
                    props.push((tr!(".wslconfig swap").into(), pr.wslcfg.swap.clone()));
                }
                props.push((tr!("Memory reclaim").into(), if pr.wslcfg.reclaim.is_empty() { "default".into() } else { pr.wslcfg.reclaim.clone() }));
                if !pr.wslcfg.networking.is_empty() {
                    props.push((tr!("Networking").into(), pr.wslcfg.networking.clone()));
                }
                if let Some(p) = sn.virt.parts.iter().find(|p| p.platform == "WSL 2") {
                    props.push(("Hyper-V partition".into(), tf!("{0} · {1} resident of {2}", p.name, fmt_mb(p.mem()), fmt_gb(p.bytes))));
                    if hist.is_none() {
                        hist = Some((p.hist_mem.clone(), p.hist_cpu.clone()));
                    }
                }
                if !pr.wsl_error.is_empty() {
                    note = pr.wsl_error.clone();
                }
            }
            Some(VirtItem::Distro(di)) => {
                let Some(d) = pr.distros.get(*di) else {
                    self.g.unclip(n0);
                    return;
                };
                title = d.name.clone();
                props.push((tr!("State").into(), if d.running { tr!("Running").into() } else { tr!("Stopped").into() }));
                props.push((tr!("WSL version").into(), d.version.to_string()));
                props.push((tr!("Default").into(), if d.default { tr!("Yes").into() } else { tr!("No").into() }));
                if d.probed {
                    props.push((tr!("Resident memory").into(), fmt_mb(d.rss)));
                    props.push((tr!("Processes").into(), d.nprocs.to_string()));
                    for (pid, rss, name) in d.top.iter().take(10) {
                        props.push((format!("{} ({})", name, pid), fmt_mb(*rss)));
                    }
                }
                note = tr!("A distribution's processes share the single WSL 2 VM; their resident memory is part of vmmemWSL.").into();
            }
            Some(VirtItem::GuestProc(d, pid, rss, name)) => {
                title = name.clone();
                props.push((tr!("Distribution").into(), d.clone()));
                props.push((tr!("PID (in guest)").into(), pid.to_string()));
                props.push((tr!("Resident memory").into(), fmt_mb(*rss)));
            }
            Some(VirtItem::Container(ci)) => {
                let Some(c) = pr.containers.get(*ci) else {
                    self.g.unclip(n0);
                    return;
                };
                title = c.name.clone();
                let e = pr.engines.get(c.engine);
                props.push((tr!("Image").into(), c.image.clone()));
                props.push((tr!("State").into(), format!("{} · {}", c.state, c.status)));
                props.push(("ID".into(), c.id.chars().take(12).collect()));
                if !c.project.is_empty() {
                    props.push((tr!("Compose project").into(), c.project.clone()));
                }
                props.push((tr!("Created").into(), ago(c.created)));
                if !c.ports.is_empty() {
                    props.push((tr!("Ports").into(), c.ports.clone()));
                }
                if c.state == "running" {
                    props.push((tr!("Memory").into(), fmt_mb(c.mem)));
                    if c.mem_limit > 0 {
                        props.push((tr!("Memory limit").into(), fmt_gb(c.mem_limit)));
                    }
                    props.push(("CPU".into(), c.cpu.map(fmt_pct).unwrap_or_else(|| "…".into())));
                    props.push((tr!("Network in / out").into(), format!("{} / {}", fmt_rate_auto(c.net_rx), fmt_rate_auto(c.net_tx))));
                    props.push((tr!("Disk read / write").into(), format!("{} / {}", fmt_rate_auto(c.blk_r), fmt_rate_auto(c.blk_w))));
                    props.push((tr!("Processes").into(), c.pids.to_string()));
                }
                if let Some(e) = e {
                    props.push((tr!("Engine").into(), format!("{} {} ({})", e.product, e.version, e.os_type)));
                    if e.wsl {
                        note = tr!("Runs inside the WSL 2 VM: its memory is part of vmmemWSL on Windows.").into();
                    } else if e.os_type == "linux" {
                        note = tr!("Runs inside Docker Desktop's VM.").into();
                    }
                }
                hist = Some((c.hist_mem.clone(), c.hist_cpu.clone()));
            }
            Some(VirtItem::Engine(ei)) => {
                let Some(e) = pr.engines.get(*ei) else {
                    self.g.unclip(n0);
                    return;
                };
                title = format!("{} {}", e.product, e.version);
                props.push((tr!("Operating system").into(), e.os.clone()));
                props.push((tr!("Kernel").into(), e.kernel.clone()));
                props.push((tr!("Host name").into(), e.name.clone()));
                props.push((tr!("Engine memory").into(), fmt_gb(e.mem_total)));
                props.push(("CPUs".into(), e.ncpu.to_string()));
                props.push((tr!("Containers").into(), tf!("{0} ({1} running)", e.containers, e.running)));
                props.push((tr!("Images").into(), e.images.to_string()));
                props.push((tr!("Endpoint").into(), format!("\\\\.\\pipe\\{}", e.pipe)));
            }
            Some(VirtItem::Project(ei, name)) => {
                title = name.clone();
                let list: Vec<&Container> = pr.containers.iter().filter(|c| c.engine == *ei && &c.project == name).collect();
                for c in list {
                    props.push((c.name.clone(), if c.state == "running" { format!("{} · {}", fmt_mb(c.mem), c.cpu.map(fmt_pct).unwrap_or_default()) } else { c.state.clone() }));
                }
            }
            Some(VirtItem::Partition(pi)) => {
                let Some(p) = sn.virt.parts.get(*pi) else {
                    self.g.unclip(n0);
                    return;
                };
                title = p.name.clone();
                props.push((tr!("Platform").into(), p.platform.to_string()));
                if let Some(r) = p.resident {
                    props.push((tr!("Resident in host RAM").into(), fmt_mb(r)));
                    props.push((tr!("Guest address space").into(), fmt_mb(p.bytes)));
                    props.push((tr!("Backed by").into(), tf!("vmmem process (PID {0}) — virtual memory", p.owner_pid)));
                } else {
                    props.push((tr!("Host memory allocated").into(), fmt_mb(p.bytes)));
                    props.push((tr!("Backed by").into(), tr!("physical pages (owned by no process)").into()));
                }
                if let Some(v) = p.dm_visible {
                    props.push((tr!("Guest visible memory").into(), fmt_mb(v)));
                }
                if let Some(v) = p.dm_phys {
                    props.push((tr!("Dynamic Memory physical").into(), fmt_mb(v)));
                }
                if let Some(v) = p.pressure {
                    props.push((tr!("Memory pressure").into(), format!("{:.0}%", v)));
                }
                if p.vps > 0 {
                    props.push((tr!("Virtual processors").into(), p.vps.to_string()));
                }
                props.push((tr!("CPU (of host)").into(), p.cpu.map(fmt_pct).unwrap_or_else(|| "N/A".into())));
                hist = Some((p.hist_mem.clone(), p.hist_cpu.clone()));
                note = tr!("Hyper-V VMs with physically backed memory are owned by no Windows process, so the Processes tab cannot show them.").into();
            }
            Some(VirtItem::GuestProcess(pid)) | Some(VirtItem::HostProc(pid)) => {
                let Some(p) = sn.procs.iter().find(|p| p.pid == *pid) else {
                    self.g.unclip(n0);
                    return;
                };
                title = p.display_name().to_string();
                let role = vm_role(&p.name);
                props.push((tr!("Image").into(), p.name.clone()));
                props.push(("PID".into(), p.pid.to_string()));
                if let Some(rl) = role {
                    props.push((tr!("Role").into(), format!("{} · {}", rl.platform, rl.role)));
                }
                props.push((tr!("Working set").into(), fmt_mb(p.ws)));
                props.push((tr!("Private working set").into(), fmt_mb(p.private_ws)));
                props.push(("Commit".into(), fmt_mb(p.commit)));
                props.push(("CPU".into(), fmt_pct(p.cpu)));
                if !p.st.cmdline.is_empty() {
                    note = p.st.cmdline.clone();
                }
            }
            Some(VirtItem::Hcs(hi)) => {
                let Some(h) = pr.hcs.get(*hi) else {
                    self.g.unclip(n0);
                    return;
                };
                title = if h.name.is_empty() { h.id.clone() } else { h.name.clone() };
                props.push((tr!("Kind").into(), h.kind.clone()));
                props.push((tr!("Owner").into(), h.owner.clone()));
                props.push((tr!("State").into(), h.state.clone()));
                props.push(("OS".into(), h.os.clone()));
                props.push(("ID".into(), h.id.clone()));
                if let Some(v) = h.mem_ws {
                    props.push((tr!("Private working set").into(), fmt_mb(v)));
                }
                if let Some(v) = h.mem_commit {
                    props.push(("Commit".into(), fmt_mb(v)));
                }
                if let Some(u) = h.uptime_100ns {
                    props.push((tr!("Uptime").into(), fmt_duration_100ns(u)));
                }
            }
            Some(VirtItem::HcsGroup) => {
                title = tr!("Host Compute Service").into();
                note = tr!("The Windows container platform (vmcompute) that runs WSL 2, Windows Sandbox, Docker's Windows containers and Hyper-V isolated containers.").into();
            }
            Some(VirtItem::HostGroup) => {
                title = tr!("Host services & tools").into();
                note = tr!("These Windows processes manage VMs and containers. Their own memory shows in the Processes tab; the guests' memory does not.").into();
            }
        }
        self.g.text(rc(x, y, x + w, y + s(26)), &title, F_TITLE, th.text, AL_LEFT);
        y += s(30);
        if let Some((m, c)) = &hist {
            let half = (w - s(10)) / 2;
            let gh = s(60);
            let mmax = nice_max(m.iter().filter(|v| v.is_finite()).fold(0.0f32, |a, &b| a.max(b)).max(64.0));
            self.g.text(rc(x, y, x + half, y + s(16)), &tf!("Memory (max {0} MB)", format!("{:.0}", mmax)), F_SMALL, th.text2, AL_LEFT);
            if !c.is_empty() {
                self.g.text(rc(x + half + s(10), y, x + w, y + s(16)), "CPU %", F_SMALL, th.text2, AL_LEFT);
            }
            y += s(16);
            let mc: Vec<f32> = m.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).collect();
            self.graph(rwh(x, y, if c.is_empty() { w } else { half }, gh), th.mem, &[Series { data: &mc, color: th.mem, dashed: false, fill: true }], mmax, true);
            if !c.is_empty() {
                let cc: Vec<f32> = c.iter().map(|v| if v.is_finite() { *v } else { 0.0 }).collect();
                self.graph(rwh(x + half + s(10), y, half, gh), th.cpu, &[Series { data: &cc, color: th.cpu, dashed: false, fill: true }], 100.0, true);
            }
            y += gh + s(10);
        }
        if let Some(VirtItem::WslVm) = &sel {
            if let Some(g) = &pr.guest {
                // used | cache | free bar
                let bar = rc(x, y, x + w, y + s(14));
                let t = g.total.max(1) as f64;
                let used = g.used().saturating_sub(0) as f64 / t;
                let cache = g.cache() as f64 / t;
                let bw = bar.w() as f64;
                let u1 = bar.left + (used * bw) as i32;
                let c1 = (u1 + (cache * bw) as i32).min(bar.right);
                self.g.fill(rc(bar.left, bar.top, u1, bar.bottom), th.cpu);
                self.g.fill(rc(u1, bar.top, c1, bar.bottom), blend(th.content, th.cpu, 0.45));
                self.g.frame(bar, th.content_border);
                y = bar.bottom + s(4);
                self.g.text(rc(x, y, x + w, y + s(16)), tr!("used · page cache · free (inside the VM)"), F_SMALL, th.text3, AL_LEFT);
                y += s(20);
            }
        }
        let lw = (w * 48 / 100).min(s(170));
        for (k, v) in props.iter() {
            self.g.text(rc(x, y, x + lw, y + s(18)), k, F_SMALL, th.text2, AL_LEFT);
            self.g.text(rc(x + lw, y, x + w, y + s(18)), if v.is_empty() { "—" } else { v }, F_SMALL, th.text, AL_LEFT);
            y += s(18);
        }
        if !note.is_empty() {
            y += s(8);
            self.g.text(rc(x, y, x + w, inner.bottom), &note, F_SMALL, th.text2, DT_WORDBREAK | DT_NOPREFIX);
        }
        self.g.unclip(n0);
    }
}

#[allow(dead_code)]
fn _keep(_: Arc<VirtProbe>, _: HashMap<u8, u8>) {}
