//! Background sampling thread. Produces an immutable `Snapshot` every interval and notifies the
//! UI thread with a posted message; the UI never blocks on data collection.
use crate::ffi::*;
use crate::sys::admin::{self, Service, Session};
use crate::sys::gpu::{GpuInfo, GpuMonitor, GpuTelemetry};
use crate::sys::hw::{self, Conn, DiskStatic, GpuStatic, NetStatic, Pdh, Volume};
use crate::sys::procs::{self, HandleCache, ProcQuery, ProcStatic, StaticCache};
use crate::sys::system::{self, CpuStatic, CpuTimes, MemDyn, MemStatic};
use crate::sys::etw;
use crate::sys::virt::{self, HvCounters, MemAcct, Partition};
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

pub const HIST: usize = 600;
pub const WM_APP_SNAPSHOT: u32 = WM_APP + 1;
pub const PID_INTERRUPTS: u32 = 0xFFFF_FFF0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    App,
    Background,
    Windows,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Running,
    Suspended,
    NotResponding,
    Efficiency,
}

#[derive(Clone)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub st: Arc<ProcStatic>,
    pub create_time: u64,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    pub base_prio: i32,
    pub cpu: f32,
    pub cpu_avg: f32,
    pub cpu_time: u64,
    pub cycles: u64,
    pub ws: u64,
    pub private_ws: u64,
    pub shared_ws: u64,
    pub commit: u64,
    pub peak_ws: u64,
    pub virt: u64,
    pub paged_pool: u64,
    pub np_pool: u64,
    pub page_faults: u32,
    pub pf_rate: f32,
    pub hard_faults: u32,
    pub hf_rate: f32,
    pub io_read: u64,
    pub io_write: u64,
    pub io_other: u64,
    pub read_ops: u64,
    pub write_ops: u64,
    pub read_rate: f64,
    pub write_rate: f64,
    pub other_rate: f64,
    pub disk_read: f64,
    pub disk_write: f64,
    pub net_send: f64,
    pub net_recv: f64,
    pub gpu: f32,
    pub gpu_engine: String,
    pub gpu_mem: u64,
    pub gdi: u32,
    pub user_objs: u32,
    pub status: Status,
    pub window: Option<(HWND, String)>,
    pub category: Category,
    pub ctx_switches: u64,
    pub ctx_rate: f32,
}

impl Proc {
    pub fn disk_rate(&self) -> f64 {
        self.disk_read + self.disk_write
    }
    pub fn net_rate(&self) -> f64 {
        self.net_send + self.net_recv
    }
    pub fn display_name(&self) -> &str {
        if self.window.is_some() || !self.st.description.is_empty() && self.category != Category::Windows {
            if !self.st.description.is_empty() {
                return &self.st.description;
            }
        }
        if !self.st.description.is_empty() {
            &self.st.description
        } else {
            &self.name
        }
    }
}

#[derive(Clone, Default)]
pub struct CpuSnap {
    pub total: f32,
    pub kernel: f32,
    pub per_core: Vec<f32>,
    pub per_core_kernel: Vec<f32>,
    pub freq_mhz: f64,
    pub hist: Vec<f32>,
    pub hist_kernel: Vec<f32>,
    pub core_hist: Vec<Vec<f32>>,
    pub core_kernel_hist: Vec<Vec<f32>>,
    pub interrupts: f32,
}

#[derive(Clone, Default)]
pub struct MemSnap {
    pub d: MemDyn,
    pub compressed: u64,
    pub modified: u64,
    pub standby: u64,
    pub free: u64,
    pub hist: Vec<f32>,
    pub commit_hist: Vec<f32>,
    /// Inside a virtual machine: the host may give it less memory than it was set up with
    /// (Dynamic Memory), and changes that while it runs.
    pub guest: Option<GuestMem>,
    pub page_faults: f64,
    pub hard_faults: f64,
}
impl MemSnap {
    /// All the memory of this computer. In a virtual machine that is what it was set up with,
    /// not only what the host has given it so far.
    pub fn all(&self) -> u64 {
        self.guest.as_ref().map_or(self.d.total, |g| g.max).max(self.d.total).max(1)
    }
    pub fn used_pct(&self) -> f64 {
        self.d.total.saturating_sub(self.d.avail) as f64 / self.all() as f64 * 100.0
    }
}

/// A virtual machine's memory on one scale: histories in GB, up to `max`.
#[derive(Clone, Default)]
pub struct GuestMem {
    /// All the memory the VM was set up with, in bytes.
    pub max: u64,
    pub used: Vec<f32>,
    pub commit: Vec<f32>,
    /// What the host has reserved for it so far.
    pub host: Vec<f32>,
}
impl GuestMem {
    pub fn max_gb(&self) -> f32 {
        (self.max as f64 / 1073741824.0) as f32
    }
}

/// Virtual machines (Hyper-V partitions) and the system memory accounting.
#[derive(Clone, Default)]
pub struct VirtSnap {
    pub hypervisor: bool,
    pub hv_vendor: String,
    pub parts: Vec<Partition>,
    pub acct: MemAcct,
    /// MB held by VMs & containers (vmmem-style processes + partitions owned by no process)
    pub hist_vms: Vec<f32>,
}

#[derive(Clone, Default)]
pub struct DiskSnap {
    pub st: DiskStatic,
    pub active: f32,
    pub read: f64,
    pub write: f64,
    pub resp_ms: f64,
    pub queue: f64,
    pub hist: Vec<f32>,
    pub hist_read: Vec<f32>,
    pub hist_write: Vec<f32>,
}

#[derive(Clone, Default)]
pub struct NetSnap {
    pub st: NetStatic,
    pub send: f64,
    pub recv: f64,
    pub hist_send: Vec<f32>,
    pub hist_recv: Vec<f32>,
    pub total_sent: u64,
    pub total_recv: u64,
}

#[derive(Clone, Default)]
pub struct GpuEngine {
    pub name: String,
    pub util: f32,
    pub hist: Vec<f32>,
}

#[derive(Clone, Default)]
pub struct GpuSnap {
    pub st: GpuStatic,
    pub index: usize,
    pub util: f32,
    pub engines: Vec<GpuEngine>,
    pub dedicated_used: u64,
    pub shared_used: u64,
    pub hist: Vec<f32>,
    pub hist_dedicated: Vec<f32>,
    pub hist_shared: Vec<f32>,
    /// static adapter description (D3DKMT / NVML)
    pub info: Arc<GpuInfo>,
    /// live vendor telemetry
    pub tel: GpuTelemetry,
    pub tel_hist: TelHist,
    /// processes with a GPU context on this adapter
    pub procs: Vec<GpuProc>,
}

/// Telemetry history (one value per sample; NaN = no reading).
#[derive(Clone, Default)]
pub struct TelHist {
    pub clock: Vec<f32>,
    pub mem_act: Vec<f32>,
    pub temp: Vec<f32>,
    pub power: Vec<f32>,
    pub enc: Vec<f32>,
    pub dec: Vec<f32>,
    pub pcie_rx: Vec<f32>,
    pub pcie_tx: Vec<f32>,
    pub fan: Vec<f32>,
}

/// Engine classes used for the per-process breakdown.
pub const ENG_CLASSES: [&str; 6] = ["3D", "Compute", "Copy", "Decode", "Encode", "Other"];

