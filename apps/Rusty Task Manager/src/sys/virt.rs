//! Virtual machines and containers.
//!
//! Memory that VMs and containers occupy is easy to miss: Hyper-V VMs with physically backed RAM
//! (Docker Desktop's Hyper-V backend, classic Hyper-V VMs) are owned by no process at all, and
//! WSL 2 / Docker-on-WSL / Windows Sandbox guest memory is charged to minimal "vmmem" processes
//! that Task Manager's Processes tab hides. This module finds all of it:
//!
//! * process classification (vmmem, vmwp, wslservice, Docker Desktop, VMware, VirtualBox, QEMU, ...)
//! * Hyper-V partition counters (`Hyper-V VM Vid Partition`, Dynamic Memory, hypervisor run time)
//! * a whole-system memory accounting ("where is my RAM?")
//! * a background prober: Docker / Podman engines over their named pipes (containers, memory,
//!   CPU, network, block I/O), WSL distributions (running state, per-distro memory and the guest
//!   kernel's view of memory incl. page cache), `.wslconfig`, and the Host Compute Service.
use crate::ffi::*;
use crate::sys::gpu::Json;
use crate::sys::hw::Pdh;
use crate::util::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const WM_APP_VIRT: u32 = 0x8000 + 5;

// ---------------------------------------------------------------------------------------------
// Process classification
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmRole {
    pub platform: &'static str,
    pub role: &'static str,
    /// the process' memory and CPU *are* the guest's (vmmem, vmware-vmx, VirtualBoxVM, qemu)
    pub guest: bool,
}

const ROLES: [(&str, &str, &str, bool); 48] = [
    ("vmmemwsl", "WSL 2", "WSL 2 VM memory & CPU", true),
    ("vmmem", "Hyper-V", "VM memory & CPU", true),
    ("vmwp", "Hyper-V", "VM worker process", false),
    ("vmcompute", "Hyper-V", "Host Compute Service", false),
    ("vmms", "Hyper-V", "Virtual Machine Management", false),
    ("vmconnect", "Hyper-V", "VM connection", false),
    ("wslservice", "WSL 2", "WSL service", false),
    ("wslhost", "WSL 2", "WSL host", false),
    ("wslrelay", "WSL 2", "WSL port relay", false),
    ("wsl", "WSL 2", "WSL launcher", false),
    ("wslg", "WSL 2", "WSLg", false),
    ("docker desktop", "Docker", "Docker Desktop", false),
    ("com.docker.backend", "Docker", "Docker Desktop backend", false),
    ("com.docker.build", "Docker", "Docker build", false),
    ("com.docker.dev-envs", "Docker", "Docker dev environments", false),
    ("com.docker.extensions", "Docker", "Docker extensions", false),
    ("com.docker.proxy", "Docker", "Docker proxy", false),
    ("com.docker.service", "Docker", "Docker service", false),
    ("dockerd", "Docker", "Docker engine (Windows containers)", false),
    ("docker", "Docker", "Docker CLI", false),
    ("docker-compose", "Docker", "Docker Compose", false),
    ("vpnkit", "Docker", "Docker networking", false),
    ("containerd", "Containers", "containerd", false),
    ("vmware-vmx", "VMware", "VMware virtual machine", true),
    ("vmware", "VMware", "VMware Workstation", false),
    ("vmplayer", "VMware", "VMware Player", false),
    ("vmware-authd", "VMware", "VMware authorization", false),
    ("vmnat", "VMware", "VMware NAT", false),
    ("vmnetdhcp", "VMware", "VMware DHCP", false),
    ("vmware-usbarbitrator64", "VMware", "VMware USB arbitrator", false),
    ("virtualboxvm", "VirtualBox", "VirtualBox virtual machine", true),
    ("vboxheadless", "VirtualBox", "VirtualBox headless VM", true),
    ("virtualbox", "VirtualBox", "VirtualBox Manager", false),
    ("vboxsvc", "VirtualBox", "VirtualBox service", false),
    ("vboxsds", "VirtualBox", "VirtualBox system service", false),
    ("windowssandbox", "Windows Sandbox", "Windows Sandbox", false),
    ("windowssandboxclient", "Windows Sandbox", "Windows Sandbox client", false),
    ("windowssandboxremotesession", "Windows Sandbox", "Windows Sandbox session", false),
    ("windowssandboxserver", "Windows Sandbox", "Windows Sandbox server", false),
    ("wsaclient", "WSA", "Windows Subsystem for Android", false),
    ("wsaservice", "WSA", "Windows Subsystem for Android service", false),
    ("podman", "Podman", "Podman", false),
    ("podman desktop", "Podman", "Podman Desktop", false),
    ("gvproxy", "Podman", "Podman networking", false),
    ("win-sshproxy", "Podman", "Podman SSH proxy", false),
    ("rancher desktop", "Rancher Desktop", "Rancher Desktop", false),
    ("multipassd", "Multipass", "Multipass daemon", false),
    ("limactl", "Lima", "Lima", false),
];

/// Classify a process by image name ("vmmem", "vmwp.exe", "Docker Desktop.exe", ...).
pub fn vm_role(name: &str) -> Option<VmRole> {
    let n = name.to_ascii_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    if n.starts_with("qemu-system") {
        return Some(VmRole { platform: "QEMU", role: tr!("QEMU virtual machine"), guest: true });
    }
    ROLES.iter().find(|r| r.0 == n).map(|r| VmRole { platform: r.1, role: r.2, guest: r.3 })
}

/// Platform shown for a Hyper-V partition, from its counter instance name.
pub fn partition_platform(name: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    if n.contains("wsl") {
        "WSL 2"
    } else if n.contains("docker") {
        tr!("Docker Desktop")
    } else if n.contains("sandbox") {
        tr!("Windows Sandbox")
    } else if n.contains("wsa") || n.contains("android") {
        "WSA"
    } else if n.contains("podman") {
        "Podman"
    } else {
        "Hyper-V"
    }
}

/// (hypervisor present, vendor signature) via CPUID.
pub fn hypervisor() -> (bool, String) {
    #[cfg(target_arch = "x86_64")]
    #[allow(unused_unsafe)]
    unsafe {
        use std::arch::x86_64::__cpuid;
        let l1 = __cpuid(1);
        if l1.ecx & (1 << 31) == 0 {
            return (false, String::new());
        }
        let v = __cpuid(0x4000_0000);
        let mut b = Vec::with_capacity(12);
        for r in [v.ebx, v.ecx, v.edx] {
            b.extend_from_slice(&r.to_le_bytes());
        }
        let sig = String::from_utf8_lossy(&b).trim_matches(char::from(0)).trim().to_string();
        let name = match sig.as_str() {
            "Microsoft Hv" => tr!("Microsoft Hyper-V").to_string(),
            "VMwareVMware" => "VMware".to_string(),
            "KVMKVMKVM" => "KVM".to_string(),
            "VBoxVBoxVBox" => "VirtualBox".to_string(),
            "XenVMMXenVMM" => "Xen".to_string(),
            _ => sig,
        };
        return (true, name);
    }
    #[allow(unreachable_code)]
    (false, String::new())
}

/// Is this Windows itself a virtual machine? A PC with Hyper-V turned on also reports a hypervisor,
/// but its Windows is the root partition, the only one that may create others.
pub fn is_guest() -> bool {
    #[cfg(target_arch = "x86_64")]
    #[allow(unused_unsafe)]
    unsafe {
        use std::arch::x86_64::__cpuid;
        let (present, vendor) = hypervisor();
        // CPUID 0x40000003 EBX bit 0: CreatePartitions
        return present && (vendor != "Microsoft Hyper-V" || __cpuid(0x4000_0003).ebx & 1 == 0);
    }
    #[allow(unreachable_code)]
    false
}

