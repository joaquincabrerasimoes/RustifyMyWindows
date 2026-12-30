//! Deep GPU inspection, modelled on gputaskman ("an htop for what's inside your GPU"):
//!
//! * adapter identity and capabilities through D3DKMT (vendor neutral: WDDM version, adapter type,
//!   hardware scheduling, PCI location, engine nodes, BIOS / architecture)
//! * live telemetry: NVML for NVIDIA (loaded at run time, never required), D3DKMT adapter / node
//!   performance data for every vendor (temperature, fan, power %, memory and engine clocks)
//! * per-process GPU memory (Local / Non Local / Total Committed) and per-engine-class load (PDH,
//!   collected by the sampler)
//! * a background introspector that classifies GPU processes (runtimes from loaded modules,
//!   kind), finds models (command line, mapped files, GGUF / safetensors headers) and asks local
//!   model servers (Ollama, LM Studio, llama.cpp) what they have loaded — GET requests only, and
//!   only to ports the process is already listening on.
use crate::ffi::*;
use crate::sys::{deep, hw};
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

// =================================================================================================
// D3DKMT
// =================================================================================================

#[repr(C)]
struct KmtOpenFromLuid {
    luid_lo: u32,
    luid_hi: i32,
    h_adapter: u32,
}

#[repr(C)]
struct KmtQueryInfo {
    h_adapter: u32,
    ty: u32,
    data: *mut c_void,
    size: u32,
}

#[repr(C)]
struct KmtClose {
    h_adapter: u32,
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn D3DKMTOpenAdapterFromLuid(p: *mut KmtOpenFromLuid) -> i32;
    fn D3DKMTQueryAdapterInfo(p: *const KmtQueryInfo) -> i32;
    fn D3DKMTCloseAdapter(p: *const KmtClose) -> i32;
}

const QAI_SEGMENTSIZE: u32 = 3;
const QAI_ADAPTERADDRESS: u32 = 6;
const QAI_DRIVERVERSION: u32 = 13;
const QAI_ADAPTERTYPE: u32 = 15;
const QAI_NODEMETADATA: u32 = 25;
const QAI_NODEPERFDATA: u32 = 61;
const QAI_ADAPTERPERFDATA: u32 = 62;
const QAI_ADAPTERPERFDATA_CAPS: u32 = 63;
const QAI_GPUVERSION: u32 = 64;
const QAI_WDDM_2_7_CAPS: u32 = 70;

struct Kmt {
    h: u32,
}

impl Kmt {
    fn open(luid: u64) -> Option<Kmt> {
        let mut o = KmtOpenFromLuid { luid_lo: luid as u32, luid_hi: (luid >> 32) as i32, h_adapter: 0 };
        let r = unsafe { D3DKMTOpenAdapterFromLuid(&mut o) };
        (r >= 0 && o.h_adapter != 0).then_some(Kmt { h: o.h_adapter })
    }
    /// Queries into a zeroed buffer of exactly `size` bytes; the first u32 may be pre-filled
    /// (node ordinal / physical adapter index for the per-node queries).
    fn query(&self, ty: u32, size: usize, first: Option<u32>) -> Option<Vec<u8>> {
        let mut buf = vec![0u8; size.max(4)];
        if let Some(f) = first {
            buf[..4].copy_from_slice(&f.to_le_bytes());
        }
        let q = KmtQueryInfo { h_adapter: self.h, ty, data: buf.as_mut_ptr() as *mut c_void, size: size as u32 };
        let r = unsafe { D3DKMTQueryAdapterInfo(&q) };
        (r >= 0).then_some(buf)
    }
}

impl Drop for Kmt {
    fn drop(&mut self) {
        let c = KmtClose { h_adapter: self.h };
        unsafe { D3DKMTCloseAdapter(&c) };
    }
}

/// D3DKMT_ADAPTERTYPE flags of an adapter (bit 0 RenderSupported, bit 6 IndirectDisplayDevice, …).
pub fn adapter_type_flags(luid: u64) -> Option<u32> {
    Kmt::open(luid)?.query(QAI_ADAPTERTYPE, 4, None).map(|b| rd32(&b, 0))
}

fn rd32(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn rd64(b: &[u8], o: usize) -> u64 {
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}
fn wstr(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    from_wide(&w).trim().to_string()
}

pub fn vendor_name(id: u32) -> &'static str {
    match id {
        0x10DE => "NVIDIA",
        0x1002 | 0x1022 => "AMD",
        0x8086 => "Intel",
        0x4D4F4351 => "Qualcomm",
        0x13B5 => "Arm",
        0x19E5 => "Huawei",
        0x1414 => "Microsoft",
        0x5143 => "Qualcomm",
        _ => "Unknown",
    }
}

#[derive(Clone, Default, Debug)]
pub struct NodeInfo {
    pub ordinal: u32,
    pub name: String,
    pub engine_type: &'static str,
}

/// Static description of an adapter (gathered once).
#[derive(Clone, Default)]
pub struct GpuInfo {
    pub vendor: &'static str,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
    pub pci: Option<(u32, u32, u32)>,
    pub wddm: String,
    pub kind: &'static str,
    pub hags: Option<(bool, bool)>,
    pub bios: String,
    pub arch: String,
    pub seg_dedicated: u64,
    pub seg_dedicated_sys: u64,
    pub seg_shared: u64,
    pub nodes: Vec<NodeInfo>,
    pub temp_max: Option<f32>,
    pub temp_warn: Option<f32>,
    pub fan_rpm_max: Option<u32>,
    pub nv: Option<NvStatic>,
}

#[derive(Clone, Default)]
pub struct NvStatic {
    pub name: String,
    pub driver: String,
    pub cuda: String,
    pub driver_model: &'static str,
    pub compute_cap: String,
    pub vbios: String,
    pub bus_width: Option<u32>,
    pub cores: Option<u32>,
    pub power_default_w: Option<f32>,
    pub temp_slowdown: Option<f32>,
    pub temp_shutdown: Option<f32>,
    pub sm_clock_max: Option<u32>,
    pub mem_clock_max: Option<u32>,
    pub pcie_gen_max: Option<u32>,
    pub pcie_width_max: Option<u32>,
}

/// Live readings; `None` means "not available on this adapter / driver".
#[derive(Clone, Default)]
pub struct GpuTelemetry {
    pub source: String,
    pub temp: Option<f32>,
    pub power_w: Option<f32>,
    pub power_limit_w: Option<f32>,
    pub power_pct: Option<f32>,
    pub fan_pct: Option<f32>,
    pub fan_rpm: Option<u32>,
    pub clock_gfx: Option<u32>,
    pub clock_sm: Option<u32>,
    pub clock_mem: Option<u32>,
    pub clock_video: Option<u32>,
    pub pstate: Option<u32>,
    pub throttle: Option<u64>,
    pub util_mem: Option<f32>,
    pub enc: Option<f32>,
    pub dec: Option<f32>,
    pub enc_sessions: Option<u32>,
    pub enc_fps: Option<u32>,
    pub pcie_rx: Option<f64>,
    pub pcie_tx: Option<f64>,
    pub pcie_gen: Option<u32>,
    pub pcie_width: Option<u32>,
    pub mem_total: Option<u64>,
    pub mem_used: Option<u64>,
    pub mem_reserved: Option<u64>,
    pub energy_j: Option<f64>,
    pub mem_bw: Option<f64>,
    /// (node ordinal, MHz, max MHz) from D3DKMT node performance data
    pub node_clocks: Vec<(u32, f32, f32)>,
    /// PIDs that NVML reports with a compute (CUDA) or graphics context, with memory when known
    pub nv_compute: Vec<(u32, Option<u64>)>,
    pub nv_graphics: Vec<(u32, Option<u64>)>,
}

pub fn throttle_reasons(mask: u64) -> Vec<&'static str> {
    let table: [(u64, &str); 8] = [
        (0x2, "app clocks"),
        (0x4, "power cap"),
        (0x8, "HW slowdown"),
        (0x10, "sync boost"),
        (0x20, "SW thermal"),
        (0x40, "HW thermal"),
        (0x80, "power brake"),
        (0x100, "display clock"),
    ];
    table.iter().filter(|(b, _)| mask & b != 0).map(|(_, n)| *n).collect()
}

fn engine_type_name(t: u32) -> &'static str {
    match t {
        1 => "3D",
        2 => "Video Decode",
        3 => "Video Encode",
        4 => "Video Processing",
        5 => "Scene Assembly",
        6 => "Copy",
        7 => "Overlay",
        8 => "Crypto",
        _ => "Other",
    }
}

