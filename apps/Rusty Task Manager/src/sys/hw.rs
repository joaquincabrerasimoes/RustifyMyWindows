//! Performance counters (PDH), physical disks, network adapters and GPUs.
use crate::ffi::*;
use crate::util::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;

// ---------------------------------------------------------------------------------------------
// PDH wrapper
// ---------------------------------------------------------------------------------------------

pub struct Pdh {
    q: isize,
    counters: Vec<isize>,
    buf: Vec<u8>,
}

impl Pdh {
    pub fn new() -> Self {
        let mut q = 0isize;
        unsafe { PdhOpenQueryW(std::ptr::null(), 0, &mut q) };
        Pdh { q, counters: Vec::new(), buf: vec![0u8; 64 * 1024] }
    }
    /// Returns a counter index (or usize::MAX if the counter does not exist).
    pub fn add(&mut self, path: &str) -> usize {
        if self.q == 0 {
            return usize::MAX;
        }
        let w = wz(path);
        let mut c = 0isize;
        let r = unsafe { PdhAddEnglishCounterW(self.q, w.as_ptr(), 0, &mut c) };
        if r != 0 {
            return usize::MAX;
        }
        self.counters.push(c);
        self.counters.len() - 1
    }
    pub fn collect(&mut self) {
        if self.q != 0 {
            unsafe { PdhCollectQueryData(self.q) };
        }
    }
    pub fn value(&self, idx: usize) -> Option<f64> {
        let c = *self.counters.get(idx)?;
        let mut v = PDH_FMT_COUNTERVALUE { CStatus: 0, value: 0.0 };
        let r = unsafe { PdhGetFormattedCounterValue(c, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, null_mut(), &mut v) };
        if r == 0 && (v.CStatus == 0 || v.CStatus == 1) {
            Some(v.value)
        } else {
            None
        }
    }
    pub fn array(&mut self, idx: usize, mut f: impl FnMut(&str, f64)) {
        let Some(&c) = self.counters.get(idx) else { return };
        unsafe {
            loop {
                let mut size = self.buf.len() as u32;
                let mut count = 0u32;
                let r = PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE | PDH_FMT_NOCAP100, &mut size, &mut count, self.buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W);
                if r == PDH_MORE_DATA {
                    self.buf = vec![0u8; size as usize + 4096];
                    continue;
                }
                if r != 0 {
                    return;
                }
                let items = std::slice::from_raw_parts(self.buf.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize);
                let mut name_buf = String::new();
                for it in items {
                    if it.FmtValue.CStatus != 0 && it.FmtValue.CStatus != 1 {
                        continue;
                    }
                    name_buf.clear();
                    let mut p = it.szName;
                    while *p != 0 {
                        if let Some(ch) = char::from_u32(*p as u32) {
                            name_buf.push(ch);
                        }
                        p = p.add(1);
                    }
                    f(&name_buf, it.FmtValue.value);
                }
                return;
            }
        }
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        if self.q != 0 {
            unsafe { PdhCloseQuery(self.q) };
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Physical disks
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct DiskStatic {
    pub index: u32,
    pub letters: String,
    pub model: String,
    pub kind: String,
    pub size: u64,
    pub system: bool,
    pub pagefile: bool,
    pub removable: bool,
}

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;

pub fn disk_static(index: u32, letters: &str) -> DiskStatic {
    let mut d = DiskStatic { index, letters: letters.to_string(), ..Default::default() };
    let path = wz(&format!("\\\\.\\PhysicalDrive{}", index));
    unsafe {
        let h = CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null_mut(), OPEN_EXISTING, 0, 0);
        if h != INVALID_HANDLE_VALUE {
            let mut out = vec![0u8; 4096];
            let mut ret = 0u32;
            let q: [u32; 3] = [0, 0, 0]; // StorageDeviceProperty, PropertyStandardQuery
            let mut bus = 0u32;
            if DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, q.as_ptr() as *const c_void, 12, out.as_mut_ptr() as *mut c_void, 4096, &mut ret, null_mut()) != 0 {
                let rd = |o: usize| u32::from_le_bytes(out[o..o + 4].try_into().unwrap()) as usize;
                d.removable = out[10] != 0;
                let get = |off: usize| -> String {
                    if off == 0 || off >= out.len() {
                        return String::new();
                    }
                    let end = out[off..].iter().position(|&b| b == 0).map(|e| off + e).unwrap_or(out.len());
                    String::from_utf8_lossy(&out[off..end]).trim().to_string()
                };
                let vendor = get(rd(12));
                let product = get(rd(16));
                d.model = if vendor.is_empty() || product.starts_with(&vendor) { product } else { format!("{} {}", vendor, product) };
                bus = rd(28) as u32;
            }
            let q: [u32; 3] = [7, 0, 0]; // StorageDeviceSeekPenaltyProperty
            let mut seek = None;
            if DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, q.as_ptr() as *const c_void, 12, out.as_mut_ptr() as *mut c_void, 4096, &mut ret, null_mut()) != 0 && ret >= 9 {
                seek = Some(out[8] != 0);
            }
            if DeviceIoControl(h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, std::ptr::null(), 0, out.as_mut_ptr() as *mut c_void, 4096, &mut ret, null_mut()) != 0 && ret >= 32 {
                d.size = u64::from_le_bytes(out[24..32].try_into().unwrap());
            }
            CloseHandle(h);
            let bus_s = match bus {
                17 => "NVMe",
                7 => "USB",
                11 => "SATA",
                10 => "SAS",
                3 => "ATA",
                8 => "RAID",
                1 => "SCSI",
                12 => "SD",
                13 => "MMC",
                14 => tr!("Virtual"),
                15 => tr!("File Backed Virtual"),
                _ => "",
            };
            let media = if d.removable || bus == 7 {
                tr!("Removable")
            } else {
                match seek {
                    Some(false) => "SSD",
                    Some(true) => "HDD",
                    None => tr!("Disk"),
                }
            };
            d.kind = if bus_s.is_empty() { media.to_string() } else { format!("{} ({})", media, bus_s) };
        }
    }
    let sysdrive = env_var("SystemDrive").unwrap_or_else(|| "C:".into()).to_uppercase();
    d.system = letters.to_uppercase().split_whitespace().any(|l| l == sysdrive);
    if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management", KEY_READ) {
        if let Some(RegVal::Multi(files)) = reg_query(&k, "ExistingPageFiles") {
            for f in files {
                let f = f.trim_start_matches("\\??\\").to_uppercase();
                if letters.to_uppercase().split_whitespace().any(|l| f.starts_with(l)) {
                    d.pagefile = true;
                }
            }
        }
    }
    d
}