// ---------------------------------------------------------------------------------------------
// Hyper-V partitions (PDH)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Partition {
    pub name: String,
    pub platform: &'static str,
    /// physical pages allocated to the partition by the VID driver
    pub bytes: u64,
    pub remote_bytes: u64,
    /// VA-backed partitions (WSL 2, Sandbox, Docker's utility VMs): the VID counter reports the
    /// guest's whole address space; what is really resident is the vmmem process's working set.
    pub resident: Option<u64>,
    pub owner_pid: u32,
    /// Dynamic Memory: current physical memory / guest visible memory / pressure
    pub dm_phys: Option<u64>,
    pub dm_visible: Option<u64>,
    pub pressure: Option<f32>,
    /// share of the host's logical processors (0..100)
    pub cpu: Option<f32>,
    pub vps: u32,
    pub hist_mem: Vec<f32>,
    pub hist_cpu: Vec<f32>,
}

impl Partition {
    /// host RAM the partition really holds
    pub fn mem(&self) -> u64 {
        self.resident.unwrap_or(self.bytes)
    }
}

pub struct HvCounters {
    pdh: Option<Pdh>,
    vid: usize,
    vid_remote: usize,
    dm_phys: usize,
    dm_vis: usize,
    dm_press: usize,
    vp: usize,
    retry_at: f64,
    logical: u32,
    hist: HashMap<String, (Vec<f32>, Vec<f32>)>,
}

impl HvCounters {
    pub fn new(logical: u32) -> Self {
        HvCounters { pdh: None, vid: usize::MAX, vid_remote: usize::MAX, dm_phys: usize::MAX, dm_vis: usize::MAX, dm_press: usize::MAX, vp: usize::MAX, retry_at: 0.0, logical: logical.max(1), hist: HashMap::new() }
    }

    fn build(&mut self) {
        let mut p = Pdh::new();
        self.vid = p.add("\\Hyper-V VM Vid Partition(*)\\Physical Pages Allocated");
        self.vid_remote = p.add("\\Hyper-V VM Vid Partition(*)\\Remote Physical Pages");
        self.dm_phys = p.add("\\Hyper-V Dynamic Memory VM(*)\\Physical Memory");
        self.dm_vis = p.add("\\Hyper-V Dynamic Memory VM(*)\\Guest Visible Physical Memory");
        self.dm_press = p.add("\\Hyper-V Dynamic Memory VM(*)\\Current Pressure");
        self.vp = p.add("\\Hyper-V Hypervisor Virtual Processor(*)\\% Total Run Time");
        p.collect();
        self.pdh = Some(p);
    }

    /// Partitions currently known to the VID driver. The counter objects only exist while the
    /// hypervisor runs, so a missing object is retried every 30 s (WSL may start later).
    /// `vmmem` = (pid, image name, working set) of the vmmem-style processes that back
    /// VA-backed partitions.
    pub fn sample(&mut self, now: f64, vmmem: &[(u32, &str, u64)]) -> Vec<Partition> {
        if self.vid == usize::MAX && now >= self.retry_at {
            self.retry_at = now + 30.0;
            self.build();
        }
        let Some(p) = self.pdh.as_mut() else { return Vec::new() };
        if self.vid == usize::MAX {
            return Vec::new();
        }
        p.collect();
        let mut parts: Vec<Partition> = Vec::new();
        let mut idx: HashMap<String, usize> = HashMap::new();
        let mut get = |parts: &mut Vec<Partition>, name: &str| -> usize {
            *idx.entry(name.to_string()).or_insert_with(|| {
                parts.push(Partition { name: name.to_string(), platform: partition_platform(name), ..Default::default() });
                parts.len() - 1
            })
        };
        let mut rows: Vec<(String, f64)> = Vec::new();
        p.array(self.vid, |n, v| rows.push((n.to_string(), v)));
        for (n, v) in rows.drain(..) {
            if n.is_empty() || n.eq_ignore_ascii_case("_total") {
                continue;
            }
            let i = get(&mut parts, &n);
            parts[i].bytes = (v.max(0.0) as u64) * 4096;
        }
        p.array(self.vid_remote, |n, v| rows.push((n.to_string(), v)));
        for (n, v) in rows.drain(..) {
            if let Some(pp) = parts.iter_mut().find(|x| x.name == n) {
                pp.remote_bytes = (v.max(0.0) as u64) * 4096;
            }
        }
        for (c, which) in [(self.dm_phys, 0), (self.dm_vis, 1), (self.dm_press, 2)] {
            p.array(c, |n, v| rows.push((n.to_string(), v)));
            for (n, v) in rows.drain(..) {
                // an object with no instances can come back as one nameless instance
                if n.is_empty() || n.eq_ignore_ascii_case("_total") {
                    continue;
                }
                let i = get(&mut parts, &n);
                match which {
                    0 => parts[i].dm_phys = Some((v.max(0.0) as u64) << 20),
                    1 => parts[i].dm_visible = Some((v.max(0.0) as u64) << 20),
                    _ => parts[i].pressure = Some(v as f32),
                }
            }
        }
        // "VMName:Hv VP 0" -> VMName
        let mut cpu: HashMap<String, (f64, u32)> = HashMap::new();
        p.array(self.vp, |n, v| {
            if let Some((vm, _)) = n.rsplit_once(":hv vp").or_else(|| n.rsplit_once(":Hv VP")) {
                let e = cpu.entry(vm.to_string()).or_default();
                e.0 += v;
                e.1 += 1;
            }
        });
        for (vm, (sum, n)) in cpu {
            if let Some(pp) = parts.iter_mut().find(|x| x.name.eq_ignore_ascii_case(&vm)) {
                pp.cpu = Some((sum / self.logical as f64).min(100.0) as f32);
                pp.vps = n;
            }
        }
        // Dynamic-memory-only instances (no VID entry) use their physical memory as size
        for pp in parts.iter_mut() {
            if pp.bytes == 0 {
                pp.bytes = pp.dm_phys.unwrap_or(0);
            }
        }
        parts.retain(|p| p.bytes > 0 || p.cpu.unwrap_or(0.0) > 0.0);
        // Pair each vmmem process with a VA-backed partition. Their counters report the full
        // guest size (>= resident), so claim the largest partitions first, vmmemWSL before others.
        parts.sort_by(|a, b| b.bytes.cmp(&a.bytes));
        let mut vm: Vec<&(u32, &str, u64)> = vmmem.iter().collect();
        vm.sort_by_key(|(_, n, ws)| (!n.eq_ignore_ascii_case("vmmemWSL"), std::cmp::Reverse(*ws)));
        for &&(pid, name, ws) in vm.iter() {
            let pick = parts.iter().position(|p| p.resident.is_none() && p.bytes + (64 << 20) >= ws).or_else(|| parts.iter().position(|p| p.resident.is_none()));
            if let Some(i) = pick {
                parts[i].resident = Some(ws);
                parts[i].owner_pid = pid;
                if name.eq_ignore_ascii_case("vmmemWSL") {
                    parts[i].platform = "WSL 2";
                }
            }
        }
        let live: Vec<String> = parts.iter().map(|p| p.name.clone()).collect();
        self.hist.retain(|k, _| live.contains(k));
        for pp in parts.iter_mut() {
            let h = self.hist.entry(pp.name.clone()).or_default();
            push_hist(&mut h.0, (pp.resident.unwrap_or(pp.bytes) as f64 / 1048576.0) as f32);
            push_hist(&mut h.1, pp.cpu.unwrap_or(f32::NAN));
            pp.hist_mem = h.0.clone();
            pp.hist_cpu = h.1.clone();
        }
        parts.sort_by(|a, b| b.mem().cmp(&a.mem()));
        parts
    }
}

