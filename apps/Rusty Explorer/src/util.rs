//! Small helpers shared by every module: UTF-16 strings, paths, registry,
//! formatting, cross-thread messages and a minimal window framework.
use crate::sys::*;
use core::ffi::c_void;

// ------------------------------------------------------------------ strings
pub fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}
pub fn from_wz(p: &[u16]) -> String {
    let n = p.iter().position(|&c| c == 0).unwrap_or(p.len());
    String::from_utf16_lossy(&p[..n])
}
pub unsafe fn from_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}
/// Free a CoTaskMem allocated wide string after reading it.
pub unsafe fn take_cotask_str(p: *mut u16) -> String {
    let s = from_ptr(p);
    if !p.is_null() {
        CoTaskMemFree(p as *mut c_void);
    }
    s
}

pub fn loword(x: usize) -> u16 {
    (x & 0xFFFF) as u16
}
pub fn hiword(x: usize) -> u16 {
    ((x >> 16) & 0xFFFF) as u16
}
pub fn x_of(lp: LPARAM) -> i32 {
    (lp & 0xFFFF) as u16 as i16 as i32
}
pub fn y_of(lp: LPARAM) -> i32 {
    ((lp >> 16) & 0xFFFF) as u16 as i16 as i32
}
pub fn makelong(lo: i32, hi: i32) -> isize {
    (((hi as u32 & 0xFFFF) << 16) | (lo as u32 & 0xFFFF)) as i32 as isize
}

// ------------------------------------------------------------------ paths
pub fn join_path(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        return name.to_string();
    }
    if dir.ends_with('\\') || dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}
pub fn file_name(p: &str) -> &str {
    let t = p.trim_end_matches(['\\', '/']);
    match t.rfind(['\\', '/']) {
        Some(i) => &t[i + 1..],
        None => t,
    }
}
/// Parent directory of a local path ("C:\a\b" -> "C:\a", "C:\a" -> "C:\").
pub fn parent_path(p: &str) -> Option<String> {
    let t = p.trim_end_matches('\\');
    if t.len() <= 2 && t.ends_with(':') {
        return None; // drive root
    }
    if t.starts_with("\\\\") {
        // \\server\share is the top for UNC paths; above that is the server.
        let parts: Vec<&str> = t[2..].split('\\').filter(|s| !s.is_empty()).collect();
        if parts.len() <= 1 {
            return None;
        }
        if parts.len() == 2 {
            return Some(format!("\\\\{}", parts[0]));
        }
        return Some(format!("\\\\{}", parts[..parts.len() - 1].join("\\")));
    }
    let i = t.rfind('\\')?;
    let par = &t[..i];
    if par.len() == 2 && par.ends_with(':') {
        Some(format!("{par}\\"))
    } else if par.is_empty() {
        None
    } else {
        Some(par.to_string())
    }
}
pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 && i + 1 < name.len() => name[i + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}
/// A name Windows keeps for a device, with any extension ("nul", "con.txt").
pub fn device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    if ["con", "prn", "aux", "nul", "conin$", "conout$"].iter().any(|d| stem.eq_ignore_ascii_case(d)) {
        return true;
    }
    let mut c = stem.chars();
    let port: String = c.by_ref().take(3).collect();
    let n = c.next();
    (port.eq_ignore_ascii_case("com") || port.eq_ignore_ascii_case("lpt")) && matches!(n, Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}')) && c.next().is_none()
}
/// Windows would read this path as another one: a part of it is the name of a device (other
/// systems and tools do make files called `nul`), or ends in a dot or a space.
pub fn needs_exact(p: &str) -> bool {
    let parts = || p.split('\\').skip(1).filter(|s| !s.is_empty());
    let full = p.as_bytes().get(1..3) == Some(b":\\") || (p.starts_with("\\\\") && !p.starts_with("\\\\?\\") && !p.starts_with("\\\\.\\"));
    full && parts().any(|s| s.ends_with(['.', ' ']) || device_name(s)) && !parts().any(|s| s == "." || s == "..")
}
/// The name to give to a file or folder, as Windows would write it, or what is wrong with it.
pub fn new_name(name: &str) -> Result<&str, String> {
    let n = name.trim_end_matches(['.', ' ']);
    if n.is_empty() {
        return Err(tr!("Type a name.").into());
    }
    if device_name(n) {
        return Err(tf!("\"{0}\" is a name Windows keeps for a device. Choose another one.", n));
    }
    Ok(n)
}
/// Wide, null terminated path with the \\?\ prefix when it is long or has to be taken literally.
pub fn long_path(p: &str) -> Vec<u16> {
    if (p.len() >= 240 && !p.starts_with("\\\\?\\")) || needs_exact(p) {
        if let Some(rest) = p.strip_prefix("\\\\") {
            return wz(&format!("\\\\?\\UNC\\{rest}"));
        }
        return wz(&format!("\\\\?\\{p}"));
    }
    wz(p)
}
pub fn path_exists(p: &str) -> bool {
    unsafe { GetFileAttributesW(long_path(p).as_ptr()) != INVALID_FILE_ATTRIBUTES }
}
pub fn is_dir(p: &str) -> bool {
    let a = unsafe { GetFileAttributesW(long_path(p).as_ptr()) };
    a != INVALID_FILE_ATTRIBUTES && a & FILE_ATTRIBUTE_DIRECTORY != 0
}
pub fn same_path(a: &str, b: &str) -> bool {
    a.trim_end_matches('\\').eq_ignore_ascii_case(b.trim_end_matches('\\'))
}
/// A whole drive (`C:\`) or a shared folder (`\\server\share`): it has no folder it is in.
pub fn is_root_path(p: &str) -> bool {
    let t = p.trim_end_matches('\\');
    match t.strip_prefix("\\\\").filter(|r| !r.starts_with(['?', '.'])) {
        Some(r) => r.split('\\').count() <= 2,
        None => t.len() == 2 && t.ends_with(':'),
    }
}
/// What must never be deleted, moved or renamed: drives, and the folders Windows and the
/// user's account live in.
pub fn is_protected(p: &str) -> bool {
    static DIRS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let dirs = DIRS.get_or_init(|| {
        let mut v: Vec<String> = ["%SystemRoot%", "%SystemRoot%\\System32", "%SystemRoot%\\SysWOW64", "%ProgramFiles%", "%ProgramFiles(x86)%", "%ProgramW6432%", "%ProgramData%", "%PUBLIC%", "%USERPROFILE%"]
            .iter()
            .map(|s| expand_env(s))
            .filter(|s| !s.contains('%') && s.len() > 3)
            .collect();
        v.extend(parent_path(&expand_env("%USERPROFILE%")));
        v
    });
    is_root_path(p) || dirs.iter().any(|d| same_path(d, p.trim_end_matches('\\')))
}
pub fn volume_of(p: &str) -> String {
    let mut buf = [0u16; 300];
    unsafe {
        if GetVolumePathNameW(wz(p).as_ptr(), buf.as_mut_ptr(), 300) != 0 {
            return from_wz(&buf).to_ascii_lowercase();
        }
    }
    p.chars().take(3).collect::<String>().to_ascii_lowercase()
}
pub fn expand_env(s: &str) -> String {
    let src = wz(s);
    let mut buf = vec![0u16; 2048];
    let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 || n as usize > buf.len() {
        return s.to_string();
    }
    from_wz(&buf)
}
pub fn exe_path() -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(0, buf.as_mut_ptr(), 1024) };
    String::from_utf16_lossy(&buf[..n as usize])
}
pub fn temp_dir() -> String {
    let mut buf = [0u16; 512];
    unsafe { GetTempPathW(512, buf.as_mut_ptr()) };
    from_wz(&buf).trim_end_matches('\\').to_string()
}

