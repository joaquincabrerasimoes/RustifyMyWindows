//! Small helpers: UTF-16 conversion, number formatting, registry access.
use crate::ffi::*;
use std::ptr::null_mut;

pub fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_wide_ptr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}

pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| -> (f32, f32, f32) { ((s & 0xff) as f32, ((s >> 8) & 0xff) as f32, ((s >> 16) & 0xff) as f32) };
    let (ar, ag, ab) = ch(a);
    let (br, bg, bb) = ch(b);
    rgb(
        (ar + (br - ar) * t) as u8,
        (ag + (bg - ag) * t) as u8,
        (ab + (bb - ab) * t) as u8,
    )
}

pub fn luminance(c: u32) -> f32 {
    let r = (c & 0xff) as f32;
    let g = ((c >> 8) & 0xff) as f32;
    let b = ((c >> 16) & 0xff) as f32;
    (0.299 * r + 0.587 * g + 0.114 * b) / 255.0
}

// ---------------------------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------------------------

pub fn fmt_thousands(v: u64) -> String {
    let s = v.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// "84.7 MB" style used in the Processes page.
pub fn fmt_mb(bytes: u64) -> String {
    let mb = bytes as f64 / 1048576.0;
    if mb >= 1000.0 {
        format!("{} MB", fmt_thousands_f(mb, 1))
    } else {
        format!("{:.1} MB", mb)
    }
}

pub fn fmt_thousands_f(v: f64, dec: usize) -> String {
    let int = v.trunc() as u64;
    let frac = format!("{:.*}", dec, v.fract());
    let frac = frac.trim_start_matches('0');
    format!("{}{}", fmt_thousands(int), if dec > 0 { frac } else { "" })
}

/// "40,024 K" style used in the Details page.
pub fn fmt_kb(bytes: u64) -> String {
    format!("{} K", fmt_thousands(bytes / 1024))
}

pub fn fmt_bytes(bytes: u64) -> String {
    let b = bytes as f64;
    if b < 1024.0 {
        format!("{} B", bytes)
    } else if b < 1024.0 * 1024.0 {
        format!("{:.1} KB", b / 1024.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", b / 1048576.0)
    } else if b < 1024.0 * 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / 1073741824.0)
    } else {
        format!("{:.2} TB", b / 1099511627776.0)
    }
}

pub fn fmt_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1073741824.0)
}

pub fn fmt_rate_mbs(bytes_per_sec: f64) -> String {
    let mb = bytes_per_sec / 1048576.0;
    if mb < 0.05 {
        "0 MB/s".into()
    } else {
        format!("{:.1} MB/s", mb)
    }
}

pub fn fmt_rate_auto(bytes_per_sec: f64) -> String {
    let b = bytes_per_sec;
    if b < 1.0 {
        "0 B/s".into()
    } else if b < 1024.0 {
        format!("{:.0} B/s", b)
    } else if b < 1048576.0 {
        format!("{:.1} KB/s", b / 1024.0)
    } else if b < 1073741824.0 {
        format!("{:.1} MB/s", b / 1048576.0)
    } else {
        format!("{:.2} GB/s", b / 1073741824.0)
    }
}

pub fn fmt_bits(bits_per_sec: f64) -> String {
    let b = bits_per_sec;
    if b < 1000.0 {
        tf!("{0} Kbps", format!("{:.0}", b / 1000.0))
    } else if b < 1_000_000.0 {
        tf!("{0} Kbps", format!("{:.0}", b / 1000.0))
    } else if b < 1_000_000_000.0 {
        tf!("{0} Mbps", format!("{:.1}", b / 1_000_000.0))
    } else {
        tf!("{0} Gbps", format!("{:.2}", b / 1_000_000_000.0))
    }
}

pub fn fmt_mbps(bits_per_sec: f64) -> String {
    let m = bits_per_sec / 1_000_000.0;
    if m < 0.05 {
        "0 Mbps".into()
    } else {
        tf!("{0} Mbps", format!("{:.1}", m))
    }
}

pub fn fmt_pct(v: f32) -> String {
    if v < 0.05 {
        "0%".into()
    } else if v >= 99.95 {
        "100%".into()
    } else {
        format!("{:.1}%", v)
    }
}