pub fn push_hist(h: &mut Vec<f32>, v: f32) {
    if h.len() >= crate::sampler::HIST {
        h.remove(0);
    }
    h.push(v);
}

// ---------------------------------------------------------------------------------------------
// Memory accounting
// ---------------------------------------------------------------------------------------------

/// Where physical memory "in use" goes. Every field is bytes.
#[derive(Clone, Debug, Default)]
pub struct MemAcct {
    pub total: u64,
    pub installed: u64,
    pub in_use: u64,
    /// private working sets of ordinary processes (what the Processes tab's Memory column sums)
    pub procs_private: u64,
    pub proc_count: usize,
    /// working sets of processes that *are* guest memory (vmmem, vmware-vmx, VirtualBoxVM, qemu)
    pub vm_procs: u64,
    /// VM memory owned by no process (physically backed Hyper-V partitions)
    pub vm_hidden: u64,
    pub compression: u64,
    pub kernel_np: u64,
    pub kernel_paged: u64,
    pub sys_code: u64,
    pub sys_drivers: u64,
    pub sys_cache: u64,
    pub modified: u64,
    /// shared pages (DLLs, mapped files), page tables, kernel stacks, driver-locked memory
    pub other: u64,
    pub standby: u64,
    pub free: u64,
}

impl MemAcct {
    pub fn kernel(&self) -> u64 {
        self.kernel_np + self.kernel_paged + self.sys_code + self.sys_drivers
    }
    pub fn vms(&self) -> u64 {
        self.vm_procs + self.vm_hidden
    }
    pub fn hardware_reserved(&self) -> u64 {
        self.installed.saturating_sub(self.total)
    }
}

pub struct AcctInput {
    pub total: u64,
    pub installed: u64,
    pub avail: u64,
    pub standby: u64,
    pub free: u64,
    pub modified: u64,
    pub kernel_np: u64,
    pub kernel_paged: u64,
    pub sys_code: u64,
    pub sys_drivers: u64,
    pub sys_cache: u64,
}

/// `procs` = (image name, private WS, WS). `parts` = Hyper-V partitions.
pub fn account(i: &AcctInput, procs: &[(&str, u64, u64)], parts: &[Partition]) -> MemAcct {
    let mut a = MemAcct {
        total: i.total,
        installed: i.installed.max(i.total),
        in_use: i.total.saturating_sub(i.avail),
        kernel_np: i.kernel_np,
        kernel_paged: i.kernel_paged,
        sys_code: i.sys_code,
        sys_drivers: i.sys_drivers,
        sys_cache: i.sys_cache,
        modified: i.modified,
        standby: i.standby,
        free: i.free,
        ..Default::default()
    };
    for &(name, private, ws) in procs {
        if name == "Memory Compression" {
            a.compression += ws;
            continue;
        }
        match vm_role(name) {
            Some(r) if r.guest => {
                a.vm_procs += ws.max(private);
            }
            _ => {
                a.procs_private += private;
                a.proc_count += 1;
            }
        }
    }
    // VA-backed partitions already show up as vmmem working sets; only physically backed
    // partitions (classic Hyper-V VMs, owned by no process) are invisible.
    let hidden: u64 = parts.iter().filter(|p| p.resident.is_none()).map(|p| p.bytes).sum();
    let known = a.procs_private + a.vm_procs + a.compression + a.kernel() + a.sys_cache + a.modified;
    let rest = a.in_use.saturating_sub(known);
    a.vm_hidden = hidden.min(rest);
    a.other = rest - a.vm_hidden;
    a
}

// ---------------------------------------------------------------------------------------------
// Prober (Docker / Podman, WSL, HCS) — background thread
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Engine {
    pub pipe: String,
    pub id: String,
    pub name: String,
    pub product: String,
    pub version: String,
    pub os: String,
    pub os_type: String,
    pub kernel: String,
    pub mem_total: u64,
    pub ncpu: u32,
    pub containers: u32,
    pub running: u32,
    pub images: u32,
    pub wsl: bool,
    pub error: String,
}

#[derive(Clone, Debug, Default)]
pub struct Container {
    pub engine: usize,
    pub id: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub project: String,
    pub ports: String,
    pub created: i64,
    pub mem: u64,
    pub mem_limit: u64,
    pub cpu: Option<f32>,
    pub net_rx: f64,
    pub net_tx: f64,
    pub blk_r: f64,
    pub blk_w: f64,
    pub pids: u32,
    pub hist_mem: Vec<f32>,
    pub hist_cpu: Vec<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Distro {
    pub name: String,
    pub version: u32,
    pub default: bool,
    pub running: bool,
    pub rss: u64,
    pub nprocs: u32,
    /// (pid, rss bytes, name), largest first
    pub top: Vec<(u32, u64, String)>,
    pub probed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GuestMem {
    pub total: u64,
    pub free: u64,
    pub avail: u64,
    pub cached: u64,
    pub buffers: u64,
    pub shmem: u64,
    pub swap_total: u64,
    pub swap_free: u64,
}

impl GuestMem {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.avail)
    }
    pub fn cache(&self) -> u64 {
        (self.cached + self.buffers).saturating_sub(self.shmem)
    }
}

#[derive(Clone, Debug, Default)]
pub struct WslConfig {
    pub exists: bool,
    pub memory: String,
    pub processors: String,
    pub swap: String,
    pub reclaim: String,
    pub sparse: String,
    pub networking: String,
}