fn adapter_static(luid: u64, kmt: Option<&Kmt>, vendor_id: u32) -> GpuInfo {
    let mut g = GpuInfo { vendor: vendor_name(vendor_id), vendor_id, kind: "GPU", ..Default::default() };
    let Some(k) = kmt else { return g };
    let _ = luid;
    if let Some(b) = k.query(QAI_ADAPTERADDRESS, 12, None) {
        g.pci = Some((rd32(&b, 0), rd32(&b, 4), rd32(&b, 8)));
    }
    if let Some(b) = k.query(QAI_DRIVERVERSION, 4, None) {
        let v = rd32(&b, 0);
        if v >= 1000 {
            g.wddm = format!("WDDM {}.{}", v / 1000, (v % 1000) / 100);
        }
    }
    if let Some(b) = k.query(QAI_ADAPTERTYPE, 4, None) {
        let f = rd32(&b, 0);
        g.kind = if f & (1 << 2) != 0 {
            "Software"
        } else if f & (1 << 11) != 0 {
            "Compute only"
        } else if f & (1 << 7) != 0 {
            "Paravirtualized"
        } else if f & (1 << 5) != 0 {
            "Integrated (hybrid)"
        } else if f & (1 << 4) != 0 {
            "Discrete (hybrid)"
        } else if f & (1 << 6) != 0 {
            "Indirect display"
        } else {
            ""
        };
    }
    if let Some(b) = k.query(QAI_SEGMENTSIZE, 24, None) {
        g.seg_dedicated = rd64(&b, 0);
        g.seg_dedicated_sys = rd64(&b, 8);
        g.seg_shared = rd64(&b, 16);
    }
    if g.kind.is_empty() {
        // gputaskman's heuristic: little dedicated memory and a larger shared pool => integrated
        let integrated = matches!(vendor_id, 0x8086 | 0x4D4F4351 | 0x5143 | 0x13B5) || (vendor_id == 0x1002 && g.seg_dedicated <= 1 << 30);
        g.kind = if integrated && g.seg_dedicated <= 2 << 30 && g.seg_shared > g.seg_dedicated { "Integrated" } else { "Discrete" };
    }
    if let Some(b) = k.query(QAI_WDDM_2_7_CAPS, 4, None) {
        let f = rd32(&b, 0);
        g.hags = Some((f & 1 != 0, f & 2 != 0));
    }
    if let Some(b) = k.query(QAI_GPUVERSION, 132, Some(0)) {
        g.bios = wstr(&b[4..68]);
        g.arch = wstr(&b[68..132]);
    }
    for n in 0..64u32 {
        let Some(b) = k.query(QAI_NODEMETADATA, 80, Some(n)) else { break };
        let ty = rd32(&b, 4);
        let name = wstr(&b[8..72]);
        g.nodes.push(NodeInfo { ordinal: n, name: if name.is_empty() { engine_type_name(ty).to_string() } else { name }, engine_type: engine_type_name(ty) });
    }
    if let Some(b) = k.query(QAI_ADAPTERPERFDATA_CAPS, 40, Some(0)) {
        let fan = rd32(&b, 24);
        let tmax = rd32(&b, 28);
        let twarn = rd32(&b, 32);
        g.fan_rpm_max = (fan > 0).then_some(fan);
        g.temp_max = (tmax > 0 && tmax < 2000).then_some(tmax as f32 / 10.0);
        g.temp_warn = (twarn > 0 && twarn < 2000).then_some(twarn as f32 / 10.0);
    }
    g
}

// =================================================================================================
// NVML (dynamically loaded)
// =================================================================================================

type Dev = *mut c_void;

pub struct Nvml {
    lib: HINSTANCE,
    syms: Mutex<HashMap<&'static str, usize>>,
    pub driver: String,
    pub cuda: String,
}

unsafe impl Send for Nvml {}
unsafe impl Sync for Nvml {}

impl Nvml {
    pub fn load() -> Option<Nvml> {
        let mut paths = vec!["nvml.dll".to_string()];
        if let Some(pf) = env_var("ProgramW6432").or_else(|| env_var("ProgramFiles")) {
            paths.push(format!("{}\\NVIDIA Corporation\\NVSMI\\nvml.dll", pf));
        }
        let lib = paths.iter().map(|p| unsafe { LoadLibraryW(wz(p).as_ptr()) }).find(|&h| h != 0)?;
        let n = Nvml { lib, syms: Mutex::new(HashMap::new()), driver: String::new(), cuda: String::new() };
        unsafe {
            let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(n.sym("nvmlInit_v2").or_else(|| n.sym("nvmlInit"))?);
            if init() != 0 {
                return None;
            }
        }
        let mut n = n;
        n.driver = n.sys_string("nvmlSystemGetDriverVersion").unwrap_or_default();
        unsafe {
            if let Some(p) = n.sym("nvmlSystemGetCudaDriverVersion_v2").or_else(|| n.sym("nvmlSystemGetCudaDriverVersion")) {
                let f: unsafe extern "C" fn(*mut i32) -> i32 = std::mem::transmute(p);
                let mut v = 0i32;
                if f(&mut v) == 0 && v > 0 {
                    n.cuda = format!("{}.{}", v / 1000, (v % 1000) / 10);
                }
            }
        }
        Some(n)
    }

    fn sym(&self, name: &'static str) -> Option<*const c_void> {
        let mut m = self.syms.lock().unwrap();
        if let Some(&p) = m.get(name) {
            return (p != 0).then_some(p as *const c_void);
        }
        let mut z = name.as_bytes().to_vec();
        z.push(0);
        let p = unsafe { GetProcAddress(self.lib, z.as_ptr()) } as usize;
        m.insert(name, p);
        (p != 0).then_some(p as *const c_void)
    }

    fn sys_string(&self, name: &'static str) -> Option<String> {
        unsafe {
            let f: unsafe extern "C" fn(*mut u8, u32) -> i32 = std::mem::transmute(self.sym(name)?);
            let mut b = [0u8; 96];
            (f(b.as_mut_ptr(), 96) == 0).then(|| cstr(&b))
        }
    }

    pub fn count(&self) -> u32 {
        unsafe {
            let Some(p) = self.sym("nvmlDeviceGetCount_v2").or_else(|| self.sym("nvmlDeviceGetCount")) else { return 0 };
            let f: unsafe extern "C" fn(*mut u32) -> i32 = std::mem::transmute(p);
            let mut n = 0;
            if f(&mut n) == 0 {
                n
            } else {
                0
            }
        }
    }

    pub fn handle(&self, i: u32) -> Option<Dev> {
        unsafe {
            let f: unsafe extern "C" fn(u32, *mut Dev) -> i32 = std::mem::transmute(self.sym("nvmlDeviceGetHandleByIndex_v2").or_else(|| self.sym("nvmlDeviceGetHandleByIndex"))?);
            let mut h: Dev = std::ptr::null_mut();
            (f(i, &mut h) == 0 && !h.is_null()).then_some(h)
        }
    }

    fn u32_of(&self, name: &'static str, h: Dev) -> Option<u32> {
        unsafe {
            let f: unsafe extern "C" fn(Dev, *mut u32) -> i32 = std::mem::transmute(self.sym(name)?);
            let mut v = 0u32;
            (f(h, &mut v) == 0).then_some(v)
        }
    }

    fn u32_arg(&self, name: &'static str, h: Dev, arg: u32) -> Option<u32> {
        unsafe {
            let f: unsafe extern "C" fn(Dev, u32, *mut u32) -> i32 = std::mem::transmute(self.sym(name)?);
            let mut v = 0u32;
            (f(h, arg, &mut v) == 0).then_some(v)
        }
    }

    fn dev_string(&self, name: &'static str, h: Dev) -> Option<String> {
        unsafe {
            let f: unsafe extern "C" fn(Dev, *mut u8, u32) -> i32 = std::mem::transmute(self.sym(name)?);
            let mut b = [0u8; 96];
            (f(h, b.as_mut_ptr(), 96) == 0).then(|| cstr(&b))
        }
    }

    /// PCI (bus, device) of a device handle, used to match DXGI adapters.
    pub fn pci(&self, h: Dev) -> Option<(u32, u32)> {
        unsafe {
            let f: unsafe extern "C" fn(Dev, *mut u8) -> i32 = std::mem::transmute(self.sym("nvmlDeviceGetPciInfo_v3").or_else(|| self.sym("nvmlDeviceGetPciInfo_v2"))?);
            let mut b = [0u8; 128];
            (f(h, b.as_mut_ptr()) == 0).then(|| (rd32(&b, 20), rd32(&b, 24)))
        }
    }