pub fn eng_class(engtype: &str) -> usize {
    let l = engtype.to_ascii_lowercase();
    if l.starts_with("3d") || l.starts_with("graphics") {
        0
    } else if l.starts_with("compute") || l.starts_with("cuda") {
        1
    } else if l.starts_with("copy") {
        2
    } else if l.contains("decode") || l.contains("codec") {
        3
    } else if l.contains("encode") {
        4
    } else {
        5
    }
}

/// Per-process, per-adapter GPU usage. Memory follows gputaskman: "Local Usage" is the VRAM
/// charged to the process, "Non Local Usage" its GPU-accessible system memory; the Dedicated /
/// Shared counters double-count shared surfaces and are kept only as fallback information.
#[derive(Clone, Default)]
pub struct GpuProc {
    pub pid: u32,
    pub local: Option<u64>,
    pub nonlocal: Option<u64>,
    pub committed: Option<u64>,
    pub dedicated: u64,
    pub shared: u64,
    pub eng: [f32; 6],
    pub util: f32,
    pub nv_ctx: &'static str,
    pub nv_mem: Option<u64>,
}

impl GpuProc {
    /// gputaskman's paged-out estimate: committed beyond what is resident locally or in system memory.
    pub fn paged(&self) -> Option<u64> {
        Some(self.committed?.saturating_sub(self.local? + self.nonlocal?))
    }
    pub fn vram(&self) -> u64 {
        self.local.or(self.nv_mem).unwrap_or(0)
    }
}

#[derive(Clone)]
pub struct NetActivity {
    pub pid: u32,
    pub name: String,
    pub addr: String,
    pub send: f64,
    pub recv: f64,
    pub tcp: bool,
}

#[derive(Clone)]
pub struct FileActivity {
    pub pid: u32,
    pub name: String,
    pub file: String,
    pub read: f64,
    pub write: f64,
    pub resp_ms: f64,
}

#[derive(Clone)]
pub struct AppHist {
    pub key: String,
    pub name: String,
    pub icon: isize,
    pub path: String,
    pub cpu_time: u64,
    pub disk_bytes: u64,
    pub net_bytes: u64,
    pub peak_ws: u64,
    pub launches: u32,
    pub first_seen: u64,
    pub running: u32,
}

#[derive(Clone)]
pub struct ServiceRow {
    pub svc: Service,
}

pub struct Snapshot {
    pub seq: u64,
    pub interval: f32,
    pub procs: Vec<Proc>,
    pub cpu: CpuSnap,
    pub mem: MemSnap,
    pub disks: Vec<DiskSnap>,
    pub nets: Vec<NetSnap>,
    pub gpus: Vec<GpuSnap>,
    pub virt: VirtSnap,
    pub cpu_static: Arc<CpuStatic>,
    pub mem_static: Arc<MemStatic>,
    pub uptime_ms: u64,
    pub thread_count: u32,
    pub handle_count: u32,
    pub services: Arc<Vec<Service>>,
    pub conns: Arc<Vec<Conn>>,
    pub net_activity: Vec<NetActivity>,
    pub file_activity: Vec<FileActivity>,
    pub volumes: Arc<Vec<Volume>>,
    pub etw_running: bool,
    pub etw_error: String,
    pub app_history: Vec<AppHist>,
    pub sessions: Arc<Vec<Session>>,
    pub gpu_total: f32,
    pub disk_total: f32,
    pub net_total_bps: f64,
    pub hist_len: usize,
}

impl Snapshot {
    pub fn empty() -> Snapshot {
        Snapshot {
            seq: 0,
            interval: 1.0,
            procs: Vec::new(),
            cpu: CpuSnap::default(),
            mem: MemSnap::default(),
            disks: Vec::new(),
            nets: Vec::new(),
            gpus: Vec::new(),
            virt: VirtSnap::default(),
            cpu_static: Arc::new(CpuStatic::default()),
            mem_static: Arc::new(MemStatic::default()),
            uptime_ms: 0,
            thread_count: 0,
            handle_count: 0,
            services: Arc::new(Vec::new()),
            conns: Arc::new(Vec::new()),
            net_activity: Vec::new(),
            file_activity: Vec::new(),
            volumes: Arc::new(Vec::new()),
            etw_running: false,
            etw_error: String::new(),
            app_history: Vec::new(),
            sessions: Arc::new(Vec::new()),
            gpu_total: 0.0,
            disk_total: 0.0,
            net_total_bps: 0.0,
            hist_len: 0,
        }
    }
}

/// Shared control block between the UI and the sampler thread.
pub struct Ctl {
    pub interval_ms: AtomicU32,
    pub paused: AtomicBool,
    pub want_services: AtomicBool,
    pub want_conns: AtomicBool,
    pub want_gui: AtomicBool,
    pub want_gpu: AtomicBool,
    pub want_etw: AtomicBool,
    pub clear_history: AtomicBool,
    /// GPU page process introspection (runs on its own thread)
    pub intro: Arc<crate::sys::gpu::IntroShared>,
    /// Docker / WSL / HCS prober (runs on its own thread)
    pub virt: Arc<crate::sys::virt::VirtShared>,
    pub quit: AtomicBool,
    pub hwnd: AtomicU64,
    pub icon_size: AtomicU32,
    pub latest: Mutex<Option<Arc<Snapshot>>>,
    wake: (Mutex<bool>, Condvar),
}

impl Ctl {
    pub fn new(interval: u32) -> Arc<Ctl> {
        Arc::new(Ctl {
            interval_ms: AtomicU32::new(interval),
            paused: AtomicBool::new(interval == 0),
            want_services: AtomicBool::new(false),
            want_conns: AtomicBool::new(false),
            want_gui: AtomicBool::new(false),
            want_gpu: AtomicBool::new(true),
            want_etw: AtomicBool::new(true),
            clear_history: AtomicBool::new(false),
            intro: Arc::new(crate::sys::gpu::IntroShared::default()),
            virt: Arc::new(crate::sys::virt::VirtShared::default()),
            quit: AtomicBool::new(false),
            hwnd: AtomicU64::new(0),
            icon_size: AtomicU32::new(16),
            latest: Mutex::new(None),
            wake: (Mutex::new(false), Condvar::new()),
        })
    }
    pub fn wake(&self) {
        let (m, c) = &self.wake;
        *m.lock().unwrap() = true;
        c.notify_all();
    }
    fn sleep(&self, ms: u32) {
        let (m, c) = &self.wake;
        let g = m.lock().unwrap();
        let (mut g, _) = c.wait_timeout_while(g, std::time::Duration::from_millis(ms as u64), |w| !*w).unwrap();
        *g = false;
    }
    pub fn take(&self) -> Option<Arc<Snapshot>> {
        self.latest.lock().unwrap().clone()
    }
}

fn push(h: &mut Vec<f32>, v: f32) {
    if h.len() >= HIST {
        h.remove(0);
    }
    h.push(v);
}

struct PrevProc {
    create_time: u64,
    cpu_time: u64,
    io_read: u64,
    io_write: u64,
    io_other: u64,
    page_faults: u32,
    hard_faults: u32,
    ctx: u64,
    cpu_ring: [f32; 60],
    ring_idx: usize,
    ring_n: usize,
}