pub mod folders {
    use crate::sys::{guid, GUID};
    pub const DESKTOP: GUID = guid(0xB4BFCC3A, 0xDB2C, 0x424C, [0xB0, 0x29, 0x7F, 0xE9, 0x9A, 0x87, 0xC6, 0x41]);
    pub const DOWNLOADS: GUID = guid(0x374DE290, 0x123F, 0x4565, [0x91, 0x64, 0x39, 0xC4, 0x92, 0x5E, 0x46, 0x7B]);
    pub const DOCUMENTS: GUID = guid(0xFDD39AD0, 0x238F, 0x46AF, [0xAD, 0xB4, 0x6C, 0x85, 0x48, 0x03, 0x69, 0xC7]);
    pub const PICTURES: GUID = guid(0x33E28130, 0x4E1E, 0x4676, [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB]);
    pub const MUSIC: GUID = guid(0x4BD8D571, 0x6D19, 0x48D3, [0xBE, 0x97, 0x42, 0x22, 0x20, 0x08, 0x0E, 0x43]);
    pub const VIDEOS: GUID = guid(0x18989B1D, 0x99B5, 0x455B, [0x84, 0x1C, 0xAB, 0x7C, 0x74, 0xE4, 0xDD, 0xFC]);
    pub const PROFILE: GUID = guid(0x5E6C858F, 0x0E22, 0x4760, [0x9A, 0xFE, 0xEA, 0x33, 0x17, 0xB6, 0x71, 0x73]);
    pub const PUBLIC_DESKTOP: GUID = guid(0xC4AA340D, 0xF20F, 0x4863, [0xAF, 0xEF, 0xF8, 0x7E, 0xF2, 0xE6, 0xBA, 0x25]);
    pub const STARTUP: GUID = guid(0xB97D20BB, 0xF46A, 0x4C97, [0xBA, 0x10, 0x5E, 0x36, 0x08, 0x43, 0x08, 0x54]);
    pub const COMMON_STARTUP: GUID = guid(0x82A5EA35, 0xD9CD, 0x47C5, [0x96, 0x29, 0xE1, 0x5D, 0x2F, 0x71, 0x4E, 0x6E]);
    pub const ROAMING_APPDATA: GUID = guid(0x3EB685DB, 0x65F9, 0x4CF6, [0xA0, 0x3A, 0xE3, 0xEF, 0x65, 0x72, 0x9F, 0x3D]);
    pub const APPS_FOLDER: GUID = guid(0x1E87508D, 0x89C2, 0x42F0, [0x8A, 0x7E, 0x64, 0x5A, 0x0F, 0x50, 0xCA, 0x58]);
}
pub fn known_folder(id: &GUID) -> Option<String> {
    unsafe {
        let mut p: *mut u16 = std::ptr::null_mut();
        if SHGetKnownFolderPath(id, 0, 0, &mut p) == 0 {
            let s = take_cotask_str(p);
            if !s.is_empty() {
                return Some(s);
            }
        } else if !p.is_null() {
            CoTaskMemFree(p as *mut c_void);
        }
        None
    }
}

