//! Small Win32 helpers the official plugins share: registry, processes, drives.
#![allow(dead_code, non_snake_case)]

use std::ffi::c_void;

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegOpenKeyExW(key: isize, sub: *const u16, opt: u32, sam: u32, out: *mut isize) -> i32;
    fn RegQueryValueExW(key: isize, name: *const u16, res: *mut u32, ty: *mut u32, data: *mut u8, len: *mut u32) -> i32;
    fn RegEnumKeyExW(key: isize, i: u32, name: *mut u16, len: *mut u32, res: *mut u32, class: *mut u16, cl: *mut u32, ft: *mut u64) -> i32;
    fn RegCloseKey(key: isize) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
    fn Process32FirstW(snap: isize, pe: *mut PROCESSENTRY32W) -> i32;
    fn Process32NextW(snap: isize, pe: *mut PROCESSENTRY32W) -> i32;
    fn CloseHandle(h: isize) -> i32;
    fn GetLogicalDrives() -> u32;
    fn GetVolumeInformationW(root: *const u16, name: *mut u16, nlen: u32, serial: *mut u32, maxc: *mut u32, flags: *mut u32, fs: *mut u16, fslen: u32) -> i32;
}

pub const HKCU: isize = 0x8000_0001u32 as i32 as isize;
pub const HKLM: isize = 0x8000_0002u32 as i32 as isize;
const KEY_READ: u32 = 0x20019;

#[repr(C)]
struct PROCESSENTRY32W {
    dwSize: u32,
    cntUsage: u32,
    th32ProcessID: u32,
    th32DefaultHeapID: usize,
    th32ModuleID: u32,
    cntThreads: u32,
    th32ParentProcessID: u32,
    pcPriClassBase: i32,
    dwFlags: u32,
    szExeFile: [u16; 260],
}

pub fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// A REG_SZ / REG_EXPAND_SZ value.
pub fn reg_str(root: isize, key: &str, name: &str) -> Option<String> {
    unsafe {
        let mut h = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return None;
        }
        let mut len = 0u32;
        let mut ty = 0u32;
        let n = wz(name);
        let mut out = None;
        if RegQueryValueExW(h, n.as_ptr(), std::ptr::null_mut(), &mut ty, std::ptr::null_mut(), &mut len) == 0 && (ty == 1 || ty == 2) {
            let mut buf = vec![0u16; len as usize / 2 + 1];
            if RegQueryValueExW(h, n.as_ptr(), std::ptr::null_mut(), &mut ty, buf.as_mut_ptr() as *mut u8, &mut len) == 0 {
                out = Some(from_wide(&buf));
            }
        }
        RegCloseKey(h);
        out
    }
}

/// The names of a key's subkeys.
pub fn reg_subkeys(root: isize, key: &str) -> Vec<String> {
    let mut v = vec![];
    unsafe {
        let mut h = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return v;
        }
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut len = 256u32;
            if RegEnumKeyExW(h, i, name.as_mut_ptr(), &mut len, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) != 0 {
                break;
            }
            v.push(from_wide(&name));
        }
        RegCloseKey(h);
    }
    v
}

/// Whether a process with this exe name (case-insensitive, "OneDrive.exe") is running.
pub fn process_running(exe: &str) -> bool {
    unsafe {
        let snap = CreateToolhelp32Snapshot(2, 0); // TH32CS_SNAPPROCESS
        if snap == -1 || snap == 0 {
            return false;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut pe);
        while ok != 0 {
            if from_wide(&pe.szExeFile).eq_ignore_ascii_case(exe) {
                found = true;
                break;
            }
            ok = Process32NextW(snap, &mut pe);
        }
        CloseHandle(snap);
        found
    }
}

/// Drive roots ("G:\") with their volume labels.
pub fn drives() -> Vec<(String, String)> {
    let mask = unsafe { GetLogicalDrives() };
    let mut v = vec![];
    for i in 0..26 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let mut label = [0u16; 261];
        let ok = unsafe { GetVolumeInformationW(wz(&root).as_ptr(), label.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), 0) };
        if ok != 0 {
            v.push((root, from_wide(&label)));
        }
    }
    v
}

pub type Ptr = *mut c_void;