struct Sampler {
    ctl: Arc<Ctl>,
    pq: ProcQuery,
    cache: StaticCache,
    hcache: HandleCache,
    prev: HashMap<u32, PrevProc>,
    prev_cpu: Vec<CpuTimes>,
    prev_t: f64,
    cpu_static: Arc<CpuStatic>,
    mem_static: Arc<MemStatic>,
    cpu: CpuSnap,
    mem: MemSnap,
    pdh: Pdh,
    c_perf: usize,
    c_idle: usize,
    c_read: usize,
    c_write: usize,
    c_resp: usize,
    c_queue: usize,
    c_modified: usize,
    c_standby: [usize; 3],
    c_free: usize,
    c_pool_paged: usize,
    c_pool_np: usize,
    c_sys_code: usize,
    c_sys_drv: usize,
    c_sys_cache: usize,
    hv: HvCounters,
    virt: VirtSnap,
    c_pf: usize,
    c_hf: usize,
    gpu_pdh: Option<Pdh>,
    g_engine: usize,
    g_ded: usize,
    g_shared: usize,
    g_proc_ded: usize,
    g_proc_local: usize,
    g_proc_nonlocal: usize,
    g_proc_commit: usize,
    g_proc_shared: usize,
    gpu_mon: Option<GpuMonitor>,
    disk_static: HashMap<String, DiskStatic>,
    disks: Vec<DiskSnap>,
    net_static: Vec<NetStatic>,
    net_prev: HashMap<u64, (u64, u64)>,
    nets: Vec<NetSnap>,
    net_refresh: u32,
    gpus: Vec<GpuSnap>,
    services: Arc<Vec<Service>>,
    svc_cfg: HashMap<String, (String, u32, String, String, String)>,
    svc_tick: u32,
    conns: Arc<Vec<Conn>>,
    volumes: Arc<Vec<Volume>>,
    vol_tick: u32,
    sessions: Arc<Vec<Session>>,
    sess_tick: u32,
    seq: u64,
    app_hist: HashMap<String, AppHist>,
    seen_pids: HashSet<(u32, u64)>,
    etw_started: bool,
    etw_error: String,
    net_act: HashMap<(u32, [u8; 16], bool), (f64, f64, bool, u32)>,
    file_act: HashMap<(u32, u64), (f64, f64, f64, u32)>,
    dos_map: Vec<(String, String)>,
    tick: u64,
}

pub fn spawn(ctl: Arc<Ctl>) {
    std::thread::Builder::new()
        .name("sampler".into())
        .spawn(move || {
            unsafe { CoInitializeEx(std::ptr::null_mut(), 2) };
            let mut s = Sampler::new(ctl.clone());
            // Prime rate counters so the first visible sample already has deltas.
            s.sample(false);
            ctl.sleep(250);
            loop {
                if ctl.quit.load(Ordering::Relaxed) {
                    break;
                }
                s.sample(true);
                crate::crash::step("all was read once");
                let ms = ctl.interval_ms.load(Ordering::Relaxed).max(250);
                ctl.sleep(ms);
                while ctl.paused.load(Ordering::Relaxed) && !ctl.quit.load(Ordering::Relaxed) {
                    ctl.sleep(1000);
                    if !ctl.paused.load(Ordering::Relaxed) {
                        break;
                    }
                }
            }
            etw::stop();
        })
        .unwrap();
}

impl Sampler {
    fn new(ctl: Arc<Ctl>) -> Sampler {
        crate::crash::step("reading: processor and performance counters");
        let cpu_static = system::cpu_static();
        let n = cpu_static.logical as usize;
        let mut pdh = Pdh::new();
        let c_perf = pdh.add("\\Processor Information(_Total)\\% Processor Performance");
        let c_idle = pdh.add("\\PhysicalDisk(*)\\% Idle Time");
        let c_read = pdh.add("\\PhysicalDisk(*)\\Disk Read Bytes/sec");
        let c_write = pdh.add("\\PhysicalDisk(*)\\Disk Write Bytes/sec");
        let c_resp = pdh.add("\\PhysicalDisk(*)\\Avg. Disk sec/Transfer");
        let c_queue = pdh.add("\\PhysicalDisk(*)\\Current Disk Queue Length");
        let c_modified = pdh.add("\\Memory\\Modified Page List Bytes");
        let c_standby = [
            pdh.add("\\Memory\\Standby Cache Core Bytes"),
            pdh.add("\\Memory\\Standby Cache Normal Priority Bytes"),
            pdh.add("\\Memory\\Standby Cache Reserve Bytes"),
        ];
        let c_free = pdh.add("\\Memory\\Free & Zero Page List Bytes");
        let c_pool_paged = pdh.add("\\Memory\\Pool Paged Resident Bytes");
        let c_pool_np = pdh.add("\\Memory\\Pool Nonpaged Bytes");
        let c_sys_code = pdh.add("\\Memory\\System Code Resident Bytes");
        let c_sys_drv = pdh.add("\\Memory\\System Driver Resident Bytes");
        let c_sys_cache = pdh.add("\\Memory\\System Cache Resident Bytes");
        crate::crash::step("reading: virtualization");
        let (hypervisor, hv_vendor) = virt::hypervisor();
        let c_pf = pdh.add("\\Memory\\Page Faults/sec");
        let c_hf = pdh.add("\\Memory\\Page Reads/sec");
        let icon_size = ctl.icon_size.load(Ordering::Relaxed) as i32;
        crate::crash::step("reading: list of graphics cards");
        let gpus: Vec<GpuSnap> = hw::gpus().into_iter().enumerate().map(|(i, st)| GpuSnap { st, index: i, ..Default::default() }).collect();
        Sampler {
            pq: ProcQuery::new(),
            cache: StaticCache::new(icon_size),
            hcache: HandleCache::new(),
            prev: HashMap::new(),
            prev_cpu: system::cpu_times(n),
            prev_t: qpc_secs(),
            cpu: CpuSnap { core_hist: vec![Vec::new(); n], core_kernel_hist: vec![Vec::new(); n], ..Default::default() },
            mem: MemSnap { guest: virt::is_guest().then(GuestMem::default), ..Default::default() },
            mem_static: Arc::new(system::mem_static()),
            cpu_static: Arc::new(cpu_static),
            pdh,
            c_perf,
            c_idle,
            c_read,
            c_write,
            c_resp,
            c_queue,
            c_modified,
            c_standby,
            c_free,
            c_pool_paged,
            c_pool_np,
            c_sys_code,
            c_sys_drv,
            c_sys_cache,
            hv: HvCounters::new(n as u32),
            virt: VirtSnap { hypervisor, hv_vendor, ..Default::default() },
            c_pf,
            c_hf,
            gpu_pdh: None,
            g_engine: usize::MAX,
            g_ded: usize::MAX,
            g_shared: usize::MAX,
            g_proc_ded: usize::MAX,
            g_proc_local: usize::MAX,
            g_proc_nonlocal: usize::MAX,
            g_proc_commit: usize::MAX,
            g_proc_shared: usize::MAX,
            gpu_mon: None,
            disk_static: HashMap::new(),
            disks: Vec::new(),
            net_static: Vec::new(),
            net_prev: HashMap::new(),
            nets: Vec::new(),
            net_refresh: 0,
            gpus,
            services: Arc::new(Vec::new()),
            svc_cfg: HashMap::new(),
            svc_tick: 0,
            conns: Arc::new(Vec::new()),
            volumes: Arc::new(hw::volumes()),
            vol_tick: 0,
            sessions: Arc::new(admin::sessions()),
            sess_tick: 0,
            seq: 0,
            app_hist: HashMap::new(),
            seen_pids: HashSet::new(),
            etw_started: false,
            etw_error: String::new(),
            net_act: HashMap::new(),
            file_act: HashMap::new(),
            dos_map: hw::dos_device_map(),
            tick: 0,
            ctl,
        }
    }