// ------------------------------------------------------------------ registry
pub fn reg_get_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return None;
        }
        let name = wz(value);
        let mut t = 0u32;
        let mut n = 0u32;
        let mut out = None;
        if RegQueryValueExW(k, name.as_ptr(), std::ptr::null_mut(), &mut t, std::ptr::null_mut(), &mut n) == 0
            && (t == REG_SZ || t == REG_EXPAND_SZ)
        {
            let mut buf = vec![0u16; (n as usize / 2) + 2];
            let mut n2 = (buf.len() * 2) as u32;
            if RegQueryValueExW(k, name.as_ptr(), std::ptr::null_mut(), &mut t, buf.as_mut_ptr() as *mut u8, &mut n2) == 0 {
                let s = from_wz(&buf);
                out = Some(if t == REG_EXPAND_SZ { expand_env(&s) } else { s });
            }
        }
        RegCloseKey(k);
        out
    }
}
pub fn reg_get_dword(root: HKEY, key: &str, value: &str) -> Option<u32> {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return None;
        }
        let mut t = 0u32;
        let mut v = 0u32;
        let mut n = 4u32;
        let r = RegQueryValueExW(k, wz(value).as_ptr(), std::ptr::null_mut(), &mut t, &mut v as *mut u32 as *mut u8, &mut n);
        RegCloseKey(k);
        if r == 0 && t == REG_DWORD {
            Some(v)
        } else {
            None
        }
    }
}
pub fn reg_get_binary(root: HKEY, key: &str, value: &str) -> Option<Vec<u8>> {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return None;
        }
        let name = wz(value);
        let mut t = 0u32;
        let mut n = 0u32;
        let mut out = None;
        if RegQueryValueExW(k, name.as_ptr(), std::ptr::null_mut(), &mut t, std::ptr::null_mut(), &mut n) == 0 {
            let mut buf = vec![0u8; n as usize];
            if RegQueryValueExW(k, name.as_ptr(), std::ptr::null_mut(), &mut t, buf.as_mut_ptr(), &mut n) == 0 {
                buf.truncate(n as usize);
                out = Some(buf);
            }
        }
        RegCloseKey(k);
        out
    }
}
pub fn reg_set_string(root: HKEY, key: &str, value: &str, data: &str) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) != 0 {
            return false;
        }
        let d = wz(data);
        let nm = wz(value);
        let name = if value.is_empty() { std::ptr::null() } else { nm.as_ptr() };
        let r = RegSetValueExW(k, name, 0, REG_SZ, d.as_ptr() as *const u8, (d.len() * 2) as u32);
        RegCloseKey(k);
        r == 0
    }
}
/// A value of any type.
pub fn reg_put(root: HKEY, key: &str, value: &str, t: u32, data: &[u8]) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegCreateKeyExW(root, wz(key).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut()) != 0 {
            return false;
        }
        let r = RegSetValueExW(k, wz(value).as_ptr(), 0, t, data.as_ptr(), data.len() as u32);
        RegCloseKey(k);
        r == 0
    }
}
pub fn reg_delete_value(root: HKEY, key: &str, value: &str) -> bool {
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_WRITE, &mut k) != 0 {
            return false;
        }
        let r = RegDeleteValueW(k, wz(value).as_ptr());
        RegCloseKey(k);
        r == 0
    }
}
pub fn reg_delete_tree(root: HKEY, key: &str) -> bool {
    unsafe { RegDeleteTreeW(root, wz(key).as_ptr()) == 0 }
}
/// All string values of a key as (name, data).
/// The names of all values, whatever is in them.
pub fn reg_value_names(root: HKEY, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut k: HKEY = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return out;
        }
        for i in 0.. {
            let (mut name, mut n) = ([0u16; 512], 512u32);
            let r = RegEnumValueW(k, i, name.as_mut_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
            if r == 0 {
                out.push(from_wz(&name));
            } else if r != ERROR_MORE_DATA as i32 {
                break;
            }
        }
        RegCloseKey(k);
    }
    out
}
pub fn reg_values(root: HKEY, key: &str, wow32: bool) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        let mut k: HKEY = 0;
        let sam = KEY_READ | if wow32 { KEY_WOW64_32KEY } else { 0 };
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, sam, &mut k) != 0 {
            return out;
        }
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut nlen = 512u32;
            let mut data = vec![0u16; 4096];
            let mut dlen = (data.len() * 2) as u32;
            let mut t = 0u32;
            let r = RegEnumValueW(k, i, name.as_mut_ptr(), &mut nlen, std::ptr::null_mut(), &mut t, data.as_mut_ptr() as *mut u8, &mut dlen);
            if r == ERROR_NO_MORE_ITEMS as i32 {
                break;
            }
            i += 1;
            if r != 0 {
                continue;
            }
            if t == REG_SZ || t == REG_EXPAND_SZ {
                let s = from_wz(&data);
                out.push((from_wz(&name), if t == REG_EXPAND_SZ { expand_env(&s) } else { s }));
            }
        }
        RegCloseKey(k);
    }
    out
}