#[derive(Clone, Debug, Default)]
pub struct HcsSystem {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub kind: String,
    pub state: String,
    pub os: String,
    pub mem_commit: Option<u64>,
    pub mem_ws: Option<u64>,
    pub cpu: Option<f32>,
    pub uptime_100ns: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct VirtProbe {
    pub engines: Vec<Engine>,
    pub containers: Vec<Container>,
    pub docker_error: String,
    pub wsl_installed: bool,
    pub distros: Vec<Distro>,
    pub guest: Option<GuestMem>,
    pub guest_hist: Vec<f32>,
    pub wslcfg: WslConfig,
    pub wsl_error: String,
    pub hcs: Vec<HcsSystem>,
    pub hcs_error: String,
    pub updated: u64,
}

#[derive(Clone, Debug)]
pub enum VirtAction {
    /// (engine pipe, container id, verb: stop | start | restart | pause | unpause | kill)
    Container(String, String, &'static str),
    WslTerminate(String),
    WslShutdown,
}

#[derive(Default)]
pub struct VirtShared {
    /// prober runs at all (Virtualization or Processes page visible)
    pub active: AtomicBool,
    /// Virtualization page visible: fast cadence and in-guest probing
    pub fast: AtomicBool,
    /// allowed to run a read-only shell command inside running WSL distributions
    pub probe_guests: AtomicBool,
    pub logical: AtomicU32,
    pub results: Mutex<Arc<VirtProbe>>,
    pub actions: Mutex<Vec<VirtAction>>,
    pub action_result: Mutex<Option<String>>,
    pub hwnd: AtomicU64,
    pub quit: AtomicBool,
}

// ---- raw kernel32 bits used only here
#[repr(C)]
struct StartupInfoW {
    cb: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    xsize: u32,
    ysize: u32,
    xchars: u32,
    ychars: u32,
    fill: u32,
    flags: u32,
    show: u16,
    cb_reserved2: u16,
    reserved2: *mut u8,
    std_in: HANDLE,
    std_out: HANDLE,
    std_err: HANDLE,
}

#[repr(C)]
#[derive(Default)]
struct ProcessInformation {
    process: HANDLE,
    thread: HANDLE,
    pid: u32,
    tid: u32,
}

#[repr(C)]
struct SecurityAttributes {
    len: u32,
    sd: *mut c_void,
    inherit: BOOL,
}

#[repr(C)]
struct FindDataW {
    attrs: u32,
    t: [u32; 6],
    size_hi: u32,
    size_lo: u32,
    r0: u32,
    r1: u32,
    name: [u16; 260],
    alt: [u16; 14],
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreatePipe(r: *mut HANDLE, w: *mut HANDLE, sa: *mut SecurityAttributes, size: u32) -> BOOL;
    fn SetHandleInformation(h: HANDLE, mask: u32, flags: u32) -> BOOL;
    fn CreateProcessW(app: PCWSTR, cmd: PWSTR, pa: *mut c_void, ta: *mut c_void, inherit: BOOL, flags: u32, env: *mut c_void, dir: PCWSTR, si: *mut StartupInfoW, pi: *mut ProcessInformation) -> BOOL;
    fn PeekNamedPipe(h: HANDLE, buf: *mut u8, size: u32, read: *mut u32, avail: *mut u32, left: *mut u32) -> BOOL;
    fn ReadFile(h: HANDLE, buf: *mut u8, n: u32, read: *mut u32, ov: *mut c_void) -> BOOL;
    fn WaitNamedPipeW(name: PCWSTR, ms: u32) -> BOOL;
    fn FindFirstFileW(name: PCWSTR, fd: *mut FindDataW) -> HANDLE;
    fn FindNextFileW(h: HANDLE, fd: *mut FindDataW) -> BOOL;
    fn FindClose(h: HANDLE) -> BOOL;
    fn LocalFree(h: *mut c_void) -> *mut c_void;
    fn GetLastError() -> u32;
}

fn decode_output(b: &[u8]) -> String {
    // wsl.exe writes UTF-16LE unless WSL_UTF8=1; commands inside the guest write UTF-8
    let zeros = b.iter().skip(1).step_by(2).take(64).filter(|&&c| c == 0).count();
    let s = if b.len() >= 4 && zeros * 3 >= b.len().min(128) / 2 {
        let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        String::from_utf16_lossy(&w)
    } else {
        String::from_utf8_lossy(b).into_owned()
    };
    s.replace('\u{feff}', "").replace('\0', "").replace('\r', "")
}

/// Run a console program without a window and capture stdout (+stderr). Kills it on timeout.
pub fn run_capture(cmdline: &str, timeout_ms: u64) -> Option<(u32, Vec<u8>)> {
    unsafe {
        let mut sa = SecurityAttributes { len: std::mem::size_of::<SecurityAttributes>() as u32, sd: std::ptr::null_mut(), inherit: 1 };
        let (mut r, mut w) = (0 as HANDLE, 0 as HANDLE);
        if CreatePipe(&mut r, &mut w, &mut sa, 0) == 0 {
            return None;
        }
        SetHandleInformation(r, 1, 0);
        let nul = wz("NUL");
        let nul_h = CreateFileW(nul.as_ptr(), GENERIC_READ, 3, &mut sa as *mut _ as *mut c_void, OPEN_EXISTING, 0, 0);
        let mut si = StartupInfoW {
            cb: std::mem::size_of::<StartupInfoW>() as u32,
            reserved: std::ptr::null_mut(),
            desktop: std::ptr::null_mut(),
            title: std::ptr::null_mut(),
            x: 0,
            y: 0,
            xsize: 0,
            ysize: 0,
            xchars: 0,
            ychars: 0,
            fill: 0,
            flags: 0x100 | 0x1, // STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW
            show: 0,
            cb_reserved2: 0,
            reserved2: std::ptr::null_mut(),
            std_in: if nul_h == INVALID_HANDLE_VALUE { 0 } else { nul_h },
            std_out: w,
            std_err: w,
        };
        let mut pi = ProcessInformation::default();
        let mut cmd = wz(cmdline);
        let ok = CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), 1, 0x0800_0000, std::ptr::null_mut(), std::ptr::null(), &mut si, &mut pi);
        CloseHandle(w);
        if nul_h != INVALID_HANDLE_VALUE {
            CloseHandle(nul_h);
        }
        if ok == 0 {
            CloseHandle(r);
            return None;
        }
        CloseHandle(pi.thread);
        let start = GetTickCount64();
        let mut out = Vec::new();
        let mut buf = vec![0u8; 16384];
        let mut timed_out = false;
        loop {
            let mut avail = 0u32;
            let alive = PeekNamedPipe(r, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut avail, std::ptr::null_mut()) != 0;
            if alive && avail > 0 {
                let mut n = 0u32;
                if ReadFile(r, buf.as_mut_ptr(), buf.len().min(avail as usize) as u32, &mut n, std::ptr::null_mut()) == 0 || n == 0 {
                    break;
                }
                if out.len() < 8 << 20 {
                    out.extend_from_slice(&buf[..n as usize]);
                }
                continue;
            }
            if !alive {
                break; // writer closed: process ended
            }
            if GetTickCount64() - start > timeout_ms {
                timed_out = true;
                break;
            }
            Sleep(10);
        }
        if timed_out {
            TerminateProcess(pi.process, 1);
        }
        WaitForSingleObject(pi.process, 500);
        let mut code = 0u32;
        GetExitCodeProcess(pi.process, &mut code);
        CloseHandle(pi.process);
        CloseHandle(r);
        if timed_out {
            None
        } else {
            Some((code, out))
        }
    }
}

// ---- HTTP over a named pipe (Docker Engine API)

fn pipe_names() -> Vec<String> {
    let mut v = Vec::new();
    unsafe {
        let pat = wz("\\\\.\\pipe\\*");
        let mut fd: FindDataW = std::mem::zeroed();
        let h = FindFirstFileW(pat.as_ptr(), &mut fd);
        if h == INVALID_HANDLE_VALUE {
            return v;
        }
        loop {
            let n = from_wide(&fd.name);
            let l = n.to_ascii_lowercase();
            if l.starts_with("docker_engine") || (l.starts_with("docker") && l.ends_with("engine")) || l.starts_with("podman-") {
                v.push(n);
            }
            if FindNextFileW(h, &mut fd) == 0 {
                break;
            }
        }
        FindClose(h);
    }
    // the generic proxy first, then the specific engines
    v.sort_by_key(|n| (n != "docker_engine", n.clone()));
    v
}

