//! CPU / memory / firmware information.
use crate::ffi::*;
use crate::util::*;
use std::ffi::c_void;

#[derive(Clone, Default, Debug)]
pub struct CpuStatic {
    pub name: String,
    pub base_mhz: u32,
    pub sockets: u32,
    pub cores: u32,
    pub logical: u32,
    pub l1: u64,
    pub l2: u64,
    pub l3: u64,
    pub virtualization: bool,
}

pub fn cpu_static() -> CpuStatic {
    let mut c = CpuStatic::default();
    if let Some(k) = reg_open(HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", KEY_READ) {
        c.name = reg_str(&k, "ProcessorNameString").unwrap_or_default().trim().to_string();
        c.base_mhz = reg_dword(&k, "~MHz").unwrap_or(0);
    }
    unsafe {
        let mut len = 0u32;
        GetLogicalProcessorInformationEx(0xffff, std::ptr::null_mut(), &mut len);
        let mut buf = vec![0u8; len as usize];
        if GetLogicalProcessorInformationEx(0xffff, buf.as_mut_ptr(), &mut len) != 0 {
            let mut off = 0usize;
            while off + 8 <= len as usize {
                let p = buf.as_ptr().add(off);
                let rel = (p as *const u32).read_unaligned();
                let size = (p.add(4) as *const u32).read_unaligned() as usize;
                match rel {
                    0 => c.cores += 1,
                    3 => c.sockets += 1,
                    2 => {
                        let level = *p.add(8);
                        let csize = (p.add(12) as *const u32).read_unaligned() as u64;
                        match level {
                            1 => c.l1 += csize,
                            2 => c.l2 += csize,
                            3 => c.l3 += csize,
                            _ => {}
                        }
                    }
                    _ => {}
                }
                if size == 0 {
                    break;
                }
                off += size;
            }
        }
        c.logical = GetActiveProcessorCount(0xffff);
        // PF_VIRT_FIRMWARE_ENABLED = 21; when a hypervisor is running the CPU flag is hidden,
        // but PF_SECOND_LEVEL_ADDRESS_TRANSLATION (20) is then reported instead.
        c.virtualization = IsProcessorFeaturePresent(21) != 0 || IsProcessorFeaturePresent(20) != 0;
    }
    if c.logical == 0 {
        c.logical = 1;
    }
    c
}

#[derive(Clone, Copy, Default)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
    pub dpc: u64,
    pub interrupt: u64,
}

/// SystemProcessorPerformanceInformation (class 8): one entry per logical CPU.
pub fn cpu_times(n: usize) -> Vec<CpuTimes> {
    let mut buf = vec![0u64; n.max(1) * 6];
    let mut ret = 0u32;
    unsafe {
        NtQuerySystemInformation(8, buf.as_mut_ptr() as *mut c_void, (buf.len() * 8) as u32, &mut ret);
    }
    let count = (ret as usize / 48).min(n.max(1));
    (0..count)
        .map(|i| CpuTimes {
            idle: buf[i * 6],
            kernel: buf[i * 6 + 1],
            user: buf[i * 6 + 2],
            dpc: buf[i * 6 + 3],
            interrupt: buf[i * 6 + 4],
        })
        .collect()
}

#[derive(Clone, Default, Debug)]
pub struct MemStatic {
    pub installed: u64,
    pub speed_mts: u32,
    pub slots_used: u32,
    pub slots_total: u32,
    pub form_factor: String,
    pub mem_type: String,
}