    fn sample(&mut self, publish: bool) {
        self.tick += 1;
        let now = qpc_secs();
        let dt = (now - self.prev_t).max(0.05);
        self.prev_t = now;
        let ncpu = self.cpu_static.logical.max(1) as usize;

        crate::crash::step("reading: kernel events");
        // ---------------- ETW ----------------
        let want_etw = self.ctl.want_etw.load(Ordering::Relaxed);
        if want_etw && !self.etw_started {
            self.etw_started = true;
            if is_admin() {
                if let Err(e) = etw::start() {
                    self.etw_error = e;
                }
            } else {
                self.etw_error = tr!("Run as administrator to see per-file disk and per-connection network activity.").into();
            }
        } else if !want_etw && self.etw_started && etw::is_running() {
            etw::stop();
            self.etw_started = false;
        }
        let etw_on = etw::is_running();

        crate::crash::step("reading: processor");
        // ---------------- CPU ----------------
        let times = system::cpu_times(ncpu);
        let mut per_core = Vec::with_capacity(times.len());
        let mut per_core_k = Vec::with_capacity(times.len());
        let (mut tot_all, mut tot_idle, mut tot_kern, mut tot_int) = (0u64, 0u64, 0u64, 0u64);
        for (i, t) in times.iter().enumerate() {
            let p = self.prev_cpu.get(i).copied().unwrap_or(*t);
            let idle = t.idle.saturating_sub(p.idle);
            let kern = t.kernel.saturating_sub(p.kernel);
            let user = t.user.saturating_sub(p.user);
            let all = kern + user;
            let int = t.dpc.saturating_sub(p.dpc) + t.interrupt.saturating_sub(p.interrupt);
            tot_all += all;
            tot_idle += idle;
            tot_kern += kern.saturating_sub(idle);
            tot_int += int;
            let u = if all > 0 { (1.0 - idle as f64 / all as f64) * 100.0 } else { 0.0 };
            let k = if all > 0 { kern.saturating_sub(idle) as f64 / all as f64 * 100.0 } else { 0.0 };
            per_core.push(u.clamp(0.0, 100.0) as f32);
            per_core_k.push(k.clamp(0.0, 100.0) as f32);
        }
        self.prev_cpu = times;
        let total_cpu = if tot_all > 0 { ((1.0 - tot_idle as f64 / tot_all as f64) * 100.0).clamp(0.0, 100.0) as f32 } else { 0.0 };
        let kernel_cpu = if tot_all > 0 { (tot_kern as f64 / tot_all as f64 * 100.0).clamp(0.0, 100.0) as f32 } else { 0.0 };
        let interrupts = if tot_all > 0 { (tot_int as f64 / tot_all as f64 * 100.0) as f32 } else { 0.0 };

        crate::crash::step("reading: counters");
        // ---------------- PDH ----------------
        self.pdh.collect();
        let perf = self.pdh.value(self.c_perf).unwrap_or(100.0);
        let freq = self.cpu_static.base_mhz as f64 * perf / 100.0;

        crate::crash::step("reading: processes");
        // ---------------- Processes ----------------
        let raw = self.pq.query(etw_on);
        let windows = procs::enum_app_windows();
        let want_gui = self.ctl.want_gui.load(Ordering::Relaxed);
        let mut alive: HashMap<u32, u64> = HashMap::with_capacity(raw.len());
        let mut thread_map: HashMap<u32, u32> = if etw_on { HashMap::with_capacity(8192) } else { HashMap::new() };
        let mut thread_count = 0u32;
        let mut handle_count = 0u32;

        // ETW deltas
        let etw_data = if etw_on { etw::take() } else { Default::default() };
        let mut etw_disk_pid: HashMap<u32, (u64, u64)> = HashMap::new();
        let mut etw_net_pid: HashMap<u32, (u64, u64)> = HashMap::new();
        for (&(pid, _), c) in &etw_data.disk {
            let e = etw_disk_pid.entry(pid).or_default();
            e.0 += c.read;
            e.1 += c.write;
        }
        for (&(pid, _, _), c) in &etw_data.net {
            let e = etw_net_pid.entry(pid).or_default();
            e.0 += c.send;
            e.1 += c.recv;
        }

        // GPU (PDH)
        let mut gpu_pid: HashMap<u32, (f32, String)> = HashMap::new();
        let mut gpu_pid_mem: HashMap<u32, u64> = HashMap::new();
        let want_gpu = self.ctl.want_gpu.load(Ordering::Relaxed) && !self.gpus.is_empty();
        if want_gpu {
            self.sample_gpu(&mut gpu_pid, &mut gpu_pid_mem);
        }

        let mut out = Vec::with_capacity(raw.len() + 1);
        for rp in &raw {
            alive.insert(rp.pid, rp.create_time);
            thread_count += rp.threads;
            handle_count += rp.handles;
            if etw_on {
                for &t in &rp.thread_ids {
                    thread_map.insert(t, rp.pid);
                }
            }
            let st = self.cache.get(rp);
            let cpu_time = rp.user_time + rp.kernel_time;
            let io_r = rp.read_bytes;
            let io_w = rp.write_bytes;
            let io_o = rp.other_bytes;
            let (cpu, read_rate, write_rate, other_rate, pf_rate, hf_rate, ctx_rate, avg) = match self.prev.get_mut(&rp.pid) {
                Some(p) if p.create_time == rp.create_time => {
                    let d = cpu_time.saturating_sub(p.cpu_time) as f64;
                    let cpu = if rp.pid == 0 {
                        // Idle process: kernel accounting is per-CPU; normalise.
                        (d / (dt * 1e7 * ncpu as f64) * 100.0).clamp(0.0, 100.0) as f32
                    } else {
                        (d / (dt * 1e7 * ncpu as f64) * 100.0).clamp(0.0, 100.0) as f32
                    };
                    let r = (
                        cpu,
                        io_r.saturating_sub(p.io_read) as f64 / dt,
                        io_w.saturating_sub(p.io_write) as f64 / dt,
                        io_o.saturating_sub(p.io_other) as f64 / dt,
                        rp.page_faults.saturating_sub(p.page_faults) as f32 / dt as f32,
                        rp.hard_faults.saturating_sub(p.hard_faults) as f32 / dt as f32,
                        rp.ctx_switches.saturating_sub(p.ctx) as f32 / dt as f32,
                    );
                    p.cpu_ring[p.ring_idx] = cpu;
                    p.ring_idx = (p.ring_idx + 1) % 60;
                    p.ring_n = (p.ring_n + 1).min(60);
                    let avg = p.cpu_ring[..p.ring_n].iter().sum::<f32>() / p.ring_n as f32;
                    p.cpu_time = cpu_time;
                    p.io_read = io_r;
                    p.io_write = io_w;
                    p.io_other = io_o;
                    p.page_faults = rp.page_faults;
                    p.hard_faults = rp.hard_faults;
                    p.ctx = rp.ctx_switches;
                    (r.0, r.1, r.2, r.3, r.4, r.5, r.6, avg)
                }
                _ => {
                    self.prev.insert(
                        rp.pid,
                        PrevProc {
                            create_time: rp.create_time,
                            cpu_time,
                            io_read: io_r,
                            io_write: io_w,
                            io_other: io_o,
                            page_faults: rp.page_faults,
                            hard_faults: rp.hard_faults,
                            ctx: rp.ctx_switches,
                            cpu_ring: [0.0; 60],
                            ring_idx: 0,
                            ring_n: 0,
                        },
                    );
                    (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
                }
            };
            let (disk_read, disk_write) = if etw_on {
                let (r, w) = etw_disk_pid.get(&rp.pid).copied().unwrap_or_default();
                (r as f64 / dt, w as f64 / dt)
            } else {
                (read_rate, write_rate)
            };
            let (net_send, net_recv) = etw_net_pid.get(&rp.pid).map(|&(s, r)| (s as f64 / dt, r as f64 / dt)).unwrap_or_default();
            let win = windows.get(&rp.pid);
            let h = if want_gui || rp.pid > 4 { self.hcache.get(rp.pid, rp.create_time) } else { 0 };
            let (gdi, user_objs) = if want_gui { procs::gui_objects(h) } else { (0, 0) };
            let eff = rp.pid > 4 && (rp.base_prio <= 4) && procs::efficiency_mode(h);
            let status = if rp.suspended {
                Status::Suspended
            } else if win.map(|w| w.2).unwrap_or(false) {
                Status::NotResponding
            } else if eff {
                Status::Efficiency
            } else {
                Status::Running
            };
            let category = if win.is_some() && rp.session != 0 {
                Category::App
            } else if st.is_windows {
                Category::Windows
            } else {
                Category::Background
            };
            let (gpu, gpu_engine) = gpu_pid.remove(&rp.pid).unwrap_or_default();
            out.push(Proc {
                pid: rp.pid,
                ppid: rp.ppid,
                name: rp.name.clone(),
                st: st.clone(),
                create_time: rp.create_time,
                threads: rp.threads,
                handles: rp.handles,
                session: rp.session,
                base_prio: rp.base_prio,
                cpu,
                cpu_avg: avg,
                cpu_time,
                cycles: rp.cycle_time,
                ws: rp.ws,
                private_ws: rp.private_ws,
                shared_ws: rp.ws.saturating_sub(rp.private_ws),
                commit: rp.commit,
                peak_ws: rp.peak_ws,
                virt: rp.virtual_size,
                paged_pool: rp.paged_pool,
                np_pool: rp.np_pool,
                page_faults: rp.page_faults,
                pf_rate,
                hard_faults: rp.hard_faults,
                hf_rate,
                io_read: io_r,
                io_write: io_w,
                io_other: io_o,
                read_ops: rp.read_ops,
                write_ops: rp.write_ops,
                read_rate,
                write_rate,
                other_rate,
                disk_read,
                disk_write,
                net_send,
                net_recv,
                gpu,
                gpu_engine,
                gpu_mem: gpu_pid_mem.get(&rp.pid).copied().unwrap_or(0),
                gdi,
                user_objs,
                status,
                window: win.map(|w| (w.0, w.1.clone())),
                category,
                ctx_switches: rp.ctx_switches,
                ctx_rate,
            });
        }
        // System interrupts pseudo-process (DPC + ISR time), like Task Manager / Resource Monitor.
        out.push(Proc {
            pid: PID_INTERRUPTS,
            ppid: 0,
            name: tr!("System interrupts").into(),
            st: Arc::new(ProcStatic {
                description: tr!("Deferred procedure calls and interrupt service routines").into(),
                company: tr!("Microsoft Corporation").into(),
                is_windows: true,
                icon: out.iter().find(|p| p.pid == 4).map(|p| p.st.icon).unwrap_or(0),
                arch: "",
                integrity: "",
                ..Default::default()
            }),
            create_time: 0,
            threads: 0,
            handles: 0,
            session: 0,
            base_prio: 0,
            cpu: interrupts.clamp(0.0, 100.0),
            cpu_avg: interrupts,
            cpu_time: 0,
            cycles: 0,
            ws: 0,
            private_ws: 0,
            shared_ws: 0,
            commit: 0,
            peak_ws: 0,
            virt: 0,
            paged_pool: 0,
            np_pool: 0,
            page_faults: 0,
            pf_rate: 0.0,
            hard_faults: 0,
            hf_rate: 0.0,
            io_read: 0,
            io_write: 0,
            io_other: 0,
            read_ops: 0,
            write_ops: 0,
            read_rate: 0.0,
            write_rate: 0.0,
            other_rate: 0.0,
            disk_read: 0.0,
            disk_write: 0.0,
            net_send: 0.0,
            net_recv: 0.0,
            gpu: 0.0,
            gpu_engine: String::new(),
            gpu_mem: 0,
            gdi: 0,
            user_objs: 0,
            status: Status::Running,
            window: None,
            category: Category::Windows,
            ctx_switches: 0,
            ctx_rate: 0.0,
        });
        self.prev.retain(|pid, p| alive.get(pid) == Some(&p.create_time));
        self.cache.retain(&alive);
        self.hcache.retain(&alive);
        if etw_on {
            etw::set_thread_map(thread_map);
        }

        crate::crash::step("reading: app history");
        // ---------------- App history (session-wide accumulation) ----------------
        if self.ctl.clear_history.swap(false, Ordering::Relaxed) {
            self.app_hist.clear();
            self.seen_pids.clear();
        }
        for p in &out {
            if p.pid == 0 || p.pid == PID_INTERRUPTS {
                continue;
            }
            let key = p.name.to_lowercase();
            let e = self.app_hist.entry(key.clone()).or_insert_with(|| AppHist {
                key,
                name: p.st.description.clone(),
                icon: p.st.icon,
                path: p.st.path.clone(),
                cpu_time: 0,
                disk_bytes: 0,
                net_bytes: 0,
                peak_ws: 0,
                launches: 0,
                first_seen: now_100ns(),
                running: 0,
            });
            if self.seen_pids.insert((p.pid, p.create_time)) {
                e.launches += 1;
            }
            e.cpu_time += (p.cpu as f64 / 100.0 * dt * 1e7 * ncpu as f64) as u64;
            e.disk_bytes += (p.disk_rate() * dt) as u64;
            e.net_bytes += (p.net_rate() * dt) as u64;
            e.peak_ws = e.peak_ws.max(p.ws);
        }
        for e in self.app_hist.values_mut() {
            e.running = 0;
        }
        for p in &out {
            if let Some(e) = self.app_hist.get_mut(&p.name.to_lowercase()) {
                e.running += 1;
            }
        }
        if self.seen_pids.len() > 50_000 {
            self.seen_pids.retain(|(pid, ct)| alive.get(pid) == Some(ct));
        }

        // ---------------- CPU history ----------------
        self.cpu.total = total_cpu;
        self.cpu.kernel = kernel_cpu;
        self.cpu.freq_mhz = freq;
        self.cpu.interrupts = interrupts;
        push(&mut self.cpu.hist, total_cpu);
        push(&mut self.cpu.hist_kernel, kernel_cpu);
        if self.cpu.core_hist.len() != per_core.len() {
            self.cpu.core_hist = vec![Vec::new(); per_core.len()];
            self.cpu.core_kernel_hist = vec![Vec::new(); per_core.len()];
        }
        for (i, &v) in per_core.iter().enumerate() {
            push(&mut self.cpu.core_hist[i], v);
            push(&mut self.cpu.core_kernel_hist[i], per_core_k[i]);
        }
        self.cpu.per_core = per_core;
        self.cpu.per_core_kernel = per_core_k;

        crate::crash::step("reading: memory");
        // ---------------- Memory ----------------
        let md = system::mem_dyn();
        let compressed = out.iter().find(|p| p.name == "Memory Compression").map(|p| p.ws).unwrap_or(0);
        self.mem.modified = self.pdh.value(self.c_modified).unwrap_or(0.0) as u64;
        self.mem.standby = self.c_standby.iter().filter_map(|&c| self.pdh.value(c)).sum::<f64>() as u64;
        self.mem.free = self.pdh.value(self.c_free).unwrap_or(md.avail as f64) as u64;
        self.mem.page_faults = self.pdh.value(self.c_pf).unwrap_or(0.0);
        self.mem.hard_faults = self.pdh.value(self.c_hf).unwrap_or(0.0);
        self.mem.compressed = compressed;
        let all = self.mem.guest.as_ref().map_or(md.total, |g| g.max).max(md.total).max(1);
        let used_pct = md.total.saturating_sub(md.avail) as f32 / all as f32 * 100.0;
        push(&mut self.mem.hist, used_pct);
        let commit_pct = if md.commit_limit > 0 { md.commit as f32 / md.commit_limit as f32 * 100.0 } else { 0.0 };
        push(&mut self.mem.commit_hist, commit_pct);
        if let Some(g) = &mut self.mem.guest {
            let gb = |b: u64| (b as f64 / 1073741824.0) as f32;
            // Windows only counts what it has been given as its total
            g.max = self.mem_static.installed.max(md.total);
            push(&mut g.used, gb(md.total.saturating_sub(md.avail)));
            push(&mut g.commit, gb(md.commit));
            push(&mut g.host, gb(md.total));
        }
        // where "in use" memory goes, including VMs and containers no process accounts for
        let vmmem: Vec<(u32, &str, u64)> = out
            .iter()
            .filter(|p| p.name.to_ascii_lowercase().starts_with("vmmem"))
            .map(|p| (p.pid, p.name.as_str(), p.ws.max(p.private_ws)))
            .collect();
        let parts = self.hv.sample(now, &vmmem);
        let pv = |c: usize, d: u64| self.pdh.value(c).map(|v| v.max(0.0) as u64).unwrap_or(d);
        let input = virt::AcctInput {
            total: md.total,
            installed: self.mem_static.installed,
            avail: md.avail,
            standby: self.mem.standby,
            free: self.mem.free,
            modified: self.mem.modified,
            kernel_np: pv(self.c_pool_np, md.nonpaged_pool),
            kernel_paged: pv(self.c_pool_paged, 0),
            sys_code: pv(self.c_sys_code, 0),
            sys_drivers: pv(self.c_sys_drv, 0),
            sys_cache: pv(self.c_sys_cache, 0),
        };
        let plist: Vec<(&str, u64, u64)> = out.iter().filter(|p| p.pid != 0 && p.pid != PID_INTERRUPTS).map(|p| (p.name.as_str(), p.private_ws, p.ws)).collect();
        let acct = virt::account(&input, &plist, &parts);
        virt::push_hist(&mut self.virt.hist_vms, (acct.vms() as f64 / 1048576.0) as f32);
        self.virt.acct = acct;
        self.virt.parts = parts;
        self.mem.d = md;

        crate::crash::step("reading: disks");
        // ---------------- Disks ----------------
        self.sample_disks();

        crate::crash::step("reading: network");
        // ---------------- Network ----------------
        self.sample_nets(dt);

        crate::crash::step("reading: services, connections, volumes and users");
        // ---------------- Services / connections / volumes / sessions ----------------
        if self.ctl.want_services.load(Ordering::Relaxed) {
            if self.svc_tick == 0 || self.services.is_empty() {
                let mut svcs = admin::services();
                for s in svcs.iter_mut() {
                    let cfg = self.svc_cfg.entry(s.name.clone()).or_insert_with(|| admin::service_config(&s.name));
                    s.group = cfg.0.clone();
                    s.start_type = cfg.1;
                    s.path = cfg.2.clone();
                    s.account = cfg.3.clone();
                    s.description = cfg.4.clone();
                }
                self.services = Arc::new(svcs);
            }
            self.svc_tick = (self.svc_tick + 1) % 3;
        }
        if self.ctl.want_conns.load(Ordering::Relaxed) {
            self.conns = Arc::new(hw::connections());
        }
        self.vol_tick += 1;
        if self.vol_tick % 10 == 0 {
            self.volumes = Arc::new(hw::volumes());
        }
        self.sess_tick += 1;
        if self.sess_tick % 5 == 0 {
            self.sessions = Arc::new(admin::sessions());
        }

        crate::crash::step("reading: activity");
        // ---------------- ETW activity tables (decayed per-minute averages like Resource Monitor) ----------------
        let names: HashMap<u32, &str> = out.iter().map(|p| (p.pid, p.name.as_str())).collect();
        let mut net_activity = Vec::new();
        let mut file_activity = Vec::new();
        if etw_on {
            let alpha = (dt / 60.0).min(1.0);
            for v in self.net_act.values_mut() {
                v.0 *= 1.0 - alpha;
                v.1 *= 1.0 - alpha;
                v.3 += 1;
            }
            for (k, c) in &etw_data.net {
                let e = self.net_act.entry(*k).or_insert((0.0, 0.0, c.tcp, 0));
                e.0 += c.send as f64 / dt * alpha;
                e.1 += c.recv as f64 / dt * alpha;
                e.3 = 0;
            }
            let idle_limit = (60.0 / dt) as u32;
            self.net_act.retain(|_, v| v.3 < idle_limit);
            for (&(pid, addr, v6), &(s, r, tcp, _)) in &self.net_act {
                let a = if v6 { fmt_ipv6(&addr) } else { fmt_ipv4(u32::from_le_bytes([addr[0], addr[1], addr[2], addr[3]])) };
                net_activity.push(NetActivity { pid, name: names.get(&pid).unwrap_or(&"").to_string(), addr: a, send: s, recv: r, tcp });
            }
            for v in self.file_act.values_mut() {
                v.0 *= 1.0 - alpha;
                v.1 *= 1.0 - alpha;
                v.3 += 1;
            }
            let qf = etw::qpc_freq() as f64;
            for (k, c) in &etw_data.disk {
                let e = self.file_act.entry(*k).or_insert((0.0, 0.0, 0.0, 0));
                e.0 += c.read as f64 / dt * alpha;
                e.1 += c.write as f64 / dt * alpha;
                if c.ops > 0 {
                    e.2 = c.resp_ticks as f64 / c.ops as f64 / qf * 1000.0;
                }
                e.3 = 0;
            }
            self.file_act.retain(|_, v| v.3 < idle_limit);
            if self.tick % 30 == 0 {
                self.dos_map = hw::dos_device_map();
            }
            for (&(pid, fobj), &(r, w, resp, _)) in &self.file_act {
                let file = etw::file_name(fobj).map(|f| hw::nt_to_dos(&f, &self.dos_map)).unwrap_or_else(|| tf!("(file object 0x{0})", format!("{:X}", fobj)));
                let name = if pid == 0 { tr!("System").to_string() } else { names.get(&pid).unwrap_or(&"").to_string() };
                file_activity.push(FileActivity { pid, name, file, read: r, write: w, resp_ms: resp });
            }
        }

        if !publish {
            return;
        }
        self.seq += 1;
        let gpu_total = self.gpus.iter().map(|g| g.util).fold(0.0, f32::max);
        let disk_total = self.disks.iter().map(|d| d.active).fold(0.0, f32::max);
        let net_total_bps = self.nets.iter().map(|n| n.send + n.recv).sum::<f64>();
        let mut app_history: Vec<AppHist> = self.app_hist.values().cloned().collect();
        app_history.sort_by(|a, b| b.cpu_time.cmp(&a.cpu_time));
        let snap = Snapshot {
            seq: self.seq,
            interval: dt as f32,
            procs: out,
            cpu: self.cpu.clone(),
            mem: self.mem.clone(),
            disks: self.disks.clone(),
            nets: self.nets.clone(),
            gpus: self.gpus.clone(),
            virt: self.virt.clone(),
            cpu_static: self.cpu_static.clone(),
            mem_static: self.mem_static.clone(),
            uptime_ms: unsafe { GetTickCount64() },
            thread_count,
            handle_count,
            services: self.services.clone(),
            conns: self.conns.clone(),
            net_activity,
            file_activity,
            volumes: self.volumes.clone(),
            etw_running: etw_on,
            etw_error: if etw_on { String::new() } else if self.etw_error.is_empty() { etw::error() } else { self.etw_error.clone() },
            app_history,
            sessions: self.sessions.clone(),
            gpu_total,
            disk_total,
            net_total_bps,
            hist_len: self.cpu.hist.len(),
        };
        *self.ctl.latest.lock().unwrap() = Some(Arc::new(snap));
        let hwnd = self.ctl.hwnd.load(Ordering::Relaxed) as HWND;
        if hwnd != 0 {
            unsafe { PostMessageW(hwnd, WM_APP_SNAPSHOT, 0, 0) };
        }
    }

    fn sample_disks(&mut self) {
        let mut idle: Vec<(String, f64)> = Vec::new();
        self.pdh.array(self.c_idle, |n, v| idle.push((n.to_string(), v)));
        let mut read: HashMap<String, f64> = HashMap::new();
        self.pdh.array(self.c_read, |n, v| {
            read.insert(n.to_string(), v);
        });
        let mut write: HashMap<String, f64> = HashMap::new();
        self.pdh.array(self.c_write, |n, v| {
            write.insert(n.to_string(), v);
        });
        let mut resp: HashMap<String, f64> = HashMap::new();
        self.pdh.array(self.c_resp, |n, v| {
            resp.insert(n.to_string(), v);
        });
        let mut queue: HashMap<String, f64> = HashMap::new();
        self.pdh.array(self.c_queue, |n, v| {
            queue.insert(n.to_string(), v);
        });
        let mut new_disks = Vec::new();
        idle.sort_by_key(|(n, _)| n.split_whitespace().next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(999));
        for (name, idle_v) in idle {
            if name == "_Total" {
                continue;
            }
            let mut it = name.splitn(2, ' ');
            let Some(idx) = it.next().and_then(|x| x.parse::<u32>().ok()) else { continue };
            let letters = it.next().unwrap_or("").to_string();
            let st = self.disk_static.entry(name.clone()).or_insert_with(|| hw::disk_static(idx, &letters)).clone();
            let mut d = self.disks.iter().find(|d| d.st.index == idx && d.st.letters == st.letters).cloned().unwrap_or_default();
            d.st = st;
            d.active = (100.0 - idle_v).clamp(0.0, 100.0) as f32;
            d.read = read.get(&name).copied().unwrap_or(0.0);
            d.write = write.get(&name).copied().unwrap_or(0.0);
            d.resp_ms = resp.get(&name).copied().unwrap_or(0.0) * 1000.0;
            d.queue = queue.get(&name).copied().unwrap_or(0.0);
            push(&mut d.hist, d.active);
            push(&mut d.hist_read, d.read as f32);
            push(&mut d.hist_write, d.write as f32);
            new_disks.push(d);
        }
        self.disks = new_disks;
    }

    fn sample_nets(&mut self, dt: f64) {
        if self.net_refresh == 0 || self.net_static.is_empty() {
            let adapters = hw::net_adapters();
            self.net_static = adapters.iter().map(|(s, _)| s.clone()).collect();
            for (_, c) in &adapters {
                self.net_prev.entry(c.luid).or_insert((c.in_octets, c.out_octets));
            }
        }
        self.net_refresh = (self.net_refresh + 1) % 10;
        let counters = hw::net_counters();
        let mut new_nets = Vec::new();
        for st in &self.net_static {
            let Some(c) = counters.iter().find(|c| c.luid == st.luid) else { continue };
            let prev = self.net_prev.get(&st.luid).copied().unwrap_or((c.in_octets, c.out_octets));
            let recv = c.in_octets.saturating_sub(prev.0) as f64 * 8.0 / dt;
            let send = c.out_octets.saturating_sub(prev.1) as f64 * 8.0 / dt;
            self.net_prev.insert(st.luid, (c.in_octets, c.out_octets));
            let mut n = self.nets.iter().find(|n| n.st.luid == st.luid).cloned().unwrap_or_default();
            n.st = st.clone();
            n.send = send;
            n.recv = recv;
            n.total_sent = c.out_octets;
            n.total_recv = c.in_octets;
            push(&mut n.hist_send, send as f32);
            push(&mut n.hist_recv, recv as f32);
            new_nets.push(n);
        }
        self.nets = new_nets;
    }

    fn sample_gpu(&mut self, gpu_pid: &mut HashMap<u32, (f32, String)>, gpu_pid_mem: &mut HashMap<u32, u64>) {
        if self.gpu_pdh.is_none() {
            crate::crash::step("reading: counters of the graphics card");
            let mut p = Pdh::new();
            self.g_engine = p.add("\\GPU Engine(*)\\Utilization Percentage");
            self.g_ded = p.add("\\GPU Adapter Memory(*)\\Dedicated Usage");
            self.g_shared = p.add("\\GPU Adapter Memory(*)\\Shared Usage");
            self.g_proc_ded = p.add("\\GPU Process Memory(*)\\Dedicated Usage");
            self.g_proc_shared = p.add("\\GPU Process Memory(*)\\Shared Usage");
            self.g_proc_local = p.add("\\GPU Process Memory(*)\\Local Usage");
            self.g_proc_nonlocal = p.add("\\GPU Process Memory(*)\\Non Local Usage");
            self.g_proc_commit = p.add("\\GPU Process Memory(*)\\Total Committed");
            p.collect();
            self.gpu_pdh = Some(p);
            let adapters: Vec<(u64, u32, String)> = self.gpus.iter().map(|g| (g.st.luid, g.st.vendor_id, g.st.name.clone())).collect();
            let mon = GpuMonitor::new(&adapters);
            for g in self.gpus.iter_mut() {
                g.info = mon.info(g.st.luid);
            }
            self.gpu_mon = Some(mon);
            crate::crash::step("reading: use of the graphics card");
        }
        let p = self.gpu_pdh.as_mut().unwrap();
        p.collect();
        // (luid, engtype) -> summed utilisation; (pid, luid, engtype) -> utilisation
        let mut eng: HashMap<(u64, String), f64> = HashMap::new();
        let mut per_pid: HashMap<(u32, u64, String), f64> = HashMap::new();
        p.array(self.g_engine, |name, v| {
            let (pid, luid, et) = hw::parse_gpu_instance(name);
            let et = et.unwrap_or(tr!("Other")).to_string();
            *eng.entry((luid, et.clone())).or_default() += v;
            if let Some(pid) = pid {
                *per_pid.entry((pid, luid, et)).or_default() += v;
            }
        });
        let mut ded: HashMap<u64, f64> = HashMap::new();
        p.array(self.g_ded, |name, v| {
            let (_, luid, _) = hw::parse_gpu_instance(name);
            *ded.entry(luid).or_default() += v;
        });
        let mut shared: HashMap<u64, f64> = HashMap::new();
        p.array(self.g_shared, |name, v| {
            let (_, luid, _) = hw::parse_gpu_instance(name);
            *shared.entry(luid).or_default() += v;
        });
        // (pid, luid) -> process detail
        let mut gp: HashMap<(u32, u64), GpuProc> = HashMap::new();
        p.array(self.g_proc_ded, |name, v| {
            let (pid, luid, _) = hw::parse_gpu_instance(name);
            if let Some(pid) = pid {
                *gpu_pid_mem.entry(pid).or_default() += v as u64;
                gp.entry((pid, luid)).or_insert_with(|| GpuProc { pid, ..Default::default() }).dedicated += v as u64;
            }
        });
        let mut add_mem = |idx: usize, p: &mut Pdh, which: u8| {
            p.array(idx, |name, v| {
                let (pid, luid, _) = hw::parse_gpu_instance(name);
                if let Some(pid) = pid {
                    let e = gp.entry((pid, luid)).or_insert_with(|| GpuProc { pid, ..Default::default() });
                    let v = v.max(0.0) as u64;
                    match which {
                        0 => e.shared += v,
                        1 => e.local = Some(e.local.unwrap_or(0) + v),
                        2 => e.nonlocal = Some(e.nonlocal.unwrap_or(0) + v),
                        _ => e.committed = Some(e.committed.unwrap_or(0) + v),
                    }
                }
            });
        };
        add_mem(self.g_proc_shared, p, 0);
        add_mem(self.g_proc_local, p, 1);
        add_mem(self.g_proc_nonlocal, p, 2);
        add_mem(self.g_proc_commit, p, 3);
        for ((pid, luid, et), v) in per_pid.iter() {
            let e = gp.entry((*pid, *luid)).or_insert_with(|| GpuProc { pid: *pid, ..Default::default() });
            e.eng[eng_class(et)] += (*v).min(100.0) as f32;
        }
        for e in gp.values_mut() {
            for x in e.eng.iter_mut() {
                *x = x.min(100.0);
            }
            e.util = e.eng.iter().copied().fold(0.0, f32::max);
        }
        let luid_index: HashMap<u64, usize> = self.gpus.iter().map(|g| (g.st.luid, g.index)).collect();
        for ((pid, luid, et), v) in per_pid {
            let v = v.min(100.0) as f32;
            let e = gpu_pid.entry(pid).or_insert((0.0, String::new()));
            if v > e.0 {
                let gi = luid_index.get(&luid).copied().unwrap_or(0);
                *e = (v, format!("GPU {} - {}", gi, et));
            }
        }
        for g in self.gpus.iter_mut() {
            let mut engines: Vec<(String, f32)> = eng.iter().filter(|((l, _), _)| *l == g.st.luid).map(|((_, et), v)| (et.clone(), (*v).min(100.0) as f32)).collect();
            engines.sort_by(|a, b| {
                let rank = |s: &str| match s {
                    "3D" => 0,
                    "Copy" => 1,
                    "VideoEncode" => 2,
                    "VideoDecode" => 3,
                    _ => 4,
                };
                rank(&a.0).cmp(&rank(&b.0)).then(a.0.cmp(&b.0))
            });
            let mut new_eng = Vec::new();
            for (name, v) in engines {
                let mut e = g.engines.iter().find(|e| e.name == name).cloned().unwrap_or(GpuEngine { name: name.clone(), util: 0.0, hist: Vec::new() });
                e.util = v;
                push(&mut e.hist, v);
                new_eng.push(e);
            }
            g.engines = new_eng;
            g.util = g.engines.iter().map(|e| e.util).fold(0.0, f32::max);
            g.dedicated_used = ded.get(&g.st.luid).copied().unwrap_or(0.0) as u64;
            g.shared_used = shared.get(&g.st.luid).copied().unwrap_or(0.0) as u64;
            push(&mut g.hist, g.util);
            let dp = if g.st.dedicated > 0 { g.dedicated_used as f32 / g.st.dedicated as f32 * 100.0 } else { 0.0 };
            push(&mut g.hist_dedicated, dp);
            let sp = if g.st.shared > 0 { g.shared_used as f32 / g.st.shared as f32 * 100.0 } else { 0.0 };
            push(&mut g.hist_shared, sp);
            // vendor telemetry
            if let Some(mon) = self.gpu_mon.as_mut() {
                g.tel = mon.sample(g.st.luid);
            }
            let t = &g.tel;
            let nan = f32::NAN;
            let h = &mut g.tel_hist;
            push(&mut h.clock, t.clock_sm.or(t.clock_gfx).map(|v| v as f32).unwrap_or(nan));
            push(&mut h.mem_act, t.util_mem.unwrap_or(nan));
            push(&mut h.temp, t.temp.unwrap_or(nan));
            push(&mut h.power, t.power_w.or(t.power_pct).unwrap_or(nan));
            push(&mut h.enc, t.enc.unwrap_or(nan));
            push(&mut h.dec, t.dec.unwrap_or(nan));
            push(&mut h.pcie_rx, t.pcie_rx.map(|v| v as f32).unwrap_or(nan));
            push(&mut h.pcie_tx, t.pcie_tx.map(|v| v as f32).unwrap_or(nan));
            push(&mut h.fan, t.fan_pct.or(t.fan_rpm.map(|r| r as f32)).unwrap_or(nan));
            // processes on this adapter
            let mut procs: Vec<GpuProc> = gp.iter().filter(|((_, l), _)| *l == g.st.luid).map(|(_, v)| v.clone()).collect();
            for (pid, mem) in g.tel.nv_compute.iter() {
                if let Some(p) = procs.iter_mut().find(|p| p.pid == *pid) {
                    p.nv_ctx = "CUDA";
                    p.nv_mem = *mem;
                }
            }
            for (pid, mem) in g.tel.nv_graphics.iter() {
                if let Some(p) = procs.iter_mut().find(|p| p.pid == *pid) {
                    p.nv_ctx = if p.nv_ctx == "CUDA" { "CUDA + graphics" } else { "graphics" };
                    if p.nv_mem.is_none() {
                        p.nv_mem = *mem;
                    }
                }
            }
            g.procs = procs;
        }
    }
}