/// One HTTP/1.1 request over \\.\pipe\<pipe>. Returns (status, body).
pub fn pipe_http(pipe: &str, method: &str, path: &str, timeout_ms: u64) -> Option<(u16, String)> {
    unsafe {
        let name = wz(&format!("\\\\.\\pipe\\{}", pipe));
        let mut h = INVALID_HANDLE_VALUE;
        for _ in 0..2 {
            h = CreateFileW(name.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, std::ptr::null_mut(), OPEN_EXISTING, 0, 0);
            if h != INVALID_HANDLE_VALUE {
                break;
            }
            if GetLastError() != 231 {
                return None; // not ERROR_PIPE_BUSY
            }
            WaitNamedPipeW(name.as_ptr(), 500);
        }
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let req = format!("{0} {1} HTTP/1.1\r\nHost: docker\r\nUser-Agent: RustyTaskManager\r\nAccept: application/json\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", method, path);
        let mut written = 0u32;
        if WriteFile(h, req.as_ptr(), req.len() as u32, &mut written, std::ptr::null_mut()) == 0 {
            CloseHandle(h);
            return None;
        }
        let start = GetTickCount64();
        let mut buf = vec![0u8; 65536];
        let mut out: Vec<u8> = Vec::new();
        loop {
            let mut avail = 0u32;
            if PeekNamedPipe(h, std::ptr::null_mut(), 0, std::ptr::null_mut(), &mut avail, std::ptr::null_mut()) == 0 {
                break;
            }
            if avail > 0 {
                let mut n = 0u32;
                if ReadFile(h, buf.as_mut_ptr(), buf.len().min(avail as usize) as u32, &mut n, std::ptr::null_mut()) == 0 || n == 0 {
                    break;
                }
                out.extend_from_slice(&buf[..n as usize]);
                if http_complete(&out) || out.len() > 32 << 20 {
                    break;
                }
                continue;
            }
            if GetTickCount64() - start > timeout_ms {
                break;
            }
            Sleep(4);
        }
        CloseHandle(h);
        parse_http(&out)
    }
}

fn find(h: &[u8], pat: &[u8]) -> Option<usize> {
    h.windows(pat.len()).position(|w| w == pat)
}

fn http_complete(b: &[u8]) -> bool {
    let Some(he) = find(b, b"\r\n\r\n") else { return false };
    let head = String::from_utf8_lossy(&b[..he]).to_ascii_lowercase();
    let body = &b[he + 4..];
    if head.contains("transfer-encoding: chunked") {
        return body.ends_with(b"0\r\n\r\n");
    }
    for l in head.lines() {
        if let Some(v) = l.strip_prefix("content-length:") {
            return v.trim().parse::<usize>().map(|n| body.len() >= n).unwrap_or(false);
        }
    }
    head.starts_with("http/1.1 204") || head.starts_with("http/1.1 304")
}

fn parse_http(b: &[u8]) -> Option<(u16, String)> {
    let he = find(b, b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&b[..he]).to_string();
    let status: u16 = head.split_whitespace().nth(1)?.parse().ok()?;
    let mut body = b[he + 4..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = Vec::new();
        let mut i = 0;
        while i < body.len() {
            let Some(e) = find(&body[i..], b"\r\n") else { break };
            let sz = usize::from_str_radix(String::from_utf8_lossy(&body[i..i + e]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
            i += e + 2;
            if sz == 0 || i + sz > body.len() {
                break;
            }
            out.extend_from_slice(&body[i..i + sz]);
            i += sz + 2;
        }
        body = out;
    }
    Some((status, String::from_utf8_lossy(&body).into_owned()))
}

fn jnum(j: &Json, path: &[&str]) -> Option<f64> {
    let mut c = j;
    for k in path {
        c = c.get(k)?;
    }
    match c {
        Json::Num(n) => Some(*n),
        _ => None,
    }
}

fn jstr(j: &Json, path: &[&str]) -> String {
    let mut c = j;
    for k in path {
        match c.get(k) {
            Some(x) => c = x,
            None => return String::new(),
        }
    }
    c.str().to_string()
}

// ---- WSL

fn wsl_exe() -> String {
    let mut buf = [0u16; 260];
    let n = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), 260) };
    let win = if n > 0 { from_wide(&buf) } else { "C:\\Windows".into() };
    format!("{}\\System32\\wsl.exe", win)
}