pub fn mem_static() -> MemStatic {
    let mut m = MemStatic::default();
    unsafe {
        let mut kb = 0u64;
        if GetPhysicallyInstalledSystemMemory(&mut kb) != 0 {
            m.installed = kb * 1024;
        }
        // SMBIOS: 'RSMB'
        let sig = u32::from_be_bytes(*b"RSMB");
        let size = GetSystemFirmwareTable(sig, 0, std::ptr::null_mut(), 0);
        if size > 8 {
            let mut buf = vec![0u8; size as usize];
            GetSystemFirmwareTable(sig, 0, buf.as_mut_ptr(), size);
            let len = u32::from_le_bytes(buf[4..8].try_into().unwrap()) as usize;
            let data = &buf[8..(8 + len).min(buf.len())];
            let mut off = 0usize;
            while off + 4 <= data.len() {
                let ty = data[off];
                let flen = data[off + 1] as usize;
                if flen < 4 || off + flen > data.len() {
                    break;
                }
                let s = &data[off..off + flen];
                if ty == 17 && flen >= 0x17 {
                    m.slots_total += 1;
                    let sz = u16::from_le_bytes([s[0x0C], s[0x0D]]);
                    if sz != 0 && sz != 0xFFFF {
                        m.slots_used += 1;
                        let ff = s[0x0E];
                        m.form_factor = match ff {
                            0x09 => "DIMM",
                            0x0D => "SODIMM",
                            0x0F => "FB-DIMM",
                            0x0B => tr!("Row of chips"),
                            _ => tr!("Other"),
                        }
                        .into();
                        let mt = s[0x12];
                        m.mem_type = match mt {
                            0x18 => "DDR3",
                            0x1A => "DDR4",
                            0x1B => "LPDDR",
                            0x1C => "LPDDR2",
                            0x1D => "LPDDR3",
                            0x1E => "LPDDR4",
                            0x22 => "DDR5",
                            0x23 => "LPDDR5",
                            _ => "",
                        }
                        .into();
                        let speed = u16::from_le_bytes([s[0x15], s[0x16]]) as u32;
                        let mut cfg = 0u32;
                        if flen >= 0x22 {
                            cfg = u16::from_le_bytes([s[0x20], s[0x21]]) as u32;
                        }
                        let sp = if cfg != 0 && cfg != 0xFFFF { cfg } else { speed };
                        m.speed_mts = m.speed_mts.max(sp);
                    }
                }
                // skip formatted area + string set (terminated by double NUL)
                let mut p = off + flen;
                while p + 1 < data.len() && !(data[p] == 0 && data[p + 1] == 0) {
                    p += 1;
                }
                off = p + 2;
                if ty == 127 {
                    break;
                }
            }
        }
    }
    m
}

#[derive(Clone, Default, Debug)]
pub struct MemDyn {
    pub total: u64,
    pub avail: u64,
    pub commit: u64,
    pub commit_limit: u64,
    pub cached: u64,
    pub paged_pool: u64,
    pub nonpaged_pool: u64,
    pub load: u32,
    pub handles: u32,
    pub processes: u32,
    pub threads: u32,
}

pub fn mem_dyn() -> MemDyn {
    let mut d = MemDyn::default();
    unsafe {
        let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        GlobalMemoryStatusEx(&mut ms);
        d.total = ms.ullTotalPhys;
        d.avail = ms.ullAvailPhys;
        d.load = ms.dwMemoryLoad;
        let mut pi = PERFORMANCE_INFORMATION { cb: std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        if K32GetPerformanceInfo(&mut pi, pi.cb) != 0 {
            let ps = pi.PageSize as u64;
            d.commit = pi.CommitTotal as u64 * ps;
            d.commit_limit = pi.CommitLimit as u64 * ps;
            d.cached = pi.SystemCache as u64 * ps;
            d.paged_pool = pi.KernelPaged as u64 * ps;
            d.nonpaged_pool = pi.KernelNonpaged as u64 * ps;
            d.handles = pi.HandleCount;
            d.processes = pi.ProcessCount;
            d.threads = pi.ThreadCount;
        }
    }
    d
}

pub fn os_version() -> String {
    let mut info = [0u32; 70];
    info[0] = 4 * 70;
    unsafe { RtlGetVersion(info.as_mut_ptr()) };
    let product = reg_open(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion", KEY_READ)
        .and_then(|k| reg_str(&k, "DisplayVersion"))
        .unwrap_or_default();
    let name = if info[3] >= 22000 { "Windows 11" } else { "Windows 10" };
    tf!("{0} {1} (build {2})", name, product, info[3])
}

pub fn computer_name() -> String {
    let mut buf = [0u16; 64];
    let mut n = 64u32;
    unsafe { GetComputerNameW(buf.as_mut_ptr(), &mut n) };
    from_wide(&buf)
}