pub fn fmt_pct0(v: f32) -> String {
    format!("{:.0}%", v.clamp(0.0, 100.0))
}

/// 100ns ticks -> "h:mm:ss"
pub fn fmt_duration_100ns(t: u64) -> String {
    let s = t / 10_000_000;
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

pub fn fmt_uptime_ms(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}:{:02}:{:02}", s / 86400, (s / 3600) % 24, (s / 60) % 60, s % 60)
}

pub fn fmt_freq_mhz(mhz: f64) -> String {
    format!("{:.2} GHz", mhz / 1000.0)
}

pub fn fmt_ipv4(addr_net_order: u32) -> String {
    let b = addr_net_order.to_le_bytes();
    format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
}

pub fn fmt_ipv6(a: &[u8; 16]) -> String {
    let mut words = [0u16; 8];
    for i in 0..8 {
        words[i] = (a[i * 2] as u16) << 8 | a[i * 2 + 1] as u16;
    }
    // IPv4-mapped
    if words[..5].iter().all(|&w| w == 0) && words[5] == 0xffff {
        return format!("{}.{}.{}.{}", a[12], a[13], a[14], a[15]);
    }
    // find longest zero run
    let (mut best, mut best_len, mut cur, mut cur_len) = (usize::MAX, 0, 0, 0);
    for (i, &w) in words.iter().enumerate() {
        if w == 0 {
            if cur_len == 0 {
                cur = i;
            }
            cur_len += 1;
            if cur_len > best_len {
                best = cur;
                best_len = cur_len;
            }
        } else {
            cur_len = 0;
        }
    }
    let mut s = String::new();
    let mut i = 0;
    while i < 8 {
        if best_len > 1 && i == best {
            s.push_str("::");
            i += best_len;
            continue;
        }
        if !s.is_empty() && !s.ends_with(':') {
            s.push(':');
        }
        s.push_str(&format!("{:x}", words[i]));
        i += 1;
    }
    if s.is_empty() {
        s.push_str("::");
    }
    s
}

pub fn ft_to_u64(ft: FILETIME) -> u64 {
    (ft.hi as u64) << 32 | ft.lo as u64
}

/// FILETIME (100ns since 1601) -> local "yyyy-mm-dd hh:mm:ss"
pub fn fmt_filetime(t: u64) -> String {
    if t == 0 {
        return String::new();
    }
    let mut lft = FILETIME::default();
    let ft = FILETIME { lo: t as u32, hi: (t >> 32) as u32 };
    unsafe { FileTimeToLocalFileTime(&ft, &mut lft) };
    let t = ft_to_u64(lft);
    let secs = t / 10_000_000;
    let days = secs / 86400;
    let rem = secs % 86400;
    // civil from days since 1601-01-01
    let (y, m, d) = civil_from_days(days as i64 - 134774); // days between 1601 and 1970
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, m, d, rem / 3600, (rem / 60) % 60, rem % 60)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn now_100ns() -> u64 {
    let mut ft = FILETIME::default();
    unsafe { GetSystemTimeAsFileTime(&mut ft) };
    ft_to_u64(ft)
}

pub fn qpc_secs() -> f64 {
    let mut c = 0i64;
    let mut f = 1i64;
    unsafe {
        QueryPerformanceCounter(&mut c);
        QueryPerformanceFrequency(&mut f);
    }
    c as f64 / f as f64
}

// ---------------------------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------------------------

pub struct RegKey(pub HKEY);
impl Drop for RegKey {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { RegCloseKey(self.0) };
        }
    }
}

pub fn reg_open(root: HKEY, path: &str, sam: u32) -> Option<RegKey> {
    let mut k: HKEY = 0;
    let p = wz(path);
    let r = unsafe { RegOpenKeyExW(root, p.as_ptr(), 0, sam, &mut k) };
    if r == 0 {
        Some(RegKey(k))
    } else {
        None
    }
}

pub enum RegVal {
    Str(String),
    Dword(u32),
    Qword(u64),
    Bin(Vec<u8>),
    Multi(Vec<String>),
}

