//! Handle and module enumeration for the Resource Monitor "Associated Handles / Modules" views.
use crate::ffi::*;
use crate::util::*;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;

#[derive(Clone, Debug)]
pub struct HandleInfo {
    pub pid: u32,
    pub handle: usize,
    pub kind: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct ModuleInfo {
    pub pid: u32,
    pub name: String,
    pub path: String,
    pub base: usize,
    pub size: u32,
    pub version: String,
    pub description: String,
}

/// Enumerates named handles. `pids` restricts to those processes (empty = all), `filter`
/// keeps only handles whose name contains the text (case-insensitive, empty = all).
pub fn handles(pids: &HashSet<u32>, filter: &str, dos_map: &[(String, String)], cancel: &dyn Fn() -> bool) -> Vec<HandleInfo> {
    let mut out = Vec::new();
    let filter = filter.to_lowercase();
    unsafe {
        let mut buf: Vec<u64> = vec![0; 1 << 20];
        loop {
            let mut ret = 0u32;
            let st = NtQuerySystemInformation(64, buf.as_mut_ptr() as *mut c_void, (buf.len() * 8) as u32, &mut ret);
            if st == STATUS_INFO_LENGTH_MISMATCH {
                buf = vec![0; (ret as usize).max(buf.len() * 16) / 8];
                continue;
            }
            if st < 0 {
                return out;
            }
            break;
        }
        let count = buf[0] as usize;
        let base = buf.as_ptr().add(2) as *const u8;
        let mut proc_handles: HashMap<u32, HANDLE> = HashMap::new();
        let mut type_names: HashMap<u16, String> = HashMap::new();
        let me = GetCurrentProcess();
        let mut tbuf = vec![0u64; 1024];
        for i in 0..count {
            if i % 2048 == 0 && cancel() {
                break;
            }
            let e = base.add(i * 40);
            let pid = (e.add(8) as *const usize).read_unaligned() as u32;
            if !pids.is_empty() && !pids.contains(&pid) {
                continue;
            }
            if pid == 0 || pid == 4 {
                continue;
            }
            let hval = (e.add(16) as *const usize).read_unaligned();
            let access = (e.add(24) as *const u32).read_unaligned();
            let tidx = (e.add(30) as *const u16).read_unaligned();
            let ph = *proc_handles.entry(pid).or_insert_with(|| OpenProcess(PROCESS_DUP_HANDLE, 0, pid));
            if ph == 0 {
                continue;
            }
            let mut dup: HANDLE = 0;
            if DuplicateHandle(ph, hval as HANDLE, me, &mut dup, 0, 0, DUPLICATE_SAME_ACCESS) == 0 {
                continue;
            }
            let kind = type_names
                .entry(tidx)
                .or_insert_with(|| {
                    let mut ret = 0u32;
                    if NtQueryObject(dup, 2, tbuf.as_mut_ptr() as *mut c_void, (tbuf.len() * 8) as u32, &mut ret) >= 0 {
                        let us = &*(tbuf.as_ptr() as *const UNICODE_STRING);
                        if !us.Buffer.is_null() {
                            return String::from_utf16_lossy(std::slice::from_raw_parts(us.Buffer, us.Length as usize / 2));
                        }
                    }
                    String::from(tr!("Unknown"))
                })
                .clone();
            let mut name = String::new();
            if kind == "File" {
                // Never query names of pipes / sync devices: those calls can block forever.
                if GetFileType(dup) == FILE_TYPE_DISK && access != 0x0012019f && access != 0x00100000 {
                    let mut nb = vec![0u16; 1024];
                    let n = GetFinalPathNameByHandleW(dup, nb.as_mut_ptr(), 1024, 0);
                    if n > 0 && (n as usize) < nb.len() {
                        name = String::from_utf16_lossy(&nb[..n as usize]);
                        if let Some(s) = name.strip_prefix("\\\\?\\") {
                            name = s.to_string();
                        }
                    }
                }
            } else if matches!(kind.as_str(), "Key" | "Section" | "Mutant" | "Event" | "Semaphore" | "Directory" | "SymbolicLink" | "ALPC Port" | "Desktop" | "WindowStation" | "Timer") {
                let mut ret = 0u32;
                if NtQueryObject(dup, 1, tbuf.as_mut_ptr() as *mut c_void, (tbuf.len() * 8) as u32, &mut ret) >= 0 {
                    let us = &*(tbuf.as_ptr() as *const UNICODE_STRING);
                    if !us.Buffer.is_null() && us.Length > 0 {
                        name = String::from_utf16_lossy(std::slice::from_raw_parts(us.Buffer, us.Length as usize / 2));
                        if kind == "Key" {
                            name = name.replace("\\REGISTRY\\MACHINE", "HKLM").replace("\\REGISTRY\\USER", "HKU");
                        } else if name.starts_with("\\Device\\") {
                            name = crate::sys::hw::nt_to_dos(&name, dos_map);
                        }
                    }
                }
            } else if kind == "Process" || kind == "Thread" {
                if kind == "Process" {
                    #[link(name = "kernel32", kind = "raw-dylib")]
                    extern "system" {
                        fn GetProcessId(h: HANDLE) -> u32;
                    }
                    let p = GetProcessId(dup);
                    if p != 0 {
                        name = format!("PID {}", p);
                    }
                }
            }
            CloseHandle(dup);
            if name.is_empty() {
                continue;
            }
            if !filter.is_empty() && !name.to_lowercase().contains(&filter) {
                continue;
            }
            out.push(HandleInfo { pid, handle: hval, kind, name });
            if out.len() > 200_000 {
                break;
            }
        }
        for (_, h) in proc_handles {
            if h != 0 {
                CloseHandle(h);
            }
        }
    }
    out
}

pub fn modules(pid: u32, ver: &mut dyn FnMut(&str) -> (String, String, String)) -> Vec<ModuleInfo> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut me: MODULEENTRY32W = std::mem::zeroed();
        me.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut ok = Module32FirstW(snap, &mut me);
        while ok != 0 {
            let path = from_wide(&me.szExePath);
            let (desc, _company, version) = ver(&path);
            out.push(ModuleInfo {
                pid,
                name: from_wide(&me.szModule),
                path,
                base: me.modBaseAddr as usize,
                size: me.modBaseSize,
                version,
                description: desc,
            });
            ok = Module32NextW(snap, &mut me);
        }
        CloseHandle(snap);
    }
    out
}