    pub fn statics(&self, h: Dev) -> NvStatic {
        let mut s = NvStatic { driver: self.driver.clone(), cuda: self.cuda.clone(), ..Default::default() };
        s.name = self.dev_string("nvmlDeviceGetName", h).unwrap_or_default();
        s.vbios = self.dev_string("nvmlDeviceGetVbiosVersion", h).unwrap_or_default();
        unsafe {
            if let Some(p) = self.sym("nvmlDeviceGetDriverModel_v2").or_else(|| self.sym("nvmlDeviceGetDriverModel")) {
                let f: unsafe extern "C" fn(Dev, *mut u32, *mut u32) -> i32 = std::mem::transmute(p);
                let (mut c, mut pend) = (0u32, 0u32);
                if f(h, &mut c, &mut pend) == 0 {
                    s.driver_model = match c {
                        0 => "WDDM",
                        1 => "TCC",
                        2 => "MCDM",
                        _ => "",
                    };
                }
            }
            if let Some(p) = self.sym("nvmlDeviceGetCudaComputeCapability") {
                let f: unsafe extern "C" fn(Dev, *mut i32, *mut i32) -> i32 = std::mem::transmute(p);
                let (mut a, mut b) = (0i32, 0i32);
                if f(h, &mut a, &mut b) == 0 {
                    s.compute_cap = format!("{}.{}", a, b);
                }
            }
        }
        s.bus_width = self.u32_of("nvmlDeviceGetMemoryBusWidth", h);
        s.cores = self.u32_of("nvmlDeviceGetNumGpuCores", h);
        s.power_default_w = self.u32_of("nvmlDeviceGetPowerManagementDefaultLimit", h).map(|v| v as f32 / 1000.0);
        s.temp_shutdown = self.u32_arg("nvmlDeviceGetTemperatureThreshold", h, 0).map(|v| v as f32);
        s.temp_slowdown = self.u32_arg("nvmlDeviceGetTemperatureThreshold", h, 1).map(|v| v as f32);
        s.sm_clock_max = self.u32_arg("nvmlDeviceGetMaxClockInfo", h, 1);
        s.mem_clock_max = self.u32_arg("nvmlDeviceGetMaxClockInfo", h, 2);
        s.pcie_gen_max = self.u32_of("nvmlDeviceGetMaxPcieLinkGeneration", h);
        s.pcie_width_max = self.u32_of("nvmlDeviceGetMaxPcieLinkWidth", h);
        s
    }

    fn procs(&self, name: &'static str, h: Dev) -> Vec<(u32, Option<u64>)> {
        let mut out = Vec::new();
        unsafe {
            let Some(p) = self.sym(name) else { return out };
            let f: unsafe extern "C" fn(Dev, *mut u32, *mut u8) -> i32 = std::mem::transmute(p);
            let mut buf = vec![0u8; 24 * 256];
            let mut n = 256u32;
            if f(h, &mut n, buf.as_mut_ptr()) == 0 {
                for i in 0..(n as usize).min(256) {
                    let pid = rd32(&buf, i * 24);
                    let mem = rd64(&buf, i * 24 + 8);
                    out.push((pid, (mem != u64::MAX && mem != 0).then_some(mem)));
                }
            }
        }
        out
    }

    pub fn sample(&self, h: Dev, t: &mut GpuTelemetry) {
        t.temp = self.u32_arg("nvmlDeviceGetTemperature", h, 0).map(|v| v as f32);
        t.power_w = self.u32_of("nvmlDeviceGetPowerUsage", h).map(|v| v as f32 / 1000.0);
        t.power_limit_w = self.u32_of("nvmlDeviceGetEnforcedPowerLimit", h).map(|v| v as f32 / 1000.0);
        if let (Some(p), Some(l)) = (t.power_w, t.power_limit_w) {
            if l > 0.0 {
                t.power_pct = Some(p / l * 100.0);
            }
        }
        t.fan_pct = self.u32_of("nvmlDeviceGetFanSpeed", h).map(|v| v as f32);
        t.clock_gfx = self.u32_arg("nvmlDeviceGetClockInfo", h, 0);
        t.clock_sm = self.u32_arg("nvmlDeviceGetClockInfo", h, 1);
        t.clock_mem = self.u32_arg("nvmlDeviceGetClockInfo", h, 2);
        t.clock_video = self.u32_arg("nvmlDeviceGetClockInfo", h, 3);
        t.pstate = self.u32_of("nvmlDeviceGetPerformanceState", h).filter(|&v| v < 32);
        t.pcie_tx = self.u32_arg("nvmlDeviceGetPcieThroughput", h, 0).map(|v| v as f64 * 1024.0);
        t.pcie_rx = self.u32_arg("nvmlDeviceGetPcieThroughput", h, 1).map(|v| v as f64 * 1024.0);
        t.pcie_gen = self.u32_of("nvmlDeviceGetCurrPcieLinkGeneration", h);
        t.pcie_width = self.u32_of("nvmlDeviceGetCurrPcieLinkWidth", h);
        unsafe {
            if let Some(p) = self.sym("nvmlDeviceGetUtilizationRates") {
                let f: unsafe extern "C" fn(Dev, *mut [u32; 2]) -> i32 = std::mem::transmute(p);
                let mut u = [0u32; 2];
                if f(h, &mut u) == 0 {
                    t.util_mem = Some(u[1] as f32);
                }
            }
            for (name, slot) in [("nvmlDeviceGetEncoderUtilization", 0), ("nvmlDeviceGetDecoderUtilization", 1)] {
                if let Some(p) = self.sym(name) {
                    let f: unsafe extern "C" fn(Dev, *mut u32, *mut u32) -> i32 = std::mem::transmute(p);
                    let (mut u, mut per) = (0u32, 0u32);
                    if f(h, &mut u, &mut per) == 0 {
                        if slot == 0 {
                            t.enc = Some(u as f32);
                        } else {
                            t.dec = Some(u as f32);
                        }
                    }
                }
            }
            if let Some(p) = self.sym("nvmlDeviceGetEncoderStats") {
                let f: unsafe extern "C" fn(Dev, *mut u32, *mut u32, *mut u32) -> i32 = std::mem::transmute(p);
                let (mut n, mut fps, mut lat) = (0u32, 0u32, 0u32);
                if f(h, &mut n, &mut fps, &mut lat) == 0 {
                    t.enc_sessions = Some(n);
                    t.enc_fps = Some(fps);
                }
            }
            if let Some(p) = self.sym("nvmlDeviceGetCurrentClocksEventReasons").or_else(|| self.sym("nvmlDeviceGetCurrentClocksThrottleReasons")) {
                let f: unsafe extern "C" fn(Dev, *mut u64) -> i32 = std::mem::transmute(p);
                let mut m = 0u64;
                if f(h, &mut m) == 0 {
                    t.throttle = Some(m);
                }
            }
            // memory: v2 adds the driver-reserved amount
            let mut got = false;
            if let Some(p) = self.sym("nvmlDeviceGetMemoryInfo_v2") {
                let f: unsafe extern "C" fn(Dev, *mut u8) -> i32 = std::mem::transmute(p);
                let mut b = [0u8; 40];
                b[..4].copy_from_slice(&(40u32 | (2 << 24)).to_le_bytes());
                if f(h, b.as_mut_ptr()) == 0 {
                    t.mem_total = Some(rd64(&b, 8));
                    t.mem_reserved = Some(rd64(&b, 16));
                    t.mem_used = Some(rd64(&b, 32));
                    got = true;
                }
            }
            if !got {
                if let Some(p) = self.sym("nvmlDeviceGetMemoryInfo") {
                    let f: unsafe extern "C" fn(Dev, *mut [u64; 3]) -> i32 = std::mem::transmute(p);
                    let mut m = [0u64; 3];
                    if f(h, &mut m) == 0 {
                        t.mem_total = Some(m[0]);
                        t.mem_used = Some(m[2]);
                    }
                }
            }
        }
        t.nv_compute = self.procs("nvmlDeviceGetComputeRunningProcesses_v3", h);
        if t.nv_compute.is_empty() {
            t.nv_compute = self.procs("nvmlDeviceGetComputeRunningProcesses_v2", h);
        }
        t.nv_graphics = self.procs("nvmlDeviceGetGraphicsRunningProcesses_v3", h);
        if t.nv_graphics.is_empty() {
            t.nv_graphics = self.procs("nvmlDeviceGetGraphicsRunningProcesses_v2", h);
        }
    }

    fn energy_mj(&self, h: Dev) -> Option<u64> {
        unsafe {
            let f: unsafe extern "C" fn(Dev, *mut u64) -> i32 = std::mem::transmute(self.sym("nvmlDeviceGetTotalEnergyConsumption")?);
            let mut v = 0u64;
            (f(h, &mut v) == 0).then_some(v)
        }
    }
}

fn cstr(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).trim().to_string()
}

// =================================================================================================
// Monitor: owned by the sampler thread
// =================================================================================================

struct AdapterState {
    luid: u64,
    kmt: Option<Kmt>,
    info: Arc<GpuInfo>,
    nv: Option<usize>,
    energy0: Option<u64>,
    bw_prev: Option<(u64, f64)>,
}

pub struct GpuMonitor {
    nvml: Option<Nvml>,
    nv_handles: Vec<(Dev, Option<(u32, u32)>)>,
    adapters: Vec<AdapterState>,
}

unsafe impl Send for GpuMonitor {}