pub fn reg_query(k: &RegKey, name: &str) -> Option<RegVal> {
    let n = wz(name);
    let mut ty = 0u32;
    let mut len = 0u32;
    unsafe {
        if RegQueryValueExW(k.0, n.as_ptr(), null_mut(), &mut ty, null_mut(), &mut len) != 0 {
            return None;
        }
        let mut buf = vec![0u8; len as usize + 2];
        if RegQueryValueExW(k.0, n.as_ptr(), null_mut(), &mut ty, buf.as_mut_ptr(), &mut len) != 0 {
            return None;
        }
        buf.truncate(len as usize);
        Some(decode_reg(ty, buf))
    }
}

fn decode_reg(ty: u32, buf: Vec<u8>) -> RegVal {
    let wide = |b: &[u8]| -> Vec<u16> { b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect() };
    match ty {
        REG_SZ | REG_EXPAND_SZ => {
            let s = from_wide(&wide(&buf));
            if ty == REG_EXPAND_SZ {
                RegVal::Str(expand_env(&s))
            } else {
                RegVal::Str(s)
            }
        }
        REG_DWORD if buf.len() >= 4 => RegVal::Dword(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
        REG_QWORD if buf.len() >= 8 => RegVal::Qword(u64::from_le_bytes(buf[..8].try_into().unwrap())),
        REG_MULTI_SZ => {
            let w = wide(&buf);
            RegVal::Multi(w.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect())
        }
        _ => RegVal::Bin(buf),
    }
}

pub fn reg_str(k: &RegKey, name: &str) -> Option<String> {
    match reg_query(k, name)? {
        RegVal::Str(s) => Some(s),
        RegVal::Multi(v) => Some(v.join(", ")),
        _ => None,
    }
}

pub fn reg_dword(k: &RegKey, name: &str) -> Option<u32> {
    match reg_query(k, name)? {
        RegVal::Dword(v) => Some(v),
        _ => None,
    }
}

/// Enumerate (name, value) pairs of a key.
pub fn reg_values(k: &RegKey) -> Vec<(String, RegVal)> {
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        let mut name = [0u16; 512];
        let mut nlen = name.len() as u32;
        let mut ty = 0u32;
        let mut dlen = 0u32;
        let r = unsafe { RegEnumValueW(k.0, i, name.as_mut_ptr(), &mut nlen, null_mut(), &mut ty, null_mut(), &mut dlen) };
        if r != 0 && r != ERROR_MORE_DATA {
            break;
        }
        let mut data = vec![0u8; dlen as usize + 2];
        let mut nlen2 = name.len() as u32;
        let mut dlen2 = dlen + 2;
        let r = unsafe { RegEnumValueW(k.0, i, name.as_mut_ptr(), &mut nlen2, null_mut(), &mut ty, data.as_mut_ptr(), &mut dlen2) };
        if r == 0 {
            data.truncate(dlen2 as usize);
            out.push((String::from_utf16_lossy(&name[..nlen2 as usize]), decode_reg(ty, data)));
        }
        i += 1;
    }
    out
}

pub fn reg_subkeys(k: &RegKey) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    loop {
        let mut name = [0u16; 256];
        let mut nlen = name.len() as u32;
        let r = unsafe { RegEnumKeyExW(k.0, i, name.as_mut_ptr(), &mut nlen, null_mut(), null_mut(), null_mut(), null_mut()) };
        if r != 0 {
            break;
        }
        out.push(String::from_utf16_lossy(&name[..nlen as usize]));
        i += 1;
    }
    out
}