// ------------------------------------------------------------------ formatting
pub fn fmt_size(b: u64) -> String {
    const U: [&str; 6] = ["bytes", "KB", "MB", "GB", "TB", "PB"];
    if b < 1024 {
        return format!("{b} {}", if b == 1 { "byte" } else { "bytes" });
    }
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v < 10.0 {
        format!("{:.2} {}", v, U[i])
    } else if v < 100.0 {
        format!("{:.1} {}", v, U[i])
    } else {
        format!("{:.0} {}", v, U[i])
    }
}
pub fn fmt_kb(b: u64) -> String {
    // Explorer style: size column in KB.
    let kb = b.div_ceil(1024);
    let s = kb.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out} KB")
}
pub fn fmt_count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}
pub fn filetime_to_local(ft: u64) -> SYSTEMTIME {
    let f = FILETIME::from_u64(ft);
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    unsafe {
        FileTimeToSystemTime(&f, &mut utc);
        SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local);
    }
    local
}
pub fn fmt_time(ft: u64) -> String {
    if ft == 0 {
        return String::new();
    }
    let st = filetime_to_local(ft);
    format!("{}  {}", fmt_date_st(&st), fmt_clock_st(&st, false))
}
pub fn fmt_date_st(st: &SYSTEMTIME) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetDateFormatEx(std::ptr::null(), 1 /*DATE_SHORTDATE*/, st, std::ptr::null(), buf.as_mut_ptr(), 64, std::ptr::null()) };
    if n > 0 {
        from_wz(&buf)
    } else {
        format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay)
    }
}
/// Short date without the year ("05/12", "12/5", "12-05"), from the locale's
/// short date pattern.
pub fn fmt_date_noyear_st(st: &SYSTEMTIME) -> String {
    let mut buf = [0u16; 80];
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), 0x1F /*LOCALE_SSHORTDATE*/, buf.as_mut_ptr(), 80) };
    let pat = if n > 0 { from_wz(&buf) } else { "dd/MM/yyyy".into() };
    let pat = strip_year(&pat);
    let w = wz(&pat);
    let mut out = [0u16; 64];
    let n = unsafe { GetDateFormatEx(std::ptr::null(), 0, st, w.as_ptr(), out.as_mut_ptr(), 64, std::ptr::null()) };
    if n > 0 {
        from_wz(&out)
    } else {
        format!("{:02}/{:02}", st.wDay, st.wMonth)
    }
}
/// Remove the year from a date pattern: "dd/MM/yyyy" -> "dd/MM", "yyyy-MM-dd" -> "MM-dd".
pub fn strip_year(pat: &str) -> String {
    let no_y: String = pat.chars().filter(|&c| c != 'y').collect();
    let is_sep = |c: char| !c.is_alphanumeric() && c != '\'';
    let t = no_y.trim_matches(|c: char| is_sep(c) || c == ' ');
    // collapse doubled separators left behind ("dd//MM" from "dd/yyyy/MM")
    let mut out = String::new();
    let mut prev_sep = false;
    for c in t.chars() {
        let sep = is_sep(c);
        if !(sep && prev_sep) {
            out.push(c);
        }
        prev_sep = sep;
    }
    out
}
/// The time as the Windows taskbar shows it: the "Short time" format of the
/// user's Region settings, or the "Long time" format when showing seconds.
pub fn fmt_clock_st(st: &SYSTEMTIME, seconds: bool) -> String {
    let mut buf = [0u16; 64];
    let mut pat = [0u16; 80];
    // LOCALE_SSHORTTIME; without it fall back to the long format minus seconds
    let have_short = !seconds && unsafe { GetLocaleInfoEx(std::ptr::null(), 0x79, pat.as_mut_ptr(), 80) } > 1;
    let (flags, fmt) = if seconds {
        (0, std::ptr::null())
    } else if have_short {
        (0, pat.as_ptr())
    } else {
        (2 /*TIME_NOSECONDS*/, std::ptr::null())
    };
    let n = unsafe { GetTimeFormatEx(std::ptr::null(), flags, st, fmt, buf.as_mut_ptr(), 64) };
    if n > 0 {
        from_wz(&buf)
    } else {
        format!("{:02}:{:02}", st.wHour, st.wMinute)
    }
}
pub fn now_filetime() -> u64 {
    let mut f = FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut f) };
    f.to_u64()
}
/// The setting "Animations": 0 = as Windows, 1 = always, 2 = never.
static ANIMATIONS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub fn set_animations(choice: u8) {
    ANIMATIONS.store(choice.min(2), std::sync::atomic::Ordering::Relaxed);
}
/// "Animation effects" of Windows. In a remote session (also the window of a virtual machine) Windows says no whatever
/// the user chose, so there it is the choice itself that counts.
pub fn animations() -> bool {
    match ANIMATIONS.load(std::sync::atomic::Ordering::Relaxed) {
        1 => return true,
        2 => return false,
        _ => {}
    }
    unsafe {
        if GetSystemMetrics(0x1000 /*SM_REMOTESESSION*/) != 0 {
            // bit 33 of the mask is SPI_GETCLIENTAREAANIMATION
            return reg_get_binary(HKEY_CURRENT_USER, "Control Panel\\Desktop", "UserPreferencesMask").and_then(|m| m.get(4).copied()).is_none_or(|b| b & 2 != 0);
        }
        let mut on: BOOL = 1;
        SystemParametersInfoW(0x1042 /*SPI_GETCLIENTAREAANIMATION*/, 0, &mut on as *mut BOOL as *mut c_void, 0);
        on != 0
    }
}
pub fn fmt_duration(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs / 60) % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}
pub fn error_text(code: u32) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe {
        FormatMessageW(0x1000 | 0x200, std::ptr::null(), code, 0, buf.as_mut_ptr(), 512, std::ptr::null_mut())
    };
    if n == 0 {
        return if code >= 0x8000_0000 { tf!("Error {0}", format!("{:#010x}", code)) } else { tf!("Error {0}", code) };
    }
    String::from_utf16_lossy(&buf[..n as usize]).trim().to_string()
}
pub fn last_error() -> String {
    error_text(unsafe { GetLastError() })
}