impl GpuMonitor {
    /// `adapters`: (luid, vendor id, DXGI description) for every adapter the sampler shows.
    pub fn new(adapters: &[(u64, u32, String)]) -> GpuMonitor {
        let need_nvml = adapters.iter().any(|a| a.1 == 0x10DE);
        if need_nvml {
            crate::crash::step("reading: NVIDIA's library (nvml.dll)");
        }
        let nvml = if need_nvml { Nvml::load() } else { None };
        // a driver's DLL may have put its own handler for crashes
        crate::crash::arm();
        crate::crash::step("reading: details of the graphics card, from its driver");
        let mut nv_handles = Vec::new();
        if let Some(n) = &nvml {
            for i in 0..n.count() {
                if let Some(h) = n.handle(i) {
                    nv_handles.push((h, n.pci(h)));
                }
            }
        }
        let mut used = HashSet::new();
        let mut list = Vec::new();
        for (luid, vendor, desc) in adapters {
            let kmt = Kmt::open(*luid);
            let mut info = adapter_static(*luid, kmt.as_ref(), *vendor);
            let mut nv = None;
            if let Some(n) = &nvml {
                if *vendor == 0x10DE {
                    // match by PCI location, then by name
                    let by_pci = info.pci.and_then(|(b, d, _)| nv_handles.iter().position(|(_, p)| *p == Some((b, d))));
                    let by_name = || nv_handles.iter().enumerate().position(|(i, (h, _))| !used.contains(&i) && n.dev_string("nvmlDeviceGetName", *h).map(|s| desc.contains(s.as_str()) || s.contains(desc.as_str())).unwrap_or(false));
                    if let Some(i) = by_pci.or_else(by_name) {
                        used.insert(i);
                        nv = Some(i);
                        info.nv = Some(n.statics(nv_handles[i].0));
                    }
                }
            }
            let energy0 = nv.and_then(|i| nvml.as_ref().and_then(|n| n.energy_mj(nv_handles[i].0)));
            list.push(AdapterState { luid: *luid, kmt, info: Arc::new(info), nv, energy0, bw_prev: None });
        }
        GpuMonitor { nvml, nv_handles, adapters: list }
    }

    pub fn info(&self, luid: u64) -> Arc<GpuInfo> {
        self.adapters.iter().find(|a| a.luid == luid).map(|a| a.info.clone()).unwrap_or_default()
    }

    pub fn sample(&mut self, luid: u64) -> GpuTelemetry {
        let mut t = GpuTelemetry::default();
        let Some(a) = self.adapters.iter_mut().find(|a| a.luid == luid) else { return t };
        let mut src = Vec::new();
        if let (Some(n), Some(i)) = (&self.nvml, a.nv) {
            let h = self.nv_handles[i].0;
            n.sample(h, &mut t);
            if let (Some(e0), Some(e)) = (a.energy0, n.energy_mj(h)) {
                t.energy_j = Some(e.saturating_sub(e0) as f64 / 1000.0);
            }
            src.push("NVML");
        }
        if let Some(k) = &a.kmt {
            let mut any = false;
            if let Some(b) = k.query(QAI_ADAPTERPERFDATA, 64, Some(0)) {
                let mem_freq = rd64(&b, 8);
                let bw = rd64(&b, 32);
                let fan = rd32(&b, 48);
                let power = rd32(&b, 52);
                let temp = rd32(&b, 56);
                if t.temp.is_none() && temp > 0 && temp < 2000 {
                    t.temp = Some(temp as f32 / 10.0);
                    any = true;
                }
                if fan > 0 {
                    t.fan_rpm = Some(fan);
                    any = true;
                }
                if t.power_pct.is_none() && power > 0 && power <= 2000 {
                    t.power_pct = Some(power as f32 / 10.0);
                    any = true;
                }
                if t.clock_mem.is_none() && mem_freq > 0 {
                    t.clock_mem = Some((mem_freq / 1_000_000) as u32);
                    any = true;
                }
                // MemoryBandwidth is a running byte counter: rate = delta / time
                let now = qpc_secs();
                if bw > 0 {
                    if let Some((pb, pt)) = a.bw_prev {
                        if bw >= pb && now > pt {
                            t.mem_bw = Some((bw - pb) as f64 / (now - pt));
                        }
                    }
                    a.bw_prev = Some((bw, now));
                }
            }
            for n in a.info.nodes.iter() {
                if let Some(b) = k.query(QAI_NODEPERFDATA, 56, Some(n.ordinal)) {
                    let f = rd64(&b, 8) as f32 / 1e6;
                    let m = rd64(&b, 16) as f32 / 1e6;
                    if f > 0.0 || m > 0.0 {
                        t.node_clocks.push((n.ordinal, f, m));
                        any = true;
                    }
                }
            }
            if t.clock_gfx.is_none() {
                // fall back to the 3D node's clock
                if let Some(n3d) = a.info.nodes.iter().find(|n| n.engine_type == "3D") {
                    if let Some(c) = t.node_clocks.iter().find(|c| c.0 == n3d.ordinal) {
                        t.clock_gfx = Some(c.1 as u32);
                    }
                }
            }
            if any {
                src.push("D3DKMT");
            }
        }
        t.source = if src.is_empty() { "PDH only".into() } else { format!("{} + PDH", src.join(" + ")) };
        t
    }
}

// =================================================================================================
// Introspection (background thread)
// =================================================================================================

#[derive(Clone, Default)]
pub struct IntroTarget {
    pub pid: u32,
    pub create: u64,
    pub name: String,
    pub path: String,
    pub cmdline: String,
    pub gpu_mem: u64,
}

#[derive(Clone, Default, Debug)]
pub struct ModelInfo {
    pub name: String,
    pub path: String,
    pub file_size: u64,
    pub format: &'static str,
    pub kind: &'static str,
    pub arch: String,
    pub quant: String,
    pub params: String,
    pub layers: Option<u32>,
    pub ctx_train: Option<u32>,
    pub ctx: Option<u32>,
    pub embd: Option<u32>,
    pub heads: Option<u32>,
    pub heads_kv: Option<u32>,
    pub head_dim: Option<u32>,
    pub kv_bytes: Option<u64>,
    pub evidence: Vec<&'static str>,
    pub vram: Option<u64>,
    pub source: String,
    pub state: String,
}

impl ModelInfo {
    pub fn confirmed(&self) -> bool {
        self.evidence.iter().filter(|e| matches!(**e, "api" | "mapped" | "cmdline")).count() >= 2
    }
    fn compute_kv(&mut self) {
        let ctx = self.ctx.or(self.ctx_train);
        if let (Some(l), Some(c), Some(kv), Some(hd)) = (self.layers, ctx, self.heads_kv.or(self.heads), self.head_dim) {
            self.kv_bytes = Some(2 * l as u64 * c as u64 * kv as u64 * hd as u64 * 2);
        }
    }
}

#[derive(Clone, Default)]
pub struct ServerInfo {
    pub kind: &'static str,
    pub port: u16,
    pub detail: Vec<(String, String)>,
}

#[derive(Clone, Default)]
pub struct ProcIntro {
    pub pid: u32,
    pub create: u64,
    pub kind: &'static str,
    pub runtimes: Vec<&'static str>,
    pub gpu_modules: Vec<String>,
    pub models: Vec<ModelInfo>,
    pub servers: Vec<ServerInfo>,
    pub mapped_scanned: bool,
    pub error: String,
}

/// Shared between the UI (writes targets) and the introspector thread (publishes results).
#[derive(Default)]
pub struct IntroShared {
    pub active: AtomicBool,
    pub targets: Mutex<(Vec<IntroTarget>, Option<u32>)>,
    pub results: Mutex<Arc<HashMap<u32, Arc<ProcIntro>>>>,
    pub generation: AtomicU64,
    pub hwnd: AtomicU64,
    pub quit: AtomicBool,
}

pub const WM_APP_INTRO: u32 = 0x8000 + 4;

const RUNTIMES: [(&str, &str); 38] = [
    ("nvcuda.dll", "CUDA"),
    ("cudart64", "CUDA"),
    ("cublas", "cuBLAS"),
    ("cudnn", "cuDNN"),
    ("nvinfer", "TensorRT"),
    ("amdhip64", "HIP"),
    ("opencl.dll", "OpenCL"),
    ("vulkan-1.dll", "Vulkan"),
    ("d3d12.dll", "Direct3D 12"),
    ("d3d11.dll", "Direct3D 11"),
    ("d3d9.dll", "Direct3D 9"),
    ("opengl32.dll", "OpenGL"),
    ("directml.dll", "DirectML"),
    ("onnxruntime", "ONNX Runtime"),
    ("ggml", "ggml"),
    ("llama.dll", "llama.cpp"),
    ("libllama", "llama.cpp"),
    ("torch_cuda", "PyTorch"),
    ("c10_cuda", "PyTorch"),
    ("torch_cpu", "PyTorch"),
    ("tensorflow", "TensorFlow"),
    ("openvino", "OpenVINO"),
    ("python3", "Python"),
    ("nvencodeapi64", "NVENC"),
    ("nvcuvid", "NVDEC"),
    ("amfrt64", "AMD AMF"),
    ("libmfxhw64", "Intel QSV"),
    ("mfplat.dll", "Media Foundation"),
    ("libcef", "Chromium"),
    ("chrome_elf.dll", "Chromium"),
    ("msedge.dll", "Chromium"),
    ("embeddedbrowserwebview", "WebView2"),
    ("xul.dll", "Gecko"),
    ("unityplayer.dll", "Unity"),
    ("nvngx", "DLSS"),
    ("ffx_", "FidelityFX"),
    ("libxess", "XeSS"),
    ("wpfgfx", "WPF"),
];