#[derive(Clone, Default, Debug)]
pub struct Volume {
    pub letter: String,
    pub label: String,
    pub fs: String,
    pub total: u64,
    pub free: u64,
    pub kind: u32,
}

pub fn volumes() -> Vec<Volume> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = format!("{}:", (b'A' + i as u8) as char);
        let root = wz(&format!("{}\\", letter));
        let kind = unsafe { GetDriveTypeW(root.as_ptr()) };
        if kind != 2 && kind != 3 {
            continue; // removable or fixed only
        }
        let mut v = Volume { letter, kind, ..Default::default() };
        unsafe {
            let (mut a, mut t, mut f) = (0u64, 0u64, 0u64);
            if GetDiskFreeSpaceExW(root.as_ptr(), &mut a, &mut t, &mut f) == 0 {
                continue;
            }
            v.total = t;
            v.free = f;
            let mut name = [0u16; 128];
            let mut fs = [0u16; 32];
            GetVolumeInformationW(root.as_ptr(), name.as_mut_ptr(), 128, null_mut(), null_mut(), null_mut(), fs.as_mut_ptr(), 32);
            v.label = from_wide(&name);
            v.fs = from_wide(&fs);
        }
        out.push(v);
    }
    out
}

/// Maps NT device names ("\Device\HarddiskVolume3") to drive letters ("C:").
pub fn dos_device_map() -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = format!("{}:", (b'A' + i as u8) as char);
        let w = wz(&letter);
        let mut buf = [0u16; 512];
        let n = unsafe { QueryDosDeviceW(w.as_ptr(), buf.as_mut_ptr(), 512) };
        if n > 0 {
            out.push((from_wide(&buf), letter));
        }
    }
    out
}

pub fn nt_to_dos(path: &str, map: &[(String, String)]) -> String {
    for (dev, letter) in map {
        if path.len() > dev.len() && path[..dev.len()].eq_ignore_ascii_case(dev) && path.as_bytes()[dev.len()] == b'\\' {
            return format!("{}{}", letter, &path[dev.len()..]);
        }
    }
    path.to_string()
}

// ---------------------------------------------------------------------------------------------
// Network adapters
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct NetStatic {
    pub luid: u64,
    pub index: u32,
    pub alias: String,
    pub description: String,
    pub kind: &'static str,
    pub ipv4: String,
    pub ipv6: String,
    pub link_speed: u64,
    pub mac: String,
}