// ------------------------------------------------------------------ messages
/// Post a boxed value to a window. The receiver must call `take_box`.
pub fn post_box<T: Send>(hwnd: HWND, msg: u32, wp: usize, val: T) -> bool {
    let p = Box::into_raw(Box::new(val));
    unsafe {
        if PostMessageW(hwnd, msg, wp, p as isize) == 0 {
            drop(Box::from_raw(p));
            return false;
        }
    }
    true
}
pub unsafe fn take_box<T>(lp: LPARAM) -> Box<T> {
    Box::from_raw(lp as *mut T)
}

/// Plain message at the Info level (see `logging` for the leveled macros).
#[allow(dead_code)]
pub fn log(s: &str) {
    crate::logging::write(crate::logging::Level::Info, "log", format_args!("{s}"));
}

pub struct Handle(pub HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 && self.0 != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(self.0) };
        }
    }
}

// ------------------------------------------------------------------ shell exec
pub fn shell_exec(hwnd: HWND, file: &str, params: &str, verb: Option<&str>, dir: Option<&str>) -> bool {
    // the Settings pages are ours (cpanel/pages.rs)
    if file.get(..12).is_some_and(|s| s.eq_ignore_ascii_case("ms-settings:")) && crate::cpanel::open_uri(file) {
        return true;
    }
    shell_exec_windows(hwnd, file, params, verb, dir)
}
/// ShellExecute, also for the addresses Rusty Explorer has a page of its own for.
pub fn shell_exec_windows(hwnd: HWND, file: &str, params: &str, verb: Option<&str>, dir: Option<&str>) -> bool {
    execute(hwnd, file, params, verb, None, dir)
}
/// Open a file as one of this kind (ProgId), whatever its extension says.
pub fn shell_exec_as(hwnd: HWND, file: &str, class: &str, dir: Option<&str>) -> bool {
    execute(hwnd, file, "", None, Some(class), dir)
}
fn execute(hwnd: HWND, file: &str, params: &str, verb: Option<&str>, class: Option<&str>, dir: Option<&str>) -> bool {
    let f = wz(file);
    let p = wz(params);
    let v = verb.map(wz);
    let d = dir.map(wz);
    let c = class.map(wz);
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = zeroed();
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        if let Some(c) = &c {
            sei.fMask |= SEE_MASK_CLASSNAME;
            sei.lpClass = c.as_ptr();
        }
        sei.hwnd = hwnd;
        sei.lpFile = f.as_ptr();
        sei.lpParameters = if params.is_empty() { std::ptr::null() } else { p.as_ptr() };
        sei.lpVerb = v.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
        sei.lpDirectory = d.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        sei.nShow = SW_SHOWNORMAL;
        // the program started may come to the front, also when another process shows its window
        AllowSetForegroundWindow(u32::MAX);
        ShellExecuteExW(&mut sei) != 0
    }
}
#[link(name = "userenv")]
extern "system" {
    fn CreateEnvironmentBlock(env: *mut *mut u16, token: HANDLE, inherit: BOOL) -> BOOL;
    fn DestroyEnvironmentBlock(env: *mut u16) -> BOOL;
}
/// Take over the user's current environment variables (PATH after an install). explorer.exe does
/// this too; programs inherit the variables of the shell that starts them.
pub fn refresh_environment() {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), 0x8 | 0x2, &mut tok) == 0 {
            return; // TOKEN_QUERY, TOKEN_DUPLICATE
        }
        let tok = Handle(tok);
        let mut env: *mut u16 = std::ptr::null_mut();
        if CreateEnvironmentBlock(&mut env, tok.0, 0) == 0 || env.is_null() {
            return;
        }
        let mut p = env;
        while *p != 0 {
            let line = from_ptr(p);
            p = p.add((0..).take_while(|&i| *p.add(i) != 0).count() + 1);
            // "=C:=..." entries are the current folders of drives
            if let Some((name, value)) = line.split_once('=').filter(|(n, _)| !n.is_empty()) {
                std::env::set_var(name, value);
            }
        }
        DestroyEnvironmentBlock(env);
    }
}
/// The app's own icons (drawn by build.rs).
pub const ICON_APP: u16 = 1;
pub const ICON_CONTROL_PANEL: u16 = 2;
pub const ICON_SNIP: u16 = 3;
pub const ICON_CALENDAR: u16 = 4;