const MODEL_EXT: [(&str, &str); 7] = [(".gguf", "GGUF"), (".safetensors", "safetensors"), (".onnx", "ONNX"), (".pt", "PyTorch"), (".pth", "PyTorch"), (".ckpt", "checkpoint"), (".engine", "TensorRT engine")];

fn model_format(path: &str) -> Option<&'static str> {
    let l = path.to_ascii_lowercase();
    if let Some((_, f)) = MODEL_EXT.iter().find(|(e, _)| l.ends_with(e)) {
        return Some(f);
    }
    // Ollama blobs have no extension
    if l.contains("\\.ollama\\models\\blobs\\sha256-") || l.contains("/.ollama/models/blobs/sha256-") {
        return Some("GGUF");
    }
    None
}

pub fn classify(name: &str, runtimes: &[&str], has_llm: bool, has_model: bool) -> &'static str {
    let n = name.to_ascii_lowercase();
    let has = |r: &str| runtimes.contains(&r);
    if n == "dwm.exe" {
        return "Compositor";
    }
    if has_llm || has("ggml") || has("llama.cpp") || n.starts_with("ollama") || n.contains("lm studio") || n.starts_with("llama-") {
        return "AI · LLM";
    }
    if has_model || ["PyTorch", "ONNX Runtime", "DirectML", "TensorFlow", "OpenVINO", "TensorRT", "cuDNN"].iter().any(|r| has(r)) {
        return "AI";
    }
    if has("Unity") || has("DLSS") || has("FidelityFX") || has("XeSS") || n.contains("-win64-shipping") {
        return "3D / game";
    }
    if has("Chromium") || has("WebView2") || has("Gecko") {
        return "Browser";
    }
    if has("NVENC") || has("NVDEC") || has("AMD AMF") || has("Intel QSV") {
        return "Video";
    }
    if (has("CUDA") || has("HIP") || has("OpenCL")) && !has("Direct3D 12") && !has("Direct3D 11") && !has("Vulkan") {
        return "Compute";
    }
    if ["csrss.exe", "explorer.exe", "searchhost.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe", "textinputhost.exe", "system", "lockapp.exe"].contains(&n.as_str()) {
        return "System";
    }
    "Graphics"
}