pub fn expand_env(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let src = wz(s);
    let mut buf = vec![0u16; 1024];
    let n = unsafe { ExpandEnvironmentStringsW(src.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if n == 0 || n as usize > buf.len() {
        return s.to_string();
    }
    from_wide(&buf)
}

pub fn env_var(name: &str) -> Option<String> {
    let n = wz(name);
    let mut buf = vec![0u16; 1024];
    let r = unsafe { GetEnvironmentVariableW(n.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    if r == 0 || r as usize >= buf.len() {
        None
    } else {
        Some(from_wide(&buf))
    }
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Enable a privilege (e.g. SeDebugPrivilege) in our token. Returns true on success.
pub fn enable_privilege(name: &str) -> bool {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) == 0 {
            return false;
        }
        let mut luid = 0u64;
        let n = wz(name);
        let ok = if LookupPrivilegeValueW(std::ptr::null(), n.as_ptr(), &mut luid) != 0 {
            // TOKEN_PRIVILEGES { count, LUID_AND_ATTRIBUTES { luid, attrs } }
            #[repr(C)]
            struct TP {
                count: u32,
                luid: u64,
                attrs: u32,
            }
            #[repr(C, packed(4))]
            struct TP4 {
                count: u32,
                luid_lo: u32,
                luid_hi: u32,
                attrs: u32,
            }
            let _ = std::mem::size_of::<TP>();
            let tp = TP4 { count: 1, luid_lo: luid as u32, luid_hi: (luid >> 32) as u32, attrs: 2 };
            AdjustTokenPrivileges(tok, 0, &tp as *const _ as *const _, std::mem::size_of::<TP4>() as u32, null_mut(), null_mut()) != 0
                && GetLastError() == 0
        } else {
            false
        };
        CloseHandle(tok);
        ok
    }
}

pub fn copy_to_clipboard(hwnd: HWND, text: &str) {
    let w = wz(text);
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return;
        }
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        if h != 0 {
            let p = GlobalLock(h) as *mut u16;
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            GlobalUnlock(h);
            SetClipboardData(CF_UNICODETEXT, h);
        }
        CloseClipboard();
    }
}

pub fn message_box(hwnd: HWND, text: &str, caption: &str, flags: u32) -> i32 {
    let t = wz(text);
    let c = wz(caption);
    unsafe { MessageBoxW(hwnd, t.as_ptr(), c.as_ptr(), flags) }
}

pub fn shell_open(hwnd: HWND, verb: &str, file: &str, params: &str) -> bool {
    let v = wz(verb);
    let f = wz(file);
    let p = wz(params);
    let r = unsafe {
        ShellExecuteW(
            hwnd,
            if verb.is_empty() { std::ptr::null() } else { v.as_ptr() },
            f.as_ptr(),
            if params.is_empty() { std::ptr::null() } else { p.as_ptr() },
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    r > 32
}

pub fn exe_path() -> String {
    let mut buf = vec![0u16; 1024];
    let mut n = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(GetCurrentProcess(), 0, buf.as_mut_ptr(), &mut n) };
    String::from_utf16_lossy(&buf[..n as usize])
}

pub fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub fn parent_dir(path: &str) -> &str {
    match path.rfind(['\\', '/']) {
        Some(i) => &path[..i],
        None => "",
    }
}

/// Minimal PNG encoder (stored deflate blocks) used for the `--screenshot` debugging feature.
pub fn encode_png(w: u32, h: u32, bgra: &[u8]) -> Vec<u8> {
    fn crc32(data: &[u8]) -> u32 {
        let mut table = [0u32; 256];
        for i in 0..256u32 {
            let mut c = i;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
            }
            table[i as usize] = c;
        }
        let mut crc = 0xFFFF_FFFFu32;
        for &b in data {
            crc = table[((crc ^ b as u32) & 0xff) as usize] ^ (crc >> 8);
        }
        crc ^ 0xFFFF_FFFF
    }
    fn chunk(out: &mut Vec<u8>, ty: &[u8], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut c = ty.to_vec();
        c.extend_from_slice(data);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    }
    let mut raw = Vec::with_capacity((w * 3 + 1) as usize * h as usize);
    for y in 0..h as usize {
        raw.push(0);
        for x in 0..w as usize {
            let i = (y * w as usize + x) * 4;
            raw.extend_from_slice(&[bgra[i + 2], bgra[i + 1], bgra[i]]);
        }
    }
    let mut z = vec![0x78, 0x01];
    for (i, blk) in raw.chunks(65535).enumerate() {
        let last = (i + 1) * 65535 >= raw.len();
        z.push(if last { 1 } else { 0 });
        z.extend_from_slice(&(blk.len() as u16).to_le_bytes());
        z.extend_from_slice(&(!(blk.len() as u16)).to_le_bytes());
        z.extend_from_slice(blk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &x in &raw {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}