/// Give a window one of the app's icons (title bar, taskbar, Alt+Tab), sized for its DPI, or the one the
/// user chose instead of it (appicons.rs). The windows' class icon is ICON_APP; this switches it.
pub fn set_window_icon(hwnd: HWND, id: u16) {
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let i = crate::appicons::of_icon(id);
    unsafe {
        // to do it again when another one is chosen
        SetPropW(hwnd, wz(crate::appicons::PROP).as_ptr(), id as HANDLE);
        // SM_CXICON, SM_CXSMICON
        for (kind, metric) in [(ICON_BIG, 11), (ICON_SMALL, 49)] {
            let h = crate::appicons::hicon(i, GetSystemMetricsForDpi(metric, dpi));
            if h != 0 {
                SendMessageW(hwnd, WM_SETICON, kind, h as LPARAM);
            }
        }
    }
}

/// The AppUserModelID of a `shell:AppsFolder\Family_publisher!App` link to a packaged app;
/// None for anything else (desktop apps in AppsFolder have no `!`).
pub fn packaged_app_id(file: &str) -> Option<&str> {
    const PREFIX: &str = "shell:appsfolder\\";
    let f = file.trim();
    if f.len() <= PREFIX.len() || !f.is_char_boundary(PREFIX.len()) || !f[..PREFIX.len()].eq_ignore_ascii_case(PREFIX) {
        return None;
    }
    let id = &f[PREFIX.len()..];
    (id.contains('!') && !id.contains('\\')).then_some(id)
}

/// Split a command line into (program, arguments).
pub fn split_command(cmd: &str) -> (String, String) {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        if let Some(i) = rest.find('"') {
            return (rest[..i].to_string(), rest[i + 1..].trim().to_string());
        }
        return (rest.to_string(), String::new());
    }
    // Prefer the longest prefix that exists on disk (handles unquoted spaces).
    let parts: Vec<&str> = c.split(' ').collect();
    for i in (1..=parts.len()).rev() {
        let cand = parts[..i].join(" ");
        if path_exists(&cand) {
            return (cand, parts[i..].join(" "));
        }
    }
    match c.find(' ') {
        Some(i) => (c[..i].to_string(), c[i + 1..].trim().to_string()),
        None => (c.to_string(), String::new()),
    }
}
pub fn run_command(hwnd: HWND, cmd: &str) -> bool {
    let c = cmd.trim();
    if c.is_empty() {
        return false;
    }
    if shell_exec(hwnd, c, "", None, None) {
        return true;
    }
    let (f, a) = split_command(c);
    shell_exec(hwnd, &f, &a, None, None)
}