/// Tokens of a Windows command line (quotes respected).
fn split_cmdline(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    let mut any = false;
    for c in s.chars() {
        match c {
            '"' => {
                q = !q;
                any = true;
            }
            ' ' | '\t' if !q => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            _ => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Model paths and runtime context size from the command line.
fn cmdline_models(cmd: &str) -> (Vec<(String, &'static str)>, Option<u32>) {
    let t = split_cmdline(cmd);
    let mut out: Vec<(String, &'static str)> = Vec::new();
    let mut ctx = None;
    for i in 0..t.len() {
        let a = t[i].as_str();
        let next = t.get(i + 1).map(|s| s.as_str());
        match a {
            "-m" | "--model" | "--model-path" | "--model_path" | "--mmproj" => {
                if let Some(p) = next {
                    out.push((p.to_string(), "cmdline"));
                }
            }
            "-c" | "--ctx-size" | "--ctx_size" | "--n_ctx" | "--context-length" => {
                ctx = next.and_then(|v| v.parse().ok()).filter(|&v: &u32| v > 0);
            }
            _ => {
                if let Some(v) = a.strip_prefix("--model=") {
                    out.push((v.to_string(), "cmdline"));
                } else if let Some(v) = a.strip_prefix("--ctx-size=") {
                    ctx = v.parse().ok();
                } else if i > 0 && model_format(a).is_some() && !out.iter().any(|(p, _)| p == a) {
                    out.push((a.to_string(), "path-arg"));
                }
            }
        }
    }
    out.retain(|(p, _)| std::path::Path::new(p).is_file());
    (out, ctx)
}

// ---------------------------------------------------------------------------------- GGUF / safetensors

fn ftype_name(t: u32) -> &'static str {
    match t {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4",
        _ => "",
    }
}

#[derive(Clone, Debug)]
enum GVal {
    U(u64),
    I(i64),
    F(f64),
    S(String),
    FirstU(u64),
    Other,
}

struct GgufReader<R: Read + Seek> {
    r: R,
}

impl<R: Read + Seek> GgufReader<R> {
    fn u32(&mut self) -> Option<u32> {
        let mut b = [0u8; 4];
        self.r.read_exact(&mut b).ok()?;
        Some(u32::from_le_bytes(b))
    }
    fn u64(&mut self) -> Option<u64> {
        let mut b = [0u8; 8];
        self.r.read_exact(&mut b).ok()?;
        Some(u64::from_le_bytes(b))
    }
    fn skip(&mut self, n: u64) -> Option<()> {
        self.r.seek(SeekFrom::Current(n as i64)).ok().map(|_| ())
    }
    fn string(&mut self, keep: bool) -> Option<String> {
        let n = self.u64()?;
        if n > 1 << 24 {
            return None;
        }
        if !keep {
            self.skip(n)?;
            return Some(String::new());
        }
        let mut b = vec![0u8; n as usize];
        self.r.read_exact(&mut b).ok()?;
        Some(String::from_utf8_lossy(&b).into_owned())
    }
    fn scalar(&mut self, ty: u32) -> Option<GVal> {
        Some(match ty {
            0 | 1 | 7 => {
                let mut b = [0u8; 1];
                self.r.read_exact(&mut b).ok()?;
                if ty == 1 {
                    GVal::I(b[0] as i8 as i64)
                } else {
                    GVal::U(b[0] as u64)
                }
            }
            2 | 3 => {
                let mut b = [0u8; 2];
                self.r.read_exact(&mut b).ok()?;
                GVal::U(u16::from_le_bytes(b) as u64)
            }
            4 => GVal::U(self.u32()? as u64),
            5 => GVal::I(self.u32()? as i32 as i64),
            6 => GVal::F(f32::from_bits(self.u32()?) as f64),
            8 => GVal::S(self.string(true)?),
            10 => GVal::U(self.u64()?),
            11 => GVal::I(self.u64()? as i64),
            12 => GVal::F(f64::from_bits(self.u64()?)),
            _ => return None,
        })
    }
    fn value(&mut self, ty: u32) -> Option<GVal> {
        if ty != 9 {
            return self.scalar(ty);
        }
        let ety = self.u32()?;
        let n = self.u64()?;
        let size = match ety {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4 | 5 | 6 => 4,
            10 | 11 | 12 => 8,
            _ => 0,
        };
        if size > 0 {
            // keep the first element (per-layer arrays such as head_count_kv)
            if n == 0 {
                return Some(GVal::Other);
            }
            let first = self.scalar(ety)?;
            self.skip((n - 1) * size)?;
            return Some(match first {
                GVal::U(v) => GVal::FirstU(v),
                GVal::I(v) => GVal::FirstU(v.max(0) as u64),
                _ => GVal::Other,
            });
        }
        if ety == 8 {
            for _ in 0..n {
                self.string(false)?;
            }
            return Some(GVal::Other);
        }
        None
    }
}

pub fn parse_gguf(path: &str) -> Option<ModelInfo> {
    let f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mut g = GgufReader { r: std::io::BufReader::with_capacity(1 << 16, f) };
    let mut magic = [0u8; 4];
    g.r.read_exact(&mut magic).ok()?;
    if &magic != b"GGUF" {
        return None;
    }
    let version = g.u32()?;
    if !(2..=3).contains(&version) {
        return None;
    }
    let _tensors = g.u64()?;
    let kvs = g.u64()?;
    let mut kv: HashMap<String, GVal> = HashMap::new();
    for _ in 0..kvs.min(100_000) {
        let key = g.string(true)?;
        let ty = g.u32()?;
        let v = g.value(ty)?;
        if !key.starts_with("tokenizer.") {
            kv.insert(key, v);
        }
    }
    let s = |k: &str| match kv.get(k) {
        Some(GVal::S(s)) => s.clone(),
        _ => String::new(),
    };
    let u = |k: &str| match kv.get(k) {
        Some(GVal::U(v)) | Some(GVal::FirstU(v)) => Some(*v as u32),
        Some(GVal::I(v)) if *v >= 0 => Some(*v as u32),
        _ => None,
    };
    let arch = s("general.architecture");
    let a = |k: &str| format!("{}.{}", arch, k);
    let mut m = ModelInfo { path: path.to_string(), file_size: size, format: "GGUF", ..Default::default() };
    m.name = s("general.name");
    if m.name.is_empty() {
        m.name = file_name(path).to_string();
    }
    m.quant = u("general.file_type").map(|t| ftype_name(t).to_string()).unwrap_or_default();
    m.params = s("general.size_label");
    m.layers = u(&a("block_count"));
    m.ctx_train = u(&a("context_length"));
    m.embd = u(&a("embedding_length"));
    m.heads = u(&a("attention.head_count"));
    m.heads_kv = u(&a("attention.head_count_kv"));
    m.head_dim = u(&a("attention.key_length")).or_else(|| match (m.embd, m.heads) {
        (Some(e), Some(h)) if h > 0 => Some(e / h),
        _ => None,
    });
    m.kind = if arch.contains("clip") || arch.contains("mmproj") {
        "vision projector"
    } else if arch.contains("bert") || arch.contains("nomic") || m.name.to_ascii_lowercase().contains("embed") {
        "embedding"
    } else if arch.contains("whisper") {
        "speech"
    } else {
        "LLM"
    };
    m.arch = arch;
    m.compute_kv();
    Some(m)
}

fn parse_safetensors(path: &str) -> Option<ModelInfo> {
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    let mut b = [0u8; 8];
    f.read_exact(&mut b).ok()?;
    let n = u64::from_le_bytes(b);
    if n == 0 || n > 64 << 20 {
        return None;
    }
    let mut hdr = vec![0u8; n as usize];
    f.read_exact(&mut hdr).ok()?;
    let j = Json::parse(&String::from_utf8_lossy(&hdr))?;
    let mut params: u64 = 0;
    let mut dtypes: HashMap<String, u64> = HashMap::new();
    if let Json::Obj(items) = &j {
        for (k, v) in items {
            if k == "__metadata__" {
                continue;
            }
            let count: u64 = v.get("shape").map(|s| s.arr().iter().map(|d| d.num() as u64).product()).unwrap_or(0);
            params += count;
            *dtypes.entry(v.get("dtype").map(|d| d.str().to_string()).unwrap_or_default()).or_default() += count;
        }
    }
    let dtype = dtypes.into_iter().max_by_key(|d| d.1).map(|d| d.0).unwrap_or_default();
    Some(ModelInfo {
        name: file_name(path).to_string(),
        path: path.to_string(),
        file_size: size,
        format: "safetensors",
        kind: "weights",
        quant: dtype,
        params: if params >= 1_000_000_000 { format!("{:.1}B", params as f64 / 1e9) } else if params > 0 { format!("{:.0}M", params as f64 / 1e6) } else { String::new() },
        ..Default::default()
    })
}

fn describe_model(path: &str, fmt: &'static str) -> ModelInfo {
    let parsed = match fmt {
        "GGUF" => parse_gguf(path),
        "safetensors" => parse_safetensors(path),
        _ => None,
    };
    parsed.unwrap_or_else(|| ModelInfo {
        name: file_name(path).to_string(),
        path: path.to_string(),
        file_size: std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
        format: fmt,
        kind: "model",
        ..Default::default()
    })
}

// ---------------------------------------------------------------------------------- mapped files

#[repr(C)]
#[derive(Default)]
struct MemInfo {
    base: usize,
    alloc_base: usize,
    alloc_protect: u32,
    partition: u16,
    region: usize,
    state: u32,
    protect: u32,
    ty: u32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn VirtualQueryEx(p: HANDLE, addr: usize, info: *mut MemInfo, len: usize) -> usize;
    fn K32GetMappedFileNameW(p: HANDLE, addr: usize, name: *mut u16, size: u32) -> u32;
}

/// Files mapped into the process address space (llama.cpp and friends mmap their weights).
fn mapped_files(pid: u32, dos: &[(String, String)]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, pid);
        if h == 0 {
            return Err("access denied".into());
        }
        let mut addr = 0usize;
        let mut seen = HashSet::new();
        let mut buf = vec![0u16; 1024];
        for _ in 0..200_000 {
            let mut mi = MemInfo::default();
            if VirtualQueryEx(h, addr, &mut mi, std::mem::size_of::<MemInfo>()) == 0 {
                break;
            }
            if mi.ty == 0x40000 && mi.state == 0x1000 && seen.insert(mi.alloc_base) {
                let n = K32GetMappedFileNameW(h, mi.base, buf.as_mut_ptr(), buf.len() as u32);
                if n > 0 {
                    out.push(hw::nt_to_dos(&from_wide(&buf[..n as usize]), dos));
                }
            }
            let next = mi.base.wrapping_add(mi.region);
            if next <= addr || mi.region == 0 {
                break;
            }
            addr = next;
        }
        CloseHandle(h);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------- tiny JSON

#[derive(Clone, Debug)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(s: &str) -> Option<Json> {
        let b = s.as_bytes();
        let mut i = 0;
        let v = Self::val(b, &mut i, 0)?;
        Some(v)
    }
    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    }
    fn val(b: &[u8], i: &mut usize, depth: u32) -> Option<Json> {
        if depth > 64 {
            return None;
        }
        Self::ws(b, i);
        match *b.get(*i)? {
            b'{' => {
                *i += 1;
                let mut v = Vec::new();
                loop {
                    Self::ws(b, i);
                    if *b.get(*i)? == b'}' {
                        *i += 1;
                        return Some(Json::Obj(v));
                    }
                    let Json::Str(k) = Self::val(b, i, depth + 1)? else { return None };
                    Self::ws(b, i);
                    if *b.get(*i)? != b':' {
                        return None;
                    }
                    *i += 1;
                    let x = Self::val(b, i, depth + 1)?;
                    v.push((k, x));
                    Self::ws(b, i);
                    if *b.get(*i)? == b',' {
                        *i += 1;
                    }
                }
            }
            b'[' => {
                *i += 1;
                let mut v = Vec::new();
                loop {
                    Self::ws(b, i);
                    if *b.get(*i)? == b']' {
                        *i += 1;
                        return Some(Json::Arr(v));
                    }
                    v.push(Self::val(b, i, depth + 1)?);
                    Self::ws(b, i);
                    if *b.get(*i)? == b',' {
                        *i += 1;
                    }
                }
            }
            b'"' => {
                *i += 1;
                let mut out: Vec<u8> = Vec::new();
                while *i < b.len() {
                    let c = b[*i];
                    *i += 1;
                    match c {
                        b'"' => return Some(Json::Str(String::from_utf8_lossy(&out).into_owned())),
                        b'\\' => {
                            let e = *b.get(*i)?;
                            *i += 1;
                            match e {
                                b'n' => out.push(b'\n'),
                                b't' => out.push(b'\t'),
                                b'r' => {}
                                b'u' => {
                                    let hex = std::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
                                    *i += 4;
                                    let cp = u32::from_str_radix(hex, 16).ok()?;
                                    let ch = char::from_u32(cp).unwrap_or('?');
                                    let mut tmp = [0u8; 4];
                                    out.extend_from_slice(ch.encode_utf8(&mut tmp).as_bytes());
                                }
                                other => out.push(other),
                            }
                        }
                        _ => out.push(c),
                    }
                }
                None
            }
            b't' => {
                *i += 4;
                Some(Json::Bool(true))
            }
            b'f' => {
                *i += 5;
                Some(Json::Bool(false))
            }
            b'n' => {
                *i += 4;
                Some(Json::Null)
            }
            _ => {
                let st = *i;
                while *i < b.len() && matches!(b[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    *i += 1;
                }
                std::str::from_utf8(&b[st..*i]).ok()?.parse().ok().map(Json::Num)
            }
        }
    }
    pub fn get(&self, k: &str) -> Option<&Json> {
        match self {
            Json::Obj(v) => v.iter().find(|(kk, _)| kk == k).map(|(_, x)| x),
            _ => None,
        }
    }
    pub fn str(&self) -> &str {
        match self {
            Json::Str(s) => s,
            _ => "",
        }
    }
    pub fn num(&self) -> f64 {
        match self {
            Json::Num(n) => *n,
            _ => 0.0,
        }
    }
    pub fn arr(&self) -> &[Json] {
        match self {
            Json::Arr(v) => v,
            _ => &[],
        }
    }
    pub fn s(&self, k: &str) -> String {
        self.get(k).map(|v| v.str().to_string()).unwrap_or_default()
    }
    pub fn n(&self, k: &str) -> Option<f64> {
        match self.get(k) {
            Some(Json::Num(n)) => Some(*n),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------- HTTP (GET only)

#[repr(C)]
struct SockAddr6 {
    family: u16,
    port: u16,
    flow: u32,
    addr: [u8; 16],
    scope: u32,
}

#[link(name = "ws2_32", kind = "raw-dylib")]
extern "system" {
    fn WSAStartup(ver: u16, data: *mut u8) -> i32;
    fn socket(af: i32, ty: i32, proto: i32) -> usize;
    fn connect(s: usize, addr: *const u8, len: i32) -> i32;
    fn send(s: usize, buf: *const u8, len: i32, flags: i32) -> i32;
    fn recv(s: usize, buf: *mut u8, len: i32, flags: i32) -> i32;
    fn closesocket(s: usize) -> i32;
    fn setsockopt(s: usize, level: i32, name: i32, val: *const u8, len: i32) -> i32;
}

/// GET http://localhost:port/path with short timeouts. Only called for ports the process is
/// already listening on, so the connect never waits on a closed port.
fn http_get(port: u16, v6: bool, path: &str) -> Option<String> {
    unsafe {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let mut d = [0u8; 512];
            WSAStartup(0x202, d.as_mut_ptr());
        });
        let s = socket(if v6 { 23 } else { 2 }, 1, 6);
        if s == usize::MAX {
            return None;
        }
        let to: u32 = 700;
        setsockopt(s, 0xffff, 0x1005, &to as *const u32 as *const u8, 4);
        setsockopt(s, 0xffff, 0x1006, &to as *const u32 as *const u8, 4);
        let ok = if v6 {
            let mut a = SockAddr6 { family: 23, port: port.to_be(), flow: 0, addr: [0; 16], scope: 0 };
            a.addr[15] = 1;
            connect(s, &a as *const SockAddr6 as *const u8, std::mem::size_of::<SockAddr6>() as i32) == 0
        } else {
            let mut a = [0u8; 16];
            a[0..2].copy_from_slice(&2u16.to_le_bytes());
            a[2..4].copy_from_slice(&port.to_be_bytes());
            a[4..8].copy_from_slice(&[127, 0, 0, 1]);
            connect(s, a.as_ptr(), 16) == 0
        };
        if !ok {
            closesocket(s);
            return None;
        }
        let req = format!("GET {} HTTP/1.1\r\nHost: localhost:{}\r\nUser-Agent: RustyTaskManager\r\nAccept: application/json\r\nConnection: close\r\n\r\n", path, port);
        send(s, req.as_ptr(), req.len() as i32, 0);
        let mut data = Vec::new();
        let mut buf = [0u8; 16384];
        loop {
            let n = recv(s, buf.as_mut_ptr(), buf.len() as i32, 0);
            if n <= 0 {
                break;
            }
            data.extend_from_slice(&buf[..n as usize]);
            if data.len() > 4 << 20 {
                break;
            }
        }
        closesocket(s);
        let text = String::from_utf8_lossy(&data).into_owned();
        let (head, body) = text.split_once("\r\n\r\n")?;
        if !head.starts_with("HTTP/1.") || !head.split_whitespace().nth(1).map(|c| c.starts_with('2')).unwrap_or(false) {
            return None;
        }
        if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
            // de-chunk
            let mut out = String::new();
            let mut rest = body;
            while let Some((len, tail)) = rest.split_once("\r\n") {
                let n = usize::from_str_radix(len.trim(), 16).ok()?;
                if n == 0 || tail.len() < n {
                    break;
                }
                out.push_str(&tail[..n]);
                rest = tail[n..].trim_start_matches("\r\n");
            }
            return Some(out);
        }
        Some(body.to_string())
    }
}

// ---------------------------------------------------------------------------------- the thread

struct Cached {
    create: u64,
    modules_at: f64,
    mapped_at: f64,
    intro: ProcIntro,
    cmd_models: Vec<ModelInfo>,
    mapped_models: Vec<ModelInfo>,
}

pub fn spawn_introspector(shared: Arc<IntroShared>) {
    let _ = std::thread::Builder::new().name("gpu-introspect".into()).spawn(move || {
        let mut cache: HashMap<u32, Cached> = HashMap::new();
        let mut model_cache: HashMap<(String, u64), ModelInfo> = HashMap::new();
        let mut dos = hw::dos_device_map();
        let mut conns_at = -100.0;
        let mut listen: HashMap<u32, Vec<(u16, bool)>> = HashMap::new();
        let mut api_at = -100.0;
        let mut api_models: Vec<(String, ModelInfo)> = Vec::new(); // (server kind, model)
        let mut server_info: HashMap<u32, Vec<ServerInfo>> = HashMap::new();
        loop {
            if shared.quit.load(Ordering::Relaxed) {
                return;
            }
            if !shared.active.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(400));
                continue;
            }
            let (targets, selected) = shared.targets.lock().unwrap().clone();
            let now = qpc_secs();
            let mut changed = false;
            let alive: HashSet<u32> = targets.iter().map(|t| t.pid).collect();
            cache.retain(|pid, _| alive.contains(pid));

            // ---- listening ports (for API probes) ----
            if now - conns_at > 10.0 {
                conns_at = now;
                listen.clear();
                for c in hw::connections() {
                    if c.tcp && c.state == 2 && (c.local == "0.0.0.0" || c.local == "127.0.0.1" || c.local == "::" || c.local == "::1") {
                        listen.entry(c.pid).or_default().push((c.local_port, c.v6));
                    }
                }
                dos = hw::dos_device_map();
            }

            for t in targets.iter() {
                let c = cache.entry(t.pid).or_insert_with(|| Cached { create: t.create, modules_at: -1e9, mapped_at: -1e9, intro: ProcIntro { pid: t.pid, create: t.create, ..Default::default() }, cmd_models: Vec::new(), mapped_models: Vec::new() });
                if c.create != t.create {
                    *c = Cached { create: t.create, modules_at: -1e9, mapped_at: -1e9, intro: ProcIntro { pid: t.pid, create: t.create, ..Default::default() }, cmd_models: Vec::new(), mapped_models: Vec::new() };
                }
                // modules -> runtimes (every 20 s)
                if now - c.modules_at > 20.0 {
                    c.modules_at = now;
                    let mods = deep::modules(t.pid, &mut |_| Default::default());
                    let mut rts: Vec<&'static str> = Vec::new();
                    let mut gm = Vec::new();
                    for m in mods.iter() {
                        let l = m.name.to_ascii_lowercase();
                        if let Some((_, r)) = RUNTIMES.iter().find(|(k, _)| l.starts_with(k) || (k.len() > 6 && l.contains(k))) {
                            if !rts.contains(r) {
                                rts.push(r);
                            }
                            if gm.len() < 40 {
                                gm.push(m.name.clone());
                            }
                        }
                    }
                    let tn = t.name.to_ascii_lowercase();
                    if tn.contains("-win64-shipping") && !rts.contains(&"Unreal Engine") {
                        rts.push("Unreal Engine");
                    }
                    c.intro.error = if mods.is_empty() && t.pid > 4 { "Modules not readable (protected process or administrator rights needed)".into() } else { String::new() };
                    c.intro.runtimes = rts;
                    c.intro.gpu_modules = gm;
                    // command line models
                    let (paths, ctx) = cmdline_models(&t.cmdline);
                    c.cmd_models = paths
                        .into_iter()
                        .filter_map(|(p, ev)| {
                            let known = model_format(&p);
                            let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                            let mut m = model_cache.entry((p.clone(), size)).or_insert_with(|| describe_model(&p, known.unwrap_or("GGUF"))).clone();
                            // an argument without a model extension only counts if it really is GGUF
                            if known.is_none() && m.arch.is_empty() {
                                return None;
                            }
                            m.evidence = vec![ev];
                            if ctx.is_some() {
                                m.ctx = ctx;
                                m.compute_kv();
                            }
                            Some(m)
                        })
                        .collect();
                    changed = true;
                }
                // mapped model files: selected process every 5 s, AI-looking ones every 15 s
                let ai = c.intro.runtimes.iter().any(|r| matches!(*r, "ggml" | "llama.cpp" | "ONNX Runtime" | "PyTorch" | "DirectML" | "TensorFlow" | "OpenVINO" | "TensorRT")) || !c.cmd_models.is_empty() || t.name.to_ascii_lowercase().starts_with("ollama");
                let period = if selected == Some(t.pid) { 5.0 } else if ai { 15.0 } else { f64::INFINITY };
                if now - c.mapped_at > period {
                    c.mapped_at = now;
                    match mapped_files(t.pid, &dos) {
                        Ok(files) => {
                            c.intro.mapped_scanned = true;
                            c.mapped_models = files
                                .into_iter()
                                .filter_map(|p| {
                                    let fmt = model_format(&p)?;
                                    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                                    let mut m = model_cache.entry((p.clone(), size)).or_insert_with(|| describe_model(&p, fmt)).clone();
                                    // extension-less Ollama blobs: keep only real GGUF files
                                    if fmt == "GGUF" && m.arch.is_empty() && !p.to_ascii_lowercase().ends_with(".gguf") {
                                        return None;
                                    }
                                    m.evidence = vec!["mapped"];
                                    Some(m)
                                })
                                .collect();
                        }
                        Err(e) => {
                            if c.intro.error.is_empty() {
                                c.intro.error = tf!("Mapped files not readable ({0})", e);
                            }
                        }
                    }
                    changed = true;
                }
            }

            // ---- local model servers (every 5 s) ----
            if now - api_at > 5.0 {
                api_at = now;
                api_models.clear();
                server_info.clear();
                for t in targets.iter() {
                    let Some(ports) = listen.get(&t.pid) else { continue };
                    let n = t.name.to_ascii_lowercase();
                    let rts = cache.get(&t.pid).map(|c| c.intro.runtimes.clone()).unwrap_or_default();
                    for &(port, v6) in ports {
                        if n.starts_with("ollama") || port == 11434 {
                            if let Some(j) = http_get(port, v6, "/api/ps").and_then(|b| Json::parse(&b)) {
                                let mut si = ServerInfo { kind: "Ollama", port, detail: Vec::new() };
                                for m in j.get("models").map(|m| m.arr()).unwrap_or(&[]) {
                                    let d = m.get("details");
                                    let mut mi = ModelInfo {
                                        name: m.s("name"),
                                        format: "GGUF",
                                        kind: "LLM",
                                        arch: d.map(|d| d.s("family")).unwrap_or_default(),
                                        quant: d.map(|d| d.s("quantization_level")).unwrap_or_default(),
                                        params: d.map(|d| d.s("parameter_size")).unwrap_or_default(),
                                        file_size: m.n("size").unwrap_or(0.0) as u64,
                                        vram: m.n("size_vram").map(|v| v as u64),
                                        ctx: m.n("context_length").map(|v| v as u32),
                                        evidence: vec!["api"],
                                        source: tf!("Ollama :{0}", port),
                                        state: m.s("expires_at").get(11..16).map(|t| tf!("loaded, unloads at {0}", t)).unwrap_or_else(|| "loaded".into()),
                                        ..Default::default()
                                    };
                                    mi.compute_kv();
                                    si.detail.push((mi.name.clone(), mi.vram.map(|v| tf!("{0} in VRAM", fmt_bytes(v))).unwrap_or_default()));
                                    api_models.push(("ollama".into(), mi));
                                }
                                if si.detail.is_empty() {
                                    si.detail.push(("Loaded models".into(), "none".into()));
                                }
                                server_info.entry(t.pid).or_default().push(si);
                            }
                        } else if n.contains("lm studio") || n.starts_with("lms") || port == 1234 {
                            if let Some(j) = http_get(port, v6, "/api/v0/models").and_then(|b| Json::parse(&b)) {
                                let mut si = ServerInfo { kind: "LM Studio", port, detail: Vec::new() };
                                for m in j.get("data").map(|m| m.arr()).unwrap_or(&[]) {
                                    if m.s("state") != "loaded" {
                                        continue;
                                    }
                                    let ty = m.s("type");
                                    let mi = ModelInfo {
                                        name: m.s("id"),
                                        format: if m.s("compatibility_type") == "mlx" { "MLX" } else { "GGUF" },
                                        kind: if ty == "embeddings" { "embedding" } else { "LLM" },
                                        arch: m.s("arch"),
                                        quant: m.s("quantization"),
                                        ctx: m.n("loaded_context_length").map(|v| v as u32),
                                        ctx_train: m.n("max_context_length").map(|v| v as u32),
                                        evidence: vec!["api"],
                                        source: tf!("LM Studio :{0}", port),
                                        state: "loaded".into(),
                                        ..Default::default()
                                    };
                                    si.detail.push((mi.name.clone(), mi.ctx.map(|c| tf!("ctx {0}", c)).unwrap_or_default()));
                                    api_models.push(("lmstudio".into(), mi));
                                }
                                server_info.entry(t.pid).or_default().push(si);
                            }
                        } else if rts.iter().any(|r| *r == "ggml" || *r == "llama.cpp") || n.starts_with("llama-server") {
                            if let Some(j) = http_get(port, v6, "/props").and_then(|b| Json::parse(&b)) {
                                let mut si = ServerInfo { kind: "llama.cpp server", port, detail: Vec::new() };
                                let ctx = j.get("default_generation_settings").and_then(|d| d.n("n_ctx")).map(|v| v as u32);
                                if let Some(c) = ctx {
                                    si.detail.push(("Context".into(), c.to_string()));
                                }
                                if let Some(s) = j.n("total_slots") {
                                    si.detail.push(("Slots".into(), format!("{:.0}", s)));
                                }
                                if let Some(slots) = http_get(port, v6, "/slots").and_then(|b| Json::parse(&b)) {
                                    let busy = slots.arr().iter().filter(|s| matches!(s.get("is_processing"), Some(Json::Bool(true)))).count();
                                    si.detail.push(("Busy slots".into(), busy.to_string()));
                                }
                                let mp = j.s("model_path");
                                if !mp.is_empty() {
                                    si.detail.push(("Model".into(), file_name(&mp).to_string()));
                                }
                                let bi = j.s("build_info");
                                if !bi.is_empty() {
                                    si.detail.push(("Build".into(), bi));
                                }
                                if let Some(c) = cache.get_mut(&t.pid) {
                                    for m in c.cmd_models.iter_mut().chain(c.mapped_models.iter_mut()) {
                                        if ctx.is_some() {
                                            m.ctx = ctx;
                                            m.compute_kv();
                                        }
                                        if !m.evidence.contains(&"api") && (mp.is_empty() || mp.eq_ignore_ascii_case(&m.path) || file_name(&mp).eq_ignore_ascii_case(file_name(&m.path))) {
                                            m.evidence.push("api");
                                        }
                                    }
                                }
                                server_info.entry(t.pid).or_default().push(si);
                                break;
                            }
                        }
                    }
                }
                changed = true;
            }

            // ---- assemble ----
            if changed {
                // API models belong to the server family process holding the most GPU memory
                let mut owner: HashMap<&str, u32> = HashMap::new();
                for fam in ["ollama", "lmstudio"] {
                    let best = targets
                        .iter()
                        .filter(|t| {
                            let n = t.name.to_ascii_lowercase();
                            if fam == "ollama" {
                                n.starts_with("ollama")
                            } else {
                                n.contains("lm studio") || n.starts_with("lms") || n.contains("llmster")
                            }
                        })
                        .max_by_key(|t| t.gpu_mem);
                    if let Some(b) = best {
                        owner.insert(fam, b.pid);
                    }
                }
                let mut map: HashMap<u32, Arc<ProcIntro>> = HashMap::new();
                for t in targets.iter() {
                    let Some(c) = cache.get(&t.pid) else { continue };
                    let mut intro = c.intro.clone();
                    // merge models: same path => combine evidence
                    let mut models: Vec<ModelInfo> = Vec::new();
                    for m in c.cmd_models.iter().chain(c.mapped_models.iter()) {
                        if let Some(e) = models.iter_mut().find(|x| x.path.eq_ignore_ascii_case(&m.path)) {
                            for ev in m.evidence.iter() {
                                if !e.evidence.contains(ev) {
                                    e.evidence.push(ev);
                                }
                            }
                        } else {
                            models.push(m.clone());
                        }
                    }
                    for (fam, am) in api_models.iter() {
                        if owner.get(fam.as_str()) != Some(&t.pid) {
                            continue;
                        }
                        // a single local model + a single API model of the same family => same model
                        let fam_count = api_models.iter().filter(|(f, _)| f == fam).count();
                        if fam_count == 1 && models.len() == 1 && models[0].format == "GGUF" {
                            let m = &mut models[0];
                            m.evidence.push("api");
                            m.name = am.name.clone();
                            m.vram = am.vram;
                            m.source = am.source.clone();
                            m.state = am.state.clone();
                            if am.ctx.is_some() {
                                m.ctx = am.ctx;
                                m.compute_kv();
                            }
                        } else {
                            models.push(am.clone());
                        }
                    }
                    intro.servers = server_info.get(&t.pid).cloned().unwrap_or_default();
                    let has_llm = models.iter().any(|m| m.kind == "LLM");
                    intro.kind = classify(&t.name, &intro.runtimes, has_llm, !models.is_empty());
                    intro.models = models;
                    map.insert(t.pid, Arc::new(intro));
                }
                *shared.results.lock().unwrap() = Arc::new(map);
                shared.generation.fetch_add(1, Ordering::Relaxed);
                let h = shared.hwnd.load(Ordering::Relaxed) as isize;
                if h != 0 {
                    unsafe { PostMessageW(h, WM_APP_INTRO, 0, 0) };
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1000));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cmdline_split() {
        let t = split_cmdline(r#""C:\a b\llama-server.exe" -m "D:\m x\q.gguf" -c 8192"#);
        assert_eq!(t, vec![r"C:\a b\llama-server.exe", "-m", r"D:\m x\q.gguf", "-c", "8192"]);
    }
    #[test]
    fn json_basic() {
        let j = Json::parse(r#"{"models":[{"name":"a","size_vram":12,"details":{"family":"llama"}}]}"#).unwrap();
        let m = &j.get("models").unwrap().arr()[0];
        assert_eq!(m.s("name"), "a");
        assert_eq!(m.n("size_vram"), Some(12.0));
        assert_eq!(m.get("details").unwrap().s("family"), "llama");
    }
}