#[derive(Clone, Copy, Default)]
pub struct NetCounters {
    pub luid: u64,
    pub in_octets: u64,
    pub out_octets: u64,
}

/// Returns (static info, counters) for interesting adapters (hardware, up, not loopback/filter).
pub fn net_adapters() -> Vec<(NetStatic, NetCounters)> {
    let mut out = Vec::new();
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = null_mut();
        if GetIfTable2(&mut t) != 0 || t.is_null() {
            return out;
        }
        let n = (*t).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), n);
        for r in rows {
            let hw = r.InterfaceAndOperStatusFlags & 1 != 0;
            let filter = r.InterfaceAndOperStatusFlags & 2 != 0;
            if filter || r.Type == 24 || r.Type == 131 || !hw && r.OperStatus != 1 {
                continue;
            }
            if r.OperStatus != 1 {
                continue;
            }
            let alias = from_wide(&r.Alias);
            let desc = from_wide(&r.Description);
            if alias.is_empty() || desc.contains("Virtual Switch Extension") || desc.contains("Filter") || alias.starts_with("vSwitch") {
                continue;
            }
            // Windows' own VPN plumbing ("WAN Miniport (IP)", "Minipuerto WAN (IP)"), always there and never used by itself
            if desc.contains("WAN") && desc.to_lowercase().contains("minip") {
                continue;
            }
            let kind = match r.Type {
                71 => "Wi-Fi",
                6 => "Ethernet",
                23 | 243 | 244 => tr!("Cellular"),
                _ => tr!("Network"),
            };
            let mac = r.PhysicalAddress[..(r.PhysicalAddressLength as usize).min(8)].iter().map(|b| format!("{:02X}", b)).collect::<Vec<_>>().join("-");
            out.push((
                NetStatic {
                    luid: r.InterfaceLuid,
                    index: r.InterfaceIndex,
                    alias,
                    description: from_wide(&r.Description),
                    kind,
                    ipv4: String::new(),
                    ipv6: String::new(),
                    link_speed: r.ReceiveLinkSpeed.max(r.TransmitLinkSpeed),
                    mac,
                },
                NetCounters { luid: r.InterfaceLuid, in_octets: r.InOctets, out_octets: r.OutOctets },
            ));
        }
        FreeMibTable(t as *mut c_void);
        // addresses
        let mut ut: *mut MIB_UNICASTIPADDRESS_TABLE = null_mut();
        if GetUnicastIpAddressTable(0, &mut ut) == 0 && !ut.is_null() {
            let n = (*ut).NumEntries as usize;
            let rows = std::slice::from_raw_parts((*ut).Table.as_ptr(), n);
            for r in rows {
                let fam = u16::from_le_bytes([r.Address[0], r.Address[1]]);
                if let Some((ns, _)) = out.iter_mut().find(|(s, _)| s.luid == r.InterfaceLuid) {
                    if fam == 2 && ns.ipv4.is_empty() {
                        let a = u32::from_le_bytes(r.Address[4..8].try_into().unwrap());
                        ns.ipv4 = fmt_ipv4(a);
                    } else if fam == 23 {
                        let mut a = [0u8; 16];
                        a.copy_from_slice(&r.Address[8..24]);
                        let s = fmt_ipv6(&a);
                        // prefer global over link-local
                        if ns.ipv6.is_empty() || ns.ipv6.starts_with("fe80") && !s.starts_with("fe80") {
                            ns.ipv6 = s;
                        }
                    }
                }
            }
            FreeMibTable(ut as *mut c_void);
        }
    }
    out
}

pub fn net_counters() -> Vec<NetCounters> {
    let mut out = Vec::new();
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = null_mut();
        if GetIfTable2(&mut t) != 0 || t.is_null() {
            return out;
        }
        let n = (*t).NumEntries as usize;
        for r in std::slice::from_raw_parts((*t).Table.as_ptr(), n) {
            out.push(NetCounters { luid: r.InterfaceLuid, in_octets: r.InOctets, out_octets: r.OutOctets });
        }
        FreeMibTable(t as *mut c_void);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// TCP / UDP connection tables
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Conn {
    pub pid: u32,
    pub tcp: bool,
    pub v6: bool,
    pub local: String,
    pub local_port: u16,
    pub remote: String,
    pub remote_port: u16,
    pub state: u32,
}

pub fn tcp_state_name(s: u32) -> &'static str {
    match s {
        1 => tr!("Closed"),
        2 => tr!("Listening"),
        3 => tr!("SYN sent"),
        4 => tr!("SYN received"),
        5 => tr!("Established"),
        6 => tr!("FIN wait 1"),
        7 => tr!("FIN wait 2"),
        8 => tr!("Close wait"),
        9 => tr!("Closing"),
        10 => tr!("Last ACK"),
        11 => tr!("Time wait"),
        12 => tr!("Delete TCB"),
        _ => "",
    }
}