pub fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h == 0 {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut n = 1024u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(h);
        if ok != 0 {
            Some(String::from_utf16_lossy(&buf[..n as usize]))
        } else {
            None
        }
    }
}
pub fn window_pid(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, &mut pid) };
    pid
}
pub fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), 256) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
pub fn window_text(h: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { InternalGetWindowText(h, buf.as_mut_ptr(), 512) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}
pub fn get_text(h: HWND) -> String {
    unsafe {
        let n = GetWindowTextLengthW(h);
        let mut buf = vec![0u16; n as usize + 1];
        GetWindowTextW(h, buf.as_mut_ptr(), n + 1);
        from_wz(&buf)
    }
}
pub fn set_text(h: HWND, s: &str) {
    unsafe { SetWindowTextW(h, wz(s).as_ptr()) };
}
pub fn key_down(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}
pub fn cursor_pos() -> POINT {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) };
    p
}
pub fn monitor_info_at(p: POINT) -> MONITORINFO {
    unsafe {
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(m, &mut mi);
        mi
    }
}
/// The monitor the user is at: where the mouse pointer is or, without one (no mouse, touch, hidden),
/// where the window in use is.
pub fn monitor_info_in_use() -> MONITORINFO {
    #[repr(C)]
    struct CursorInfo {
        size: u32,
        flags: u32,
        cursor: isize,
        pt: POINT,
    }
    #[link(name = "user32")]
    extern "system" {
        #[allow(clashing_extern_declarations)]
        fn GetCursorInfo(ci: *mut CursorInfo) -> BOOL;
    }
    let mut ci = CursorInfo { size: std::mem::size_of::<CursorInfo>() as u32, flags: 0, cursor: 0, pt: POINT::default() };
    let shown = unsafe { GetCursorInfo(&mut ci) } != 0 && ci.flags & 1 /*CURSOR_SHOWING*/ != 0;
    let front = unsafe { GetForegroundWindow() };
    if shown || front == 0 { monitor_info_at(if shown { ci.pt } else { cursor_pos() }) } else { monitor_info_of(front) }
}
pub fn monitor_info_of(h: HWND) -> MONITORINFO {
    unsafe {
        let m = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(m, &mut mi);
        mi
    }
}
pub fn user_name() -> String {
    let mut buf = [0u16; 256];
    let mut n = 256u32;
    unsafe { GetUserNameW(buf.as_mut_ptr(), &mut n) };
    from_wz(&buf)
}
/// This process does one step for another one's window: its own dialogs have no owner
/// here and would open behind that window, so they stay on top.
pub static HELPER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn on_top(owner: HWND) -> bool {
    owner == 0 && HELPER.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn message_box(hwnd: HWND, text: &str, title: &str, flags: u32) -> i32 {
    let flags = if on_top(hwnd) { flags | MB_TOPMOST | MB_SETFOREGROUND } else { flags };
    let (text, title) = (crate::i18n::drawn(text), crate::i18n::drawn(title));
    unsafe { MessageBoxW(hwnd, wz(text).as_ptr(), wz(title).as_ptr(), flags) }
}

// ------------------------------------------------------------------ COM helpers
/// Owned COM interface pointer, released on drop.
pub struct Com(pub *mut c_void);
impl Com {
    pub fn null() -> Self {
        Com(std::ptr::null_mut())
    }
    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }
    /// Fetch vtable slot `idx` as a function pointer of type `F`.
    pub unsafe fn f<F: Copy>(&self, idx: usize) -> F {
        vfn(self.0, idx)
    }
    pub unsafe fn query(&self, iid: &GUID) -> Option<Com> {
        let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = self.f(0);
        let mut out = std::ptr::null_mut();
        if qi(self.0, iid, &mut out) == 0 && !out.is_null() {
            Some(Com(out))
        } else {
            None
        }
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let rel: unsafe extern "system" fn(*mut c_void) -> u32 = vfn(self.0, 2);
                rel(self.0);
            }
        }
    }
}
pub unsafe fn vfn<F: Copy>(obj: *mut c_void, idx: usize) -> F {
    let vt = *(obj as *const *const usize);
    let p = *vt.add(idx);
    std::mem::transmute_copy(&p)
}
pub fn com_init() {
    unsafe { OleInitialize(std::ptr::null_mut()) };
}

// ------------------------------------------------------------------ window framework
pub trait Wnd {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT>;
}

unsafe extern "system" fn tramp<T: Wnd>(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let cs = lp as *const CREATESTRUCTW;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
    }
    let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut T;
    if p.is_null() {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    if msg == WM_NCDESTROY {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        let b = Box::from_raw(p);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(b)));
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    // registered messages start at 0xC000
    if msg >= 0xC000 && msg == crate::appicons::message() {
        crate::appicons::changed(hwnd, wp, lp);
    }
    if let Some(r) = crate::fileops::forward_menu_msg(hwnd, msg, wp, lp) {
        return r;
    }
    if crate::floating::between(hwnd, msg) {
        return 0;
    }
    let t0 = crate::logging::msg_enter(hwnd, msg);
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (*p).handle(hwnd, msg, wp, lp)));
    crate::logging::msg_leave(t0, hwnd, msg);
    match res {
        Ok(Some(r)) => r,
        Ok(None) => DefWindowProcW(hwnd, msg, wp, lp),
        Err(e) => {
            let m = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
            error!("panic in window procedure of {} ({}): {m}; the window keeps running (details above)", class_name(hwnd), crate::logging::msg_name(msg));
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}

pub fn hinst() -> HINSTANCE {
    unsafe { GetModuleHandleW(std::ptr::null()) }
}

pub fn register_class<T: Wnd>(name: &str, style: u32, cursor: usize) {
    let cls = wz(name);
    unsafe {
        let mut wc: WNDCLASSEXW = zeroed();
        wc.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
        wc.style = style;
        wc.lpfnWndProc = Some(tramp::<T>);
        wc.hInstance = hinst();
        wc.hCursor = LoadCursorW(0, cursor);
        // SM_CXICON, SM_CXSMICON
        wc.hIcon = crate::appicons::hicon(0, GetSystemMetrics(11));
        wc.hIconSm = crate::appicons::hicon(0, GetSystemMetrics(49));
        if wc.hIcon == 0 {
            wc.hIcon = LoadIconW(0, IDI_APPLICATION);
        }
        wc.lpszClassName = cls.as_ptr();
        RegisterClassExW(&wc);
    }
}

/// Create a window whose messages are handled by `state`.
#[allow(clippy::too_many_arguments)]
pub fn create_window<T: Wnd>(state: T, class: &str, title: &str, style: u32, ex: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND) -> HWND {
    let b = Box::into_raw(Box::new(state));
    let hwnd = unsafe {
        CreateWindowExW(ex, wz(class).as_ptr(), wz(title).as_ptr(), style, x, y, w, h, parent, 0, hinst(), b as *mut c_void)
    };
    if hwnd == 0 {
        unsafe { drop(Box::from_raw(b)) };
    }
    hwnd
}

pub fn message_loop() {
    unsafe {
        let mut msg: MSG = zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // this thread has no more windows
    crate::gpu::end_thread();
}

pub fn track_leave(hwnd: HWND) {
    unsafe {
        let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
        TrackMouseEvent(&mut t);
    }
}
pub fn client_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetClientRect(h, &mut r) };
    r
}
pub fn window_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetWindowRect(h, &mut r) };
    r
}
pub fn invalidate(h: HWND) {
    unsafe { InvalidateRect(h, std::ptr::null(), 0) };
}
pub fn dpi_of(h: HWND) -> u32 {
    let d = unsafe { GetDpiForWindow(h) };
    if d == 0 {
        96
    } else {
        d
    }
}
pub fn set_dark_titlebar(h: HWND, dark: bool) {
    let v: BOOL = dark as BOOL;
    unsafe { DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &v as *const BOOL as *const c_void, 4) };
}