fn wsl_registry() -> (bool, Vec<Distro>) {
    let Some(k) = reg_open(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Lxss", KEY_READ) else { return (false, Vec::new()) };
    let def = reg_str(&k, "DefaultDistribution").unwrap_or_default();
    let mut v = Vec::new();
    for sub in reg_subkeys(&k) {
        let Some(sk) = reg_open(HKEY_CURRENT_USER, &format!("Software\\Microsoft\\Windows\\CurrentVersion\\Lxss\\{}", sub), KEY_READ) else { continue };
        let name = reg_str(&sk, "DistributionName").unwrap_or_default();
        if name.is_empty() {
            continue;
        }
        v.push(Distro { name, version: reg_dword(&sk, "Version").unwrap_or(2), default: sub.eq_ignore_ascii_case(&def), ..Default::default() });
    }
    (true, v)
}

fn read_wslconfig() -> WslConfig {
    let mut c = WslConfig::default();
    let mut buf = [0u16; 512];
    let name = wz("USERPROFILE");
    let n = unsafe { GetEnvironmentVariableW(name.as_ptr(), buf.as_mut_ptr(), 512) };
    if n == 0 {
        return c;
    }
    let Ok(text) = std::fs::read_to_string(format!("{}\\.wslconfig", from_wide(&buf))) else { return c };
    c.exists = true;
    for line in text.lines() {
        let l = line.split('#').next().unwrap_or("").trim();
        let Some((k, v)) = l.split_once('=') else { continue };
        let v = v.trim().to_string();
        match k.trim().to_ascii_lowercase().as_str() {
            "memory" => c.memory = v,
            "processors" => c.processors = v,
            "swap" => c.swap = v,
            "automemoryreclaim" => c.reclaim = v,
            "sparsevhd" => c.sparse = v,
            "networkingmode" => c.networking = v,
            _ => {}
        }
    }
    c
}

/// Read-only probe run inside a distribution: the VM kernel's /proc/meminfo, then
/// "pid rss_kb name" for each process of that distribution. Pure POSIX sh, no tools needed.
const GUEST_SCRIPT: &str = "cat /proc/meminfo; echo @@; for d in /proc/[0-9]*; do s=$d/status; [ -r $s ] || continue; n=; r=0; while read -r k v x; do case $k in Name:) n=$v;; VmRSS:) r=$v;; esac; done < $s; [ $r -gt 0 ] && echo ${d#/proc/} $r $n; done; true";

fn parse_guest(text: &str) -> (Option<GuestMem>, Vec<(u32, u64, String)>) {
    let (mi, ps) = text.split_once("@@").unwrap_or((text, ""));
    let mut g = GuestMem::default();
    let mut any = false;
    for l in mi.lines() {
        let mut it = l.split_whitespace();
        let (Some(k), Some(v)) = (it.next(), it.next()) else { continue };
        let Ok(kb) = v.parse::<u64>() else { continue };
        let b = kb * 1024;
        match k {
            "MemTotal:" => {
                g.total = b;
                any = true;
            }
            "MemFree:" => g.free = b,
            "MemAvailable:" => g.avail = b,
            "Cached:" => g.cached = b,
            "Buffers:" => g.buffers = b,
            "Shmem:" => g.shmem = b,
            "SwapTotal:" => g.swap_total = b,
            "SwapFree:" => g.swap_free = b,
            _ => {}
        }
    }
    let mut procs = Vec::new();
    for l in ps.lines() {
        let mut it = l.splitn(3, ' ');
        let (Some(p), Some(r)) = (it.next(), it.next()) else { continue };
        let (Ok(pid), Ok(kb)) = (p.trim().parse::<u32>(), r.trim().parse::<u64>()) else { continue };
        procs.push((pid, kb * 1024, it.next().unwrap_or("").trim().to_string()));
    }
    procs.sort_by(|a, b| b.1.cmp(&a.1));
    (if any { Some(g) } else { None }, procs)
}

// ---- Host Compute Service (computecore.dll, loaded on demand)

type HcsCreateOperation = unsafe extern "system" fn(*const c_void, *const c_void) -> isize;
type HcsCloseOperation = unsafe extern "system" fn(isize);
type HcsEnumerate = unsafe extern "system" fn(PCWSTR, isize) -> i32;
type HcsWait = unsafe extern "system" fn(isize, u32, *mut PWSTR) -> i32;
type HcsOpen = unsafe extern "system" fn(PCWSTR, u32, *mut isize) -> i32;
type HcsProps = unsafe extern "system" fn(isize, isize, PCWSTR) -> i32;
type HcsClose = unsafe extern "system" fn(isize);

struct Hcs {
    create_op: HcsCreateOperation,
    close_op: HcsCloseOperation,
    enumerate: HcsEnumerate,
    wait: HcsWait,
    open: HcsOpen,
    props: HcsProps,
    close: HcsClose,
}

impl Hcs {
    fn load() -> Option<Hcs> {
        unsafe {
            let m = LoadLibraryW(wz("computecore.dll").as_ptr());
            if m == 0 {
                return None;
            }
            let f = |n: &[u8]| GetProcAddress(m, n.as_ptr());
            let ptrs = [
                f(b"HcsCreateOperation\0"),
                f(b"HcsCloseOperation\0"),
                f(b"HcsEnumerateComputeSystems\0"),
                f(b"HcsWaitForOperationResult\0"),
                f(b"HcsOpenComputeSystem\0"),
                f(b"HcsGetComputeSystemProperties\0"),
                f(b"HcsCloseComputeSystem\0"),
            ];
            if ptrs.iter().any(|p| p.is_null()) {
                return None;
            }
            Some(Hcs {
                create_op: std::mem::transmute(ptrs[0]),
                close_op: std::mem::transmute(ptrs[1]),
                enumerate: std::mem::transmute(ptrs[2]),
                wait: std::mem::transmute(ptrs[3]),
                open: std::mem::transmute(ptrs[4]),
                props: std::mem::transmute(ptrs[5]),
                close: std::mem::transmute(ptrs[6]),
            })
        }
    }

    /// Runs one HCS call with a fresh operation and returns (hresult, result document).
    fn call(&self, f: impl FnOnce(isize) -> i32) -> (i32, String) {
        unsafe {
            let op = (self.create_op)(std::ptr::null(), std::ptr::null());
            if op == 0 {
                return (-1, String::new());
            }
            let hr = f(op);
            if hr < 0 {
                (self.close_op)(op);
                return (hr, String::new());
            }
            let mut doc: PWSTR = std::ptr::null_mut();
            let hr = (self.wait)(op, 3000, &mut doc);
            let mut s = String::new();
            if !doc.is_null() {
                let mut n = 0;
                while *doc.add(n) != 0 {
                    n += 1;
                }
                s = String::from_utf16_lossy(std::slice::from_raw_parts(doc, n));
                LocalFree(doc as *mut c_void);
            }
            (self.close_op)(op);
            (hr, s)
        }
    }

    fn systems(&self, prev: &mut HashMap<String, (u64, f64)>, logical: u32) -> Result<Vec<HcsSystem>, i32> {
        let (hr, doc) = self.call(|op| unsafe { (self.enumerate)(std::ptr::null(), op) });
        if hr < 0 {
            return Err(hr);
        }
        let Some(j) = Json::parse(&doc) else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for s in j.arr() {
            let mut sys = HcsSystem { id: s.s("Id"), name: s.s("Name"), owner: s.s("Owner"), kind: s.s("SystemType"), state: s.s("State"), os: s.s("RuntimeOsType"), ..Default::default() };
            unsafe {
                let mut h = 0isize;
                let id = wz(&sys.id);
                if (self.open)(id.as_ptr(), 0x1000_0000, &mut h) >= 0 && h != 0 {
                    let q = wz("{\"PropertyTypes\":[\"Statistics\"]}");
                    let (hr, pd) = self.call(|op| (self.props)(h, op, q.as_ptr()));
                    if hr >= 0 {
                        if let Some(p) = Json::parse(&pd) {
                            sys.mem_commit = jnum(&p, &["Statistics", "Memory", "MemoryUsageCommitBytes"]).map(|v| v as u64);
                            sys.mem_ws = jnum(&p, &["Statistics", "Memory", "MemoryUsagePrivateWorkingSetBytes"]).map(|v| v as u64);
                            sys.uptime_100ns = jnum(&p, &["Statistics", "Uptime100ns"]).map(|v| v as u64);
                            if let Some(rt) = jnum(&p, &["Statistics", "Processor", "TotalRuntime100ns"]) {
                                let now = qpc_secs();
                                if let Some((p0, t0)) = prev.get(&sys.id) {
                                    let dt = (now - t0).max(0.001);
                                    let d = rt.max(*p0 as f64) - *p0 as f64;
                                    sys.cpu = Some(((d / 1e7) / dt / logical.max(1) as f64 * 100.0).min(100.0) as f32);
                                }
                                prev.insert(sys.id.clone(), (rt as u64, now));
                            }
                        }
                    }
                    (self.close)(h);
                }
            }
            out.push(sys);
        }
        Ok(out)
    }
}

// ---- Docker

struct DockerPrev {
    cpu: u64,
    net: (u64, u64),
    blk: (u64, u64),
    t: f64,
}

fn docker_poll(prev: &mut HashMap<String, DockerPrev>, hist: &mut HashMap<String, (Vec<f32>, Vec<f32>)>, logical: u32) -> (Vec<Engine>, Vec<Container>, String) {
    let mut engines: Vec<Engine> = Vec::new();
    let mut containers = Vec::new();
    let mut err = String::new();
    for pipe in pipe_names() {
        let Some((st, body)) = pipe_http(&pipe, "GET", "/info", 2500) else {
            if err.is_empty() {
                err = format!("\\\\.\\pipe\\{} did not answer (is your account in the docker-users group?)", pipe);
            }
            continue;
        };
        if st != 200 {
            continue;
        }
        let Some(info) = Json::parse(&body) else { continue };
        let id = info.s("ID");
        if engines.iter().any(|e| !id.is_empty() && e.id == id) {
            continue; // docker_engine proxies to an engine we already have
        }
        let os = info.s("OperatingSystem");
        let kernel = info.s("KernelVersion");
        let mut e = Engine {
            pipe: pipe.clone(),
            id,
            name: info.s("Name"),
            product: if pipe.to_ascii_lowercase().starts_with("podman") { "Podman".into() } else if os.contains("Docker Desktop") { "Docker Desktop".into() } else { tr!("Docker Engine").into() },
            version: info.s("ServerVersion"),
            os_type: info.s("OSType"),
            wsl: kernel.to_ascii_lowercase().contains("microsoft") || kernel.to_ascii_lowercase().contains("wsl"),
            os,
            kernel,
            mem_total: info.n("MemTotal").unwrap_or(0.0) as u64,
            ncpu: info.n("NCPU").unwrap_or(0.0) as u32,
            containers: info.n("Containers").unwrap_or(0.0) as u32,
            running: info.n("ContainersRunning").unwrap_or(0.0) as u32,
            images: info.n("Images").unwrap_or(0.0) as u32,
            error: String::new(),
        };
        let ei = engines.len();
        let windows = e.os_type == "windows";
        match pipe_http(&pipe, "GET", "/containers/json?all=1", 3000).and_then(|(_, b)| Json::parse(&b)) {
            Some(list) => {
                for (n, c) in list.arr().iter().enumerate() {
                    let mut ct = Container {
                        engine: ei,
                        id: c.s("Id"),
                        name: c.get("Names").and_then(|v| v.arr().first()).map(|v| v.str().trim_start_matches('/').to_string()).unwrap_or_default(),
                        image: c.s("Image"),
                        state: c.s("State"),
                        status: c.s("Status"),
                        project: jstr(c, &["Labels", "com.docker.compose.project"]),
                        created: c.n("Created").unwrap_or(0.0) as i64,
                        ..Default::default()
                    };
                    let ports: Vec<String> = c
                        .get("Ports")
                        .map(|p| p.arr())
                        .unwrap_or(&[])
                        .iter()
                        .filter_map(|p| {
                            let pr = p.n("PrivatePort")? as u32;
                            Some(match p.n("PublicPort") {
                                Some(pu) => format!("{}→{}", pu as u32, pr),
                                None => pr.to_string(),
                            })
                        })
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    ct.ports = ports.join(", ");
                    if ct.state == "running" && n < 60 {
                        let path = format!("/containers/{}/stats?stream=false&one-shot=true", ct.id);
                        if let Some(s) = pipe_http(&pipe, "GET", &path, 4000).and_then(|(_, b)| Json::parse(&b)) {
                            let now = qpc_secs();
                            if windows {
                                ct.mem = jnum(&s, &["memory_stats", "privateworkingset"]).unwrap_or(0.0) as u64;
                            } else {
                                let usage = jnum(&s, &["memory_stats", "usage"]).unwrap_or(0.0) as u64;
                                let inactive = jnum(&s, &["memory_stats", "stats", "inactive_file"])
                                    .or_else(|| jnum(&s, &["memory_stats", "stats", "total_inactive_file"]))
                                    .unwrap_or(0.0) as u64;
                                ct.mem = usage.saturating_sub(inactive);
                                ct.mem_limit = jnum(&s, &["memory_stats", "limit"]).unwrap_or(0.0) as u64;
                            }
                            let mut cpu = jnum(&s, &["cpu_stats", "cpu_usage", "total_usage"]).unwrap_or(0.0) as u64;
                            if windows {
                                cpu = cpu.saturating_mul(100); // 100 ns units -> ns
                            }
                            let mut net = (0u64, 0u64);
                            if let Some(Json::Obj(nets)) = s.get("networks") {
                                for (_, v) in nets {
                                    net.0 += v.n("rx_bytes").unwrap_or(0.0) as u64;
                                    net.1 += v.n("tx_bytes").unwrap_or(0.0) as u64;
                                }
                            }
                            let mut blk = (0u64, 0u64);
                            if windows {
                                blk.0 = jnum(&s, &["storage_stats", "read_size_bytes"]).unwrap_or(0.0) as u64;
                                blk.1 = jnum(&s, &["storage_stats", "write_size_bytes"]).unwrap_or(0.0) as u64;
                            } else if let Some(io) = s.get("blkio_stats").and_then(|b| b.get("io_service_bytes_recursive")) {
                                for x in io.arr() {
                                    let v = x.n("value").unwrap_or(0.0) as u64;
                                    match x.s("op").to_ascii_lowercase().as_str() {
                                        "read" => blk.0 += v,
                                        "write" => blk.1 += v,
                                        _ => {}
                                    }
                                }
                            }
                            ct.pids = jnum(&s, &["pids_stats", "current"]).unwrap_or(0.0) as u32;
                            if let Some(p) = prev.get(&ct.id) {
                                let dt = (now - p.t).max(0.05);
                                ct.cpu = Some(((cpu.saturating_sub(p.cpu)) as f64 / 1e9 / dt / logical.max(1) as f64 * 100.0).min(100.0) as f32);
                                ct.net_rx = net.0.saturating_sub(p.net.0) as f64 / dt;
                                ct.net_tx = net.1.saturating_sub(p.net.1) as f64 / dt;
                                ct.blk_r = blk.0.saturating_sub(p.blk.0) as f64 / dt;
                                ct.blk_w = blk.1.saturating_sub(p.blk.1) as f64 / dt;
                            }
                            prev.insert(ct.id.clone(), DockerPrev { cpu, net, blk, t: now });
                        }
                    }
                    containers.push(ct);
                }
            }
            None => e.error = tr!("Could not list containers").into(),
        }
        engines.push(e);
    }
    let live: Vec<String> = containers.iter().map(|c| c.id.clone()).collect();
    prev.retain(|k, _| live.contains(k));
    hist.retain(|k, _| live.contains(k));
    for c in containers.iter_mut() {
        let h = hist.entry(c.id.clone()).or_default();
        push_hist(&mut h.0, (c.mem as f64 / 1048576.0) as f32);
        push_hist(&mut h.1, c.cpu.unwrap_or(0.0));
        c.hist_mem = h.0.clone();
        c.hist_cpu = h.1.clone();
    }
    if !engines.is_empty() {
        err.clear();
    }
    (engines, containers, err)
}

fn run_action(a: &VirtAction) -> String {
    match a {
        VirtAction::Container(pipe, id, verb) => {
            let short: String = id.chars().take(12).collect();
            match pipe_http(pipe, "POST", &format!("/containers/{}/{}", id, verb), 30_000) {
                Some((s, _)) if s < 300 => tf!("Container {0}: {1} done", short, verb),
                Some((304, _)) => tf!("Container {0} was already in that state", short),
                Some((s, b)) => tf!("Container {0}: {1} failed (HTTP {2}) {3}", short, verb, s, Json::parse(&b).map(|j| j.s("message")).unwrap_or_default()),
                None => tf!("Container {0}: the engine did not answer", short),
            }
        }
        VirtAction::WslTerminate(d) => match run_capture(&format!("\"{}\" --terminate {}", wsl_exe(), d), 20_000) {
            Some((0, _)) => tf!("WSL distribution {0} terminated", d),
            Some((_, o)) => tf!("wsl --terminate {0}: {1}", d, decode_output(&o).trim()),
            None => "wsl.exe did not finish".into(),
        },
        VirtAction::WslShutdown => match run_capture(&format!("\"{}\" --shutdown", wsl_exe()), 30_000) {
            Some((0, _)) => tr!("WSL shut down; its VM memory has been returned to Windows").into(),
            Some((_, o)) => tf!("wsl --shutdown: {0}", decode_output(&o).trim()),
            None => "wsl.exe did not finish".into(),
        },
    }
}

pub fn spawn_prober(shared: Arc<VirtShared>) {
    let _ = std::thread::Builder::new().name("virt-probe".into()).spawn(move || {
        let mut docker_at = -100.0;
        let mut wsl_at = -100.0;
        let mut guest_at = -100.0;
        let mut hcs_at = -100.0;
        let mut cfg_at = -100.0;
        let mut dprev: HashMap<String, DockerPrev> = HashMap::new();
        let mut dhist: HashMap<String, (Vec<f32>, Vec<f32>)> = HashMap::new();
        let mut hprev: HashMap<String, (u64, f64)> = HashMap::new();
        let mut hcs: Option<Option<Hcs>> = None;
        let mut guest_procs: HashMap<String, (u64, u32, Vec<(u32, u64, String)>)> = HashMap::new();
        let mut cur = VirtProbe::default();
        let wsl = wsl_exe();
        loop {
            if shared.quit.load(Ordering::Relaxed) {
                return;
            }
            let pending: Vec<VirtAction> = std::mem::take(&mut *shared.actions.lock().unwrap());
            let mut changed = false;
            for a in pending.iter() {
                let msg = run_action(a);
                *shared.action_result.lock().unwrap() = Some(msg);
                docker_at = -100.0;
                wsl_at = -100.0;
                guest_at = -100.0;
                changed = true;
            }
            if !shared.active.load(Ordering::Relaxed) && !changed {
                unsafe { Sleep(400) };
                continue;
            }
            let fast = shared.fast.load(Ordering::Relaxed);
            let logical = shared.logical.load(Ordering::Relaxed).max(1);
            let now = qpc_secs();
            if now - docker_at >= if fast { 2.0 } else { 10.0 } {
                docker_at = now;
                let (e, c, err) = docker_poll(&mut dprev, &mut dhist, logical);
                cur.engines = e;
                cur.containers = c;
                cur.docker_error = err;
                changed = true;
            }
            if now - cfg_at >= 30.0 {
                cfg_at = now;
                cur.wslcfg = read_wslconfig();
            }
            if now - wsl_at >= if fast { 5.0 } else { 15.0 } {
                wsl_at = now;
                let (installed, mut distros) = wsl_registry();
                cur.wsl_installed = installed;
                cur.wsl_error.clear();
                if installed && !distros.is_empty() {
                    match run_capture(&format!("\"{}\" --list --running --quiet", wsl), 8000) {
                        Some((0, out)) => {
                            let text = decode_output(&out);
                            for l in text.lines().map(|l| l.trim()).filter(|l| !l.is_empty()) {
                                if let Some(d) = distros.iter_mut().find(|d| d.name.eq_ignore_ascii_case(l)) {
                                    d.running = true;
                                }
                            }
                        }
                        Some(_) => {} // non-zero exit: nothing is running
                        None => cur.wsl_error = "wsl.exe did not answer".into(),
                    }
                }
                // in-guest probe: memory as the guest kernel sees it, and per-distro processes
                let probe = fast && shared.probe_guests.load(Ordering::Relaxed);
                if probe && now - guest_at >= 6.0 {
                    guest_at = now;
                    guest_procs.clear();
                    let mut guest: Option<GuestMem> = None;
                    // wsl.exe keeps quotes as part of a distro name, so names go unquoted (they
                    // cannot contain spaces); skip anything that would need quoting
                    for d in distros.iter().filter(|d| d.running && d.version == 2 && !d.name.contains([' ', '"'])).take(6) {
                        let cmd = format!("\"{}\" -d {} --exec /bin/sh -c \"{}\"", wsl, d.name, GUEST_SCRIPT);
                        if let Some((_, out)) = run_capture(&cmd, 5000) {
                            let (g, procs) = parse_guest(&String::from_utf8_lossy(&out));
                            if guest.is_none() {
                                guest = g;
                            }
                            let rss: u64 = procs.iter().map(|p| p.1).sum();
                            let n = procs.len() as u32;
                            guest_procs.insert(d.name.clone(), (rss, n, procs.into_iter().take(12).collect()));
                        }
                    }
                    if let Some(g) = &guest {
                        push_hist(&mut cur.guest_hist, (g.used() as f64 / 1048576.0) as f32);
                    }
                    cur.guest = guest;
                } else if !distros.iter().any(|d| d.running) {
                    cur.guest = None;
                    guest_procs.clear();
                }
                for d in distros.iter_mut() {
                    if let Some((rss, n, top)) = guest_procs.get(&d.name).filter(|_| d.running) {
                        d.rss = *rss;
                        d.nprocs = *n;
                        d.top = top.clone();
                        d.probed = true;
                    }
                }
                distros.sort_by(|a, b| b.running.cmp(&a.running).then(b.default.cmp(&a.default)).then(a.name.cmp(&b.name)));
                cur.distros = distros;
                changed = true;
            }
            if now - hcs_at >= if fast { 5.0 } else { 15.0 } {
                hcs_at = now;
                let h = hcs.get_or_insert_with(Hcs::load);
                match h {
                    Some(h) => match h.systems(&mut hprev, logical) {
                        Ok(v) => {
                            cur.hcs = v;
                            cur.hcs_error.clear();
                        }
                        Err(hr) => {
                            cur.hcs.clear();
                            cur.hcs_error = if hr as u32 == 0x8007_0005 || hr as u32 == 0x8037_011B {
                                "Run Rusty Task Manager as administrator to see Host Compute Service details (VM and container owners, CPU time, commit).".into()
                            } else {
                                tf!("Host Compute Service query failed (0x{0})", format!("{:08X}", hr as u32))
                            };
                        }
                    },
                    None => cur.hcs_error = tr!("Host Compute Service is not available on this system.").into(),
                }
                changed = true;
            }
            if changed {
                cur.updated = cur.updated.wrapping_add(1);
                *shared.results.lock().unwrap() = Arc::new(cur.clone());
                let hwnd = shared.hwnd.load(Ordering::Relaxed) as HWND;
                if hwnd != 0 {
                    unsafe { PostMessageW(hwnd, WM_APP_VIRT, 0, 0) };
                }
            }
            unsafe { Sleep(200) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles() {
        assert_eq!(vm_role("vmmemWSL").unwrap().platform, "WSL 2");
        assert!(vm_role("vmmem").unwrap().guest);
        assert_eq!(vm_role("Docker Desktop.exe").unwrap().platform, "Docker");
        assert!(vm_role("qemu-system-x86_64.exe").unwrap().guest);
        assert!(vm_role("explorer.exe").is_none());
    }

    #[test]
    fn http_chunked() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert!(http_complete(raw));
        assert_eq!(parse_http(raw).unwrap(), (200, "hello world".to_string()));
        let raw = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}";
        assert!(http_complete(raw));
    }

    #[test]
    fn guest_parse() {
        let t = "MemTotal:       8000000 kB\nMemFree:  1000 kB\nMemAvailable: 4000000 kB\nCached: 2000000 kB\n@@\n1 1200 init\n55 300000 dockerd\n";
        let (g, p) = parse_guest(t);
        let g = g.unwrap();
        assert_eq!(g.total, 8000000 * 1024);
        assert_eq!(p[0].2, "dockerd");
    }

    #[test]
    fn accounting_never_double_counts() {
        let i = AcctInput { total: 16 << 30, installed: 16 << 30, avail: 6 << 30, standby: 5 << 30, free: 1 << 30, modified: 1 << 28, kernel_np: 1 << 28, kernel_paged: 1 << 28, sys_code: 0, sys_drivers: 1 << 26, sys_cache: 1 << 28 };
        let procs = [("chrome.exe", 2u64 << 30, 3u64 << 30), ("vmmemWSL", 3 << 30, 3 << 30)];
        // WSL is VA-backed (reports its 8 GB address space, 3 GB resident in vmmemWSL); the other is physical
        let parts = [Partition { name: "WSL".into(), bytes: 8 << 30, resident: Some(3 << 30), ..Default::default() }, Partition { name: "DockerDesktopVM".into(), bytes: 2 << 30, ..Default::default() }];
        let a = account(&i, &procs, &parts);
        assert_eq!(a.vm_procs, 3 << 30);
        assert_eq!(a.vm_hidden, 2 << 30);
        let sum = a.procs_private + a.vms() + a.compression + a.kernel() + a.sys_cache + a.modified + a.other;
        assert_eq!(sum, a.in_use);
    }
}