fn port(p: u32) -> u16 {
    u16::from_be(p as u16)
}

pub fn connections() -> Vec<Conn> {
    let mut out = Vec::new();
    unsafe {
        for (af, v6) in [(2u32, false), (23u32, true)] {
            // TCP_TABLE_OWNER_PID_ALL = 5
            let mut size = 0u32;
            GetExtendedTcpTable(null_mut(), &mut size, 0, af, 5, 0);
            let mut buf = vec![0u32; size as usize / 4 + 64];
            size = (buf.len() * 4) as u32;
            if GetExtendedTcpTable(buf.as_mut_ptr() as *mut c_void, &mut size, 0, af, 5, 0) == 0 {
                let n = buf[0] as usize;
                if !v6 {
                    for i in 0..n {
                        let r = &buf[1 + i * 6..1 + i * 6 + 6];
                        out.push(Conn {
                            pid: r[5],
                            tcp: true,
                            v6,
                            local: fmt_ipv4(r[1]),
                            local_port: port(r[2]),
                            remote: fmt_ipv4(r[3]),
                            remote_port: port(r[4]),
                            state: r[0],
                        });
                    }
                } else {
                    let bytes = std::slice::from_raw_parts(buf.as_ptr().add(1) as *const u8, n * 56);
                    for i in 0..n {
                        let r = &bytes[i * 56..i * 56 + 56];
                        let rd = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().unwrap());
                        let mut la = [0u8; 16];
                        la.copy_from_slice(&r[0..16]);
                        let mut ra = [0u8; 16];
                        ra.copy_from_slice(&r[24..40]);
                        out.push(Conn {
                            pid: rd(52),
                            tcp: true,
                            v6,
                            local: fmt_ipv6(&la),
                            local_port: port(rd(20)),
                            remote: fmt_ipv6(&ra),
                            remote_port: port(rd(44)),
                            state: rd(48),
                        });
                    }
                }
            }
            // UDP_TABLE_OWNER_PID = 1
            let mut size = 0u32;
            GetExtendedUdpTable(null_mut(), &mut size, 0, af, 1, 0);
            let mut buf = vec![0u32; size as usize / 4 + 64];
            size = (buf.len() * 4) as u32;
            if GetExtendedUdpTable(buf.as_mut_ptr() as *mut c_void, &mut size, 0, af, 1, 0) == 0 {
                let n = buf[0] as usize;
                if !v6 {
                    for i in 0..n {
                        let r = &buf[1 + i * 3..1 + i * 3 + 3];
                        out.push(Conn { pid: r[2], tcp: false, v6, local: fmt_ipv4(r[0]), local_port: port(r[1]), remote: String::new(), remote_port: 0, state: 0 });
                    }
                } else {
                    let bytes = std::slice::from_raw_parts(buf.as_ptr().add(1) as *const u8, n * 28);
                    for i in 0..n {
                        let r = &bytes[i * 28..i * 28 + 28];
                        let mut la = [0u8; 16];
                        la.copy_from_slice(&r[0..16]);
                        let rd = |o: usize| u32::from_le_bytes(r[o..o + 4].try_into().unwrap());
                        out.push(Conn { pid: rd(24), tcp: false, v6, local: fmt_ipv6(&la), local_port: port(rd(20)), remote: String::new(), remote_port: 0, state: 0 });
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// GPUs (DXGI for names/memory sizes; PDH "GPU Engine" counters for utilisation)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Default, Debug)]
pub struct GpuStatic {
    pub name: String,
    pub luid: u64,
    pub dedicated: u64,
    pub shared: u64,
    pub driver_version: String,
    pub driver_date: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub subsys_id: u32,
    pub revision: u32,
}

pub fn gpus() -> Vec<GpuStatic> {
    let mut out = Vec::new();
    unsafe {
        // IID_IDXGIFactory1 {770aae78-f26f-4dba-a829-253c83d1b387}
        let iid = GUID::new(0x770aae78, 0xf26f, 0x4dba, [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87]);
        let mut f: *mut c_void = null_mut();
        if CreateDXGIFactory1(&iid, &mut f) < 0 || f.is_null() {
            return out;
        }
        let fvt = *(f as *const *const usize);
        type EnumAdapters1 = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        type GetDesc1 = unsafe extern "system" fn(*mut c_void, *mut u8) -> i32;
        let enum1: EnumAdapters1 = std::mem::transmute(*fvt.add(12));
        let frel: Release = std::mem::transmute(*fvt.add(2));
        let mut i = 0;
        loop {
            let mut a: *mut c_void = null_mut();
            if enum1(f, i, &mut a) < 0 || a.is_null() {
                break;
            }
            let avt = *(a as *const *const usize);
            let desc1: GetDesc1 = std::mem::transmute(*avt.add(10));
            let arel: Release = std::mem::transmute(*avt.add(2));
            let mut d = [0u8; 320];
            if desc1(a, d.as_mut_ptr()) >= 0 {
                let name_w: Vec<u16> = d[..256].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                let rd64 = |o: usize| u64::from_le_bytes(d[o..o + 8].try_into().unwrap());
                let dedicated = rd64(272);
                let shared = rd64(288);
                let luid_lo = u32::from_le_bytes(d[296..300].try_into().unwrap()) as u64;
                let luid_hi = u32::from_le_bytes(d[300..304].try_into().unwrap()) as u64;
                let flags = u32::from_le_bytes(d[304..308].try_into().unwrap());
                let name = from_wide(&name_w);
                let luid = luid_hi << 32 | luid_lo;
                // Indirect-display adapters (virtual monitors from Parsec, Sunshine, RDP, …) are
                // enumerated under the name of the GPU they render on but cannot render
                // themselves: Task Manager hides them, otherwise the real GPU shows up twice.
                let render = crate::sys::gpu::adapter_type_flags(luid).map_or(true, |t| t & 1 != 0);
                if flags & 2 == 0 && render && !name.contains("Microsoft Basic Render") && !out.iter().any(|g: &GpuStatic| g.luid == luid) {
                    let rd32 = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
                    out.push(GpuStatic {
                        name,
                        luid,
                        dedicated,
                        shared,
                        vendor_id: rd32(256),
                        device_id: rd32(260),
                        subsys_id: rd32(264),
                        revision: rd32(268),
                        ..Default::default()
                    });
                }
            }
            arel(a);
            i += 1;
        }
        frel(f);
    }
    // driver info from the Video class keys
    if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}", KEY_READ) {
        for sub in reg_subkeys(&k) {
            if sub.len() != 4 {
                continue;
            }
            if let Some(sk) = reg_open(k.0, &sub, KEY_READ) {
                let desc = reg_str(&sk, "DriverDesc").unwrap_or_default();
                if let Some(g) = out.iter_mut().find(|g| g.name == desc && g.driver_version.is_empty()) {
                    g.driver_version = reg_str(&sk, "DriverVersion").unwrap_or_default();
                    g.driver_date = reg_str(&sk, "DriverDate").unwrap_or_default();
                    if g.dedicated == 0 {
                        if let Some(RegVal::Qword(q)) = reg_query(&sk, "HardwareInformation.qwMemorySize") {
                            g.dedicated = q;
                        }
                    }
                }
            }
        }
    }
    out
}

/// Parse "pid_1234_luid_0x00000000_0x0000D1F2_phys_0_eng_0_engtype_3D"
pub fn parse_gpu_instance(s: &str) -> (Option<u32>, u64, Option<&str>) {
    let mut pid = None;
    let mut luid = 0u64;
    let mut engtype = None;
    let parts: Vec<&str> = s.split('_').collect();
    let mut i = 0;
    while i < parts.len() {
        match parts[i] {
            "pid" if i + 1 < parts.len() => {
                pid = parts[i + 1].parse().ok();
                i += 2;
            }
            "luid" if i + 2 < parts.len() => {
                let hi = u64::from_str_radix(parts[i + 1].trim_start_matches("0x"), 16).unwrap_or(0);
                let lo = u64::from_str_radix(parts[i + 2].trim_start_matches("0x"), 16).unwrap_or(0);
                luid = hi << 32 | lo;
                i += 3;
            }
            "engtype" => {
                // engine type may itself contain underscores (rare); take the rest
                let start = s.find("engtype_").map(|p| p + 8).unwrap_or(s.len());
                engtype = Some(&s[start..]);
                break;
            }
            _ => i += 1,
        }
    }
    (pid, luid, engtype)
}

pub type GpuEngineMap = HashMap<(u64, String), f64>;