// ------------------------------------------------------------------ popup menus
pub struct Menu(pub HMENU);
impl Menu {
    pub fn new() -> Self {
        Menu(unsafe { CreatePopupMenu() })
    }
    pub fn item(&self, id: usize, text: &str) -> &Self {
        unsafe { AppendMenuW(self.0, MF_STRING, id, wz(text).as_ptr()) };
        self
    }
    pub fn item_if(&self, id: usize, text: &str, enabled: bool) -> &Self {
        unsafe { AppendMenuW(self.0, MF_STRING | if enabled { 0 } else { MF_GRAYED }, id, wz(text).as_ptr()) };
        self
    }
    pub fn check(&self, id: usize, text: &str, checked: bool) -> &Self {
        unsafe { AppendMenuW(self.0, MF_STRING | if checked { MF_CHECKED } else { 0 }, id, wz(text).as_ptr()) };
        self
    }
    pub fn sep(&self) -> &Self {
        unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, std::ptr::null()) };
        self
    }
    pub fn sub(&self, text: &str, sub: Menu) -> &Self {
        unsafe { AppendMenuW(self.0, MF_POPUP, sub.0 as usize, wz(text).as_ptr()) };
        std::mem::forget(sub); // owned by the parent menu now
        self
    }
    /// Show the menu at screen coordinates; returns the chosen id (0 = none).
    pub fn show(&self, hwnd: HWND, x: i32, y: i32) -> usize {
        unsafe {
            SetForegroundWindow(hwnd);
            let r = TrackPopupMenuEx(self.0, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, x, y, hwnd, std::ptr::null());
            PostMessageW(hwnd, WM_NULL, 0, 0);
            r as usize
        }
    }
/// Show the menu at (x, y) with extra TrackPopupMenu alignment flags
    /// (TPM_BOTTOMALIGN 0x20, TPM_RIGHTALIGN 0x08, ...).
    pub fn show_aligned(&self, hwnd: HWND, x: i32, y: i32, align: u32) -> usize {
        unsafe {
            SetForegroundWindow(hwnd);
            let r = TrackPopupMenuEx(self.0, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY | align, x, y, hwnd, std::ptr::null());
            PostMessageW(hwnd, WM_NULL, 0, 0);
            r as usize
        }
    }
}
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe { DestroyMenu(self.0) };
    }
}

/// Ask Windows to render popup menus and scrollbars in dark mode (uxtheme
/// ordinals 135/136, available on Windows 10 1903+). Best effort.
pub fn enable_dark_menus(dark: bool) {
    unsafe {
        if let Some(p) = dynord("uxtheme.dll", 135) {
            let f: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(p);
            f(if dark { 2 } else { 3 });
        }
        if let Some(p) = dynord("uxtheme.dll", 136) {
            let f: unsafe extern "system" fn() = std::mem::transmute(p);
            f();
        }
    }
}

/// Bring one of our windows to the foreground even when the foreground lock
/// would refuse it (e.g. when triggered by a global hotkey).
pub fn force_foreground(h: HWND) {
    unsafe {
        if SetForegroundWindow(h) != 0 && GetForegroundWindow() == h {
            return;
        }
        let fg = GetForegroundWindow();
        let fg_tid = if fg != 0 { GetWindowThreadProcessId(fg, std::ptr::null_mut()) } else { 0 };
        let me = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != me && AttachThreadInput(me, fg_tid, 1) != 0;
        BringWindowToTop(h);
        SetForegroundWindow(h);
        SetFocus(h);
        if attached {
            AttachThreadInput(me, fg_tid, 0);
        }
    }
}
