//! Data behind the native Control Panel pages: installed programs (Uninstall
//! registry keys), system information, network status, devices and printers,
//! and power plans. Every loader runs on a worker thread.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

// ------------------------------------------------------------------ FFI
#[link(name = "advapi32")]
extern "system" {
    fn RegEnumKeyExW(k: HKEY, i: u32, name: *mut u16, n: *mut u32, r: *mut u32, class: *mut u16, cn: *mut u32, ft: *mut FILETIME) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetComputerNameExW(kind: u32, buf: *mut u16, n: *mut u32) -> BOOL;
    fn GlobalMemoryStatusEx(m: *mut MEMORYSTATUSEX) -> BOOL;
    fn GetPhysicallyInstalledSystemMemory(kb: *mut u64) -> BOOL;
    fn GetNativeSystemInfo(si: *mut SYSTEM_INFO);
    fn GetActiveProcessorCount(group: u16) -> u32;
}
#[link(name = "netapi32")]
extern "system" {
    fn NetGetJoinInformation(server: *const u16, name: *mut *mut u16, status: *mut u32) -> u32;
}
#[link(name = "iphlpapi")]
extern "system" {
    fn GetAdaptersAddresses(family: u32, flags: u32, r: *mut c_void, buf: *mut u8, size: *mut u32) -> u32;
}
#[link(name = "oleaut32")]
extern "system" {
    fn SysFreeString(s: *mut u16);
}
#[link(name = "winspool")]
extern "system" {
    fn EnumPrintersW(flags: u32, name: *const u16, level: u32, buf: *mut u8, cb: u32, needed: *mut u32, returned: *mut u32) -> BOOL;
    fn GetDefaultPrinterW(buf: *mut u16, n: *mut u32) -> BOOL;
    fn SetDefaultPrinterW(name: *const u16) -> BOOL;
}
#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(class: *const GUID, enumerator: *const u16, parent: HWND, flags: u32) -> isize;
    fn SetupDiEnumDeviceInfo(set: isize, i: u32, data: *mut SP_DEVINFO_DATA) -> BOOL;
    fn SetupDiGetDeviceRegistryPropertyW(set: isize, data: *const SP_DEVINFO_DATA, prop: u32, t: *mut u32, buf: *mut u8, n: u32, req: *mut u32) -> BOOL;
    fn SetupDiGetDeviceInstanceIdW(set: isize, data: *const SP_DEVINFO_DATA, buf: *mut u16, n: u32, req: *mut u32) -> BOOL;
    fn SetupDiDestroyDeviceInfoList(set: isize) -> BOOL;
}
#[link(name = "powrprof")]
extern "system" {
    fn PowerEnumerate(root: HKEY, scheme: *const GUID, sub: *const GUID, level: u32, index: u32, buf: *mut u8, size: *mut u32) -> u32;
    fn PowerReadFriendlyName(root: HKEY, scheme: *const GUID, sub: *const GUID, setting: *const GUID, buf: *mut u8, size: *mut u32) -> u32;
    fn PowerGetActiveScheme(root: HKEY, active: *mut *mut GUID) -> u32;
    fn PowerSetActiveScheme(root: HKEY, scheme: *const GUID) -> u32;
    fn PowerDuplicateScheme(root: HKEY, src: *const GUID, dst: *mut *mut GUID) -> u32;
}

#[repr(C)]
struct MEMORYSTATUSEX {
    len: u32,
    load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page: u64,
    avail_page: u64,
    total_virt: u64,
    avail_virt: u64,
    avail_ext: u64,
}
#[repr(C)]
struct SYSTEM_INFO {
    arch: u16,
    _r: u16,
    page: u32,
    min_addr: usize,
    max_addr: usize,
    mask: usize,
    nproc: u32,
    ptype: u32,
    gran: u32,
    level: u16,
    rev: u16,
}
#[repr(C)]
struct SP_DEVINFO_DATA {
    cb: u32,
    class: GUID,
    inst: u32,
    reserved: usize,
}

const KEY_WOW64_64KEY: u32 = 0x0100;

// ------------------------------------------------------------------ registry helpers
pub struct Key(HKEY);
impl Key {
    pub fn open(root: HKEY, path: &str, wow: u32) -> Option<Key> {
        let mut k: HKEY = 0;
        if unsafe { RegOpenKeyExW(root, wz(path).as_ptr(), 0, KEY_READ | wow, &mut k) } == 0 {
            Some(Key(k))
        } else {
            None
        }
    }
    pub fn subkeys(&self) -> Vec<(String, u64)> {
        let mut v = Vec::new();
        let mut i = 0;
        loop {
            let mut name = [0u16; 512];
            let mut n = 512u32;
            let mut ft = FILETIME::default();
            let r = unsafe { RegEnumKeyExW(self.0, i, name.as_mut_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut ft) };
            if r != 0 {
                break;
            }
            v.push((from_wz(&name), ft.to_u64()));
            i += 1;
        }
        v
    }
    pub fn sub(&self, name: &str) -> Option<Key> {
        let mut k: HKEY = 0;
        if unsafe { RegOpenKeyExW(self.0, wz(name).as_ptr(), 0, KEY_READ, &mut k) } == 0 {
            Some(Key(k))
        } else {
            None
        }
    }
    pub fn string(&self, value: &str) -> String {
        unsafe {
            let name = wz(value);
            let mut t = 0u32;
            let mut n = 0u32;
            if RegQueryValueExW(self.0, name.as_ptr(), std::ptr::null_mut(), &mut t, std::ptr::null_mut(), &mut n) != 0 || !(t == REG_SZ || t == REG_EXPAND_SZ) {
                return String::new();
            }
            let mut buf = vec![0u16; n as usize / 2 + 2];
            let mut n2 = (buf.len() * 2) as u32;
            if RegQueryValueExW(self.0, name.as_ptr(), std::ptr::null_mut(), &mut t, buf.as_mut_ptr() as *mut u8, &mut n2) != 0 {
                return String::new();
            }
            let s = from_wz(&buf);
            if t == REG_EXPAND_SZ {
                expand_env(&s)
            } else {
                s
            }
        }
    }
    pub fn dword(&self, value: &str) -> Option<u32> {
        unsafe {
            let mut t = 0u32;
            let mut v = 0u32;
            let mut n = 4u32;
            if RegQueryValueExW(self.0, wz(value).as_ptr(), std::ptr::null_mut(), &mut t, &mut v as *mut u32 as *mut u8, &mut n) == 0 && t == REG_DWORD {
                Some(v)
            } else {
                None
            }
        }
    }
}
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

// ------------------------------------------------------------------ programs
#[derive(Clone, Debug, Default)]
pub struct Program {
    pub name: String,
    pub publisher: String,
    pub version: String,
    /// yyyymmdd, 0 when unknown.
    pub date: u32,
    pub size_kb: u64,
    pub uninstall: String,
    pub modify: String,
    pub no_modify: bool,
    pub no_repair: bool,
    pub no_remove: bool,
    /// MSI product code when the program is a Windows Installer package.
    pub msi: Option<String>,
    pub icon_path: String,
    pub location: String,
    pub icon: i32,
}

/// The MSI product code of a "MsiExec.exe /I{GUID}" or "/X{GUID}" command.
pub fn msi_product_code(cmd: &str) -> Option<String> {
    let l = cmd.to_ascii_lowercase();
    if !l.contains("msiexec") {
        return None;
    }
    let b = cmd.as_bytes();
    let mut i = 0;
    while i + 1 < b.len() {
        if (b[i] == b'/' || b[i] == b'-') && matches!(b[i + 1].to_ascii_lowercase(), b'i' | b'x') {
            let rest = cmd[i + 2..].trim_start();
            if rest.starts_with('{') && rest.len() >= 38 && rest.as_bytes()[37] == b'}' {
                return Some(rest[..38].to_ascii_uppercase());
            }
        }
        i += 1;
    }
    None
}
fn is_guid(s: &str) -> bool {
    s.len() == 38 && s.starts_with('{') && s.ends_with('}') && s[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Split a command line into (program, arguments). Unquoted programs with spaces
/// are resolved with `exists` (longest prefix that exists), then by the first
/// ".exe".
pub fn split_cmdline(cmd: &str, exists: impl Fn(&str) -> bool) -> (String, String) {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        return match rest.find('"') {
            Some(i) => (rest[..i].to_string(), rest[i + 1..].trim().to_string()),
            None => (rest.to_string(), String::new()),
        };
    }
    let parts: Vec<&str> = c.split(' ').collect();
    for i in (1..=parts.len()).rev() {
        let cand = parts[..i].join(" ");
        if exists(&cand) {
            return (cand, parts[i..].join(" ").trim().to_string());
        }
    }
    if let Some(i) = c.to_ascii_lowercase().find(".exe") {
        let end = i + 4;
        if end == c.len() || c.as_bytes()[end] == b' ' {
            return (c[..end].to_string(), c[end..].trim().to_string());
        }
    }
    match c.find(' ') {
        Some(i) => (c[..i].to_string(), c[i + 1..].trim().to_string()),
        None => (c.to_string(), String::new()),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verb {
    Uninstall,
    Change,
    Repair,
}

/// The command a verb runs for a program: (program, arguments). Windows
/// Installer packages go through msiexec (/X uninstall, /I change, /f repair).
pub fn command_for(p: &Program, verb: Verb, exists: impl Fn(&str) -> bool) -> Option<(String, String)> {
    match verb {
        Verb::Uninstall => {
            if p.no_remove {
                return None;
            }
            if let Some(code) = &p.msi {
                return Some(("msiexec.exe".into(), format!("/X{code}")));
            }
            if p.uninstall.trim().is_empty() {
                return None;
            }
            Some(split_cmdline(&p.uninstall, exists))
        }
        Verb::Change => {
            if p.no_modify {
                return None;
            }
            if !p.modify.trim().is_empty() {
                if let Some(code) = msi_product_code(&p.modify) {
                    return Some(("msiexec.exe".into(), format!("/I{code}")));
                }
                return Some(split_cmdline(&p.modify, exists));
            }
            p.msi.as_ref().map(|code| ("msiexec.exe".into(), format!("/I{code}")))
        }
        Verb::Repair => {
            if p.no_repair {
                return None;
            }
            p.msi.as_ref().map(|code| ("msiexec.exe".into(), format!("/f {code}")))
        }
    }
}

/// "20240115" -> 20240115 (0 when malformed).
pub fn parse_install_date(s: &str) -> u32 {
    let t = s.trim();
    if t.len() == 8 && t.chars().all(|c| c.is_ascii_digit()) {
        let v: u32 = t.parse().unwrap_or(0);
        let (m, d) = ((v / 100) % 100, v % 100);
        if (1..=12).contains(&m) && (1..=31).contains(&d) {
            return v;
        }
    }
    0
}
pub fn fmt_ymd(v: u32) -> String {
    if v == 0 {
        return String::new();
    }
    let st = SYSTEMTIME { wYear: (v / 10000) as u16, wMonth: ((v / 100) % 100) as u16, wDay: (v % 100) as u16, ..Default::default() };
    fmt_date_st(&st)
}
fn ymd_of_filetime(ft: u64) -> u32 {
    if ft == 0 {
        return 0;
    }
    let st = filetime_to_local(ft);
    st.wYear as u32 * 10000 + st.wMonth as u32 * 100 + st.wDay as u32
}

/// Icon file of a DisplayIcon value ("\"C:\a.exe\",0" -> C:\a.exe).
pub fn icon_file(display_icon: &str) -> String {
    let t = display_icon.trim();
    let t = match t.rfind(',') {
        Some(i) if t[i + 1..].trim().trim_start_matches('-').chars().all(|c| c.is_ascii_digit()) && i > 0 => &t[..i],
        _ => t,
    };
    t.trim().trim_matches('"').to_string()
}

const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";

/// Installed programs as Programs and Features lists them.
pub fn programs() -> Vec<Program> {
    let mut out: Vec<Program> = Vec::new();
    let sources = [(HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY), (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY), (HKEY_CURRENT_USER, 0)];
    for (root, wow) in sources {
        let Some(base) = Key::open(root, UNINSTALL, wow) else { continue };
        for (sub, ft) in base.subkeys() {
            let Some(k) = base.sub(&sub) else { continue };
            let name = k.string("DisplayName").trim().to_string();
            if name.is_empty() || k.dword("SystemComponent") == Some(1) || !k.string("ParentKeyName").is_empty() {
                continue;
            }
            let rt = k.string("ReleaseType").to_ascii_lowercase();
            if rt.contains("update") || rt.contains("hotfix") {
                continue;
            }
            let uninstall = k.string("UninstallString");
            let wi = k.dword("WindowsInstaller") == Some(1);
            let msi = msi_product_code(&uninstall).or_else(|| if wi && is_guid(&sub) { Some(sub.to_ascii_uppercase()) } else { None });
            if uninstall.trim().is_empty() && msi.is_none() {
                continue; // Programs and Features hides entries it can't act on
            }
            let mut date = parse_install_date(&k.string("InstallDate"));
            if date == 0 {
                date = ymd_of_filetime(ft);
            }
            out.push(Program {
                publisher: k.string("Publisher").trim().to_string(),
                version: k.string("DisplayVersion").trim().to_string(),
                date,
                size_kb: k.dword("EstimatedSize").unwrap_or(0) as u64,
                modify: k.string("ModifyPath"),
                no_modify: k.dword("NoModify") == Some(1),
                no_repair: k.dword("NoRepair") == Some(1),
                no_remove: k.dword("NoRemove") == Some(1),
                msi,
                icon_path: icon_file(&k.string("DisplayIcon")),
                location: k.string("InstallLocation").trim().trim_matches('"').to_string(),
                uninstall,
                name,
                icon: -1,
            });
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(b.version.cmp(&a.version)));
    out.dedup_by(|a, b| a.name == b.name && a.version == b.version && a.publisher == b.publisher);
    out
}

/// Run a verb (the caller confirms first). Installers elevate themselves.
pub fn run_verb(hwnd: HWND, p: &Program, verb: Verb) -> bool {
    match command_for(p, verb, path_exists) {
        Some((exe, args)) => shell_exec(hwnd, &expand_env(&exe), &args, None, None),
        None => false,
    }
}

// ------------------------------------------------------------------ system
#[derive(Clone, Debug, Default)]
pub struct SysInfo {
    pub edition: String,
    pub display_version: String,
    pub build: String,
    pub processor: String,
    pub cores: u32,
    pub ram_installed: u64,
    pub ram_usable: u64,
    pub system_type: String,
    pub computer: String,
    pub full_name: String,
    pub join_kind: String,
    pub join_name: String,
    pub activation: String,
    pub product_id: String,
    pub owner: String,
}

/// Windows 11 still reports "Windows 10" in ProductName; builds 22000+ are 11.
pub fn fix_product_name(name: &str, build: u32) -> String {
    if build >= 22000 && name.contains("Windows 10") {
        name.replacen("Windows 10", "Windows 11", 1)
    } else {
        name.to_string()
    }
}

fn computer_name(kind: u32) -> String {
    let mut buf = [0u16; 512];
    let mut n = 512u32;
    unsafe {
        if GetComputerNameExW(kind, buf.as_mut_ptr(), &mut n) != 0 {
            return from_wz(&buf);
        }
    }
    String::new()
}

fn activation_status() -> String {
    // SLIsGenuineLocal(Windows application id) from slwga.dll: cheap, no network.
    const WINDOWS_APPID: GUID = guid(0x55C92734, 0xD682, 0x4D71, [0x98, 0x3E, 0xD6, 0xEC, 0x3F, 0x16, 0x05, 0x9F]);
    unsafe {
        let Some(p) = dynproc("slwga.dll", b"SLIsGenuineLocal\0") else { return tr!("Unknown").into() };
        let f: unsafe extern "system" fn(*const GUID, *mut u32, *mut c_void) -> HRESULT = std::mem::transmute(p);
        let mut state = 99u32;
        if f(&WINDOWS_APPID, &mut state, std::ptr::null_mut()) != 0 {
            return tr!("Unknown").into();
        }
        match state {
            0 => tr!("Windows is activated").into(),
            1 => tr!("Windows is not activated (invalid license)").into(),
            2 => tr!("Windows is not activated (tampered)").into(),
            3 => tr!("Windows is not activated (offline)").into(),
            _ => tr!("Unknown").into(),
        }
    }
}

pub fn system_info() -> SysInfo {
    let nt = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let k = Key::open(HKEY_LOCAL_MACHINE, nt, KEY_WOW64_64KEY);
    let get = |v: &str| k.as_ref().map(|k| k.string(v)).unwrap_or_default();
    let build: u32 = get("CurrentBuildNumber").parse().unwrap_or(0);
    let ubr = k.as_ref().and_then(|k| k.dword("UBR")).unwrap_or(0);
    let mut si = SysInfo {
        edition: fix_product_name(&get("ProductName"), build),
        display_version: get("DisplayVersion"),
        build: if ubr > 0 { format!("{build}.{ubr}") } else { build.to_string() },
        product_id: get("ProductId"),
        owner: get("RegisteredOwner"),
        ..Default::default()
    };
    if let Some(cpu) = Key::open(HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", 0) {
        si.processor = cpu.string("ProcessorNameString").trim().to_string();
        if let Some(mhz) = cpu.dword("~MHz") {
            if !si.processor.to_ascii_lowercase().contains("ghz") {
                si.processor = format!("{}   {:.2} GHz", si.processor, mhz as f64 / 1000.0);
            }
        }
    }
    unsafe {
        si.cores = GetActiveProcessorCount(0xFFFF);
        let mut kb = 0u64;
        if GetPhysicallyInstalledSystemMemory(&mut kb) != 0 {
            si.ram_installed = kb * 1024;
        }
        let mut m: MEMORYSTATUSEX = zeroed();
        m.len = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) != 0 {
            si.ram_usable = m.total_phys;
        }
        let mut s: SYSTEM_INFO = zeroed();
        GetNativeSystemInfo(&mut s);
        si.system_type = match s.arch {
            9 => tr!("64-bit operating system, x64-based processor").into(),
            12 => tr!("64-bit operating system, ARM64-based processor").into(),
            0 => tr!("32-bit operating system, x86-based processor").into(),
            _ => tr!("Unknown").into(),
        };
        let mut name: *mut u16 = std::ptr::null_mut();
        let mut status = 0u32;
        if NetGetJoinInformation(std::ptr::null(), &mut name, &mut status) == 0 {
            si.join_name = from_ptr(name);
            NetApiBufferFree(name as *mut c_void);
            si.join_kind = match status {
                3 => "Domain".into(),
                2 => "Workgroup".into(),
                _ => "Workgroup".into(),
            };
        }
    }
    si.computer = computer_name(1); // ComputerNameDnsHostname
    si.full_name = computer_name(3); // ComputerNameDnsFullyQualified
    si.activation = activation_status();
    si
}

// ------------------------------------------------------------------ network
#[derive(Clone, Debug, Default)]
pub struct Adapter {
    pub id: String,
    pub name: String,
    pub description: String,
    pub kind: String,
    pub up: bool,
    pub speed: u64,
    pub mac: String,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
    pub gateways: Vec<String>,
    pub dns: Vec<String>,
}
#[derive(Clone, Debug, Default)]
pub struct Network {
    pub name: String,
    pub category: String,
    pub access: String,
    pub adapters: Vec<String>,
}
#[derive(Clone, Debug, Default)]
pub struct NetInfo {
    pub networks: Vec<Network>,
    pub adapters: Vec<Adapter>,
}

#[repr(C)]
struct AddrNode {
    _align: u64,
    next: *const AddrNode,
    sockaddr: *const u8,
    len: i32,
}
#[repr(C)]
struct IpAdapterAddresses {
    _align: u64,
    next: *const IpAdapterAddresses,
    adapter_name: *const u8,
    unicast: *const AddrNode,
    anycast: *const c_void,
    multicast: *const c_void,
    dns: *const AddrNode,
    dns_suffix: *const u16,
    description: *const u16,
    friendly: *const u16,
    mac: [u8; 8],
    mac_len: u32,
    flags: u32,
    mtu: u32,
    if_type: u32,
    oper_status: u32,
    ipv6_index: u32,
    zones: [u32; 16],
    prefix: *const c_void,
    tx_speed: u64,
    rx_speed: u64,
    wins: *const c_void,
    gateway: *const AddrNode,
}

pub fn fmt_ipv6(b: &[u8; 16]) -> String {
    let words: Vec<u16> = (0..8).map(|i| (b[2 * i] as u16) << 8 | b[2 * i + 1] as u16).collect();
    // longest run of zero words (length >= 2) becomes "::"
    let (mut best, mut best_len, mut i) = (usize::MAX, 0, 0);
    while i < 8 {
        if words[i] == 0 {
            let s = i;
            while i < 8 && words[i] == 0 {
                i += 1;
            }
            if i - s > best_len && i - s >= 2 {
                best = s;
                best_len = i - s;
            }
        } else {
            i += 1;
        }
    }
    let hex = |r: &[u16]| r.iter().map(|w| format!("{w:x}")).collect::<Vec<_>>().join(":");
    if best == usize::MAX {
        hex(&words)
    } else {
        format!("{}::{}", hex(&words[..best]), hex(&words[best + best_len..]))
    }
}
unsafe fn sockaddr_str(p: *const u8) -> Option<(bool, String)> {
    if p.is_null() {
        return None;
    }
    let fam = *(p as *const u16);
    if fam == 2 {
        let a = std::slice::from_raw_parts(p.add(4), 4);
        Some((true, format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3])))
    } else if fam == 23 {
        let mut b = [0u8; 16];
        b.copy_from_slice(std::slice::from_raw_parts(p.add(8), 16));
        Some((false, fmt_ipv6(&b)))
    } else {
        None
    }
}
unsafe fn addr_list(mut n: *const AddrNode) -> Vec<(bool, String)> {
    let mut v = Vec::new();
    while !n.is_null() {
        if let Some(s) = sockaddr_str((*n).sockaddr) {
            v.push(s);
        }
        n = (*n).next;
    }
    v
}
pub fn fmt_speed(bps: u64) -> String {
    if bps == 0 || bps == u64::MAX {
        String::new()
    } else if bps >= 1_000_000_000 {
        tf!("{0} Gbps", format!("{:.1}", bps as f64 / 1e9)).replace(".0 ", " ")
    } else {
        tf!("{0} Mbps", bps / 1_000_000)
    }
}

fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    unsafe {
        let mut size = 32 * 1024u32;
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..3 {
            buf = vec![0u64; size as usize / 8 + 1];
            let r = GetAdaptersAddresses(0, 0x80 | 0x2 | 0x4, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, &mut size);
            if r == 0 {
                break;
            }
            if r != 111 {
                return out; // not ERROR_BUFFER_OVERFLOW
            }
        }
        let mut p = buf.as_ptr() as *const IpAdapterAddresses;
        while !p.is_null() {
            let a = &*p;
            p = a.next;
            if a.if_type == 24 || a.if_type == 131 {
                continue; // loopback, tunnel
            }
            let mut ad = Adapter {
                id: std::ffi::CStr::from_ptr(a.adapter_name as *const _).to_string_lossy().to_string(),
                name: from_ptr(a.friendly),
                description: from_ptr(a.description),
                kind: match a.if_type {
                    6 => "Ethernet".into(),
                    71 => "Wi-Fi".into(),
                    243 | 244 => tr!("Mobile broadband").into(),
                    _ => tr!("Other").into(),
                },
                up: a.oper_status == 1,
                speed: a.rx_speed.max(a.tx_speed),
                mac: a.mac[..(a.mac_len as usize).min(8)].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-"),
                ..Default::default()
            };
            for (v4, s) in addr_list(a.unicast) {
                if v4 {
                    ad.ipv4.push(s)
                } else {
                    ad.ipv6.push(s)
                }
            }
            ad.gateways = addr_list(a.gateway).into_iter().map(|x| x.1).collect();
            ad.dns = addr_list(a.dns).into_iter().map(|x| x.1).collect();
            out.push(ad);
        }
    }
    out.sort_by_key(|a| (!a.up, a.name.to_lowercase()));
    out
}

fn guid_str(g: &GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7]
    )
}

/// Connected networks from the Network List Manager.
fn networks(adapters: &[Adapter]) -> Vec<Network> {
    const CLSID_NLM: GUID = guid(0xDCB00C01, 0x570F, 0x4A9B, [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B]);
    const IID_NLM: GUID = guid(0xDCB00000, 0x570F, 0x4A9B, [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B]);
    let mut out = Vec::new();
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_NLM, std::ptr::null_mut(), CLSCTX_ALL, &IID_NLM, &mut p) != 0 || p.is_null() {
            return out;
        }
        let nlm = Com(p);
        type GetNetworks = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        let mut en: *mut c_void = std::ptr::null_mut();
        if nlm.f::<GetNetworks>(7)(nlm.0, 1 /*CONNECTED*/, &mut en) != 0 || en.is_null() {
            return out;
        }
        let en = Com(en);
        type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
        type GetBstr = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT;
        type GetU32 = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
        type GetObj = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
        type GetGuid = unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT;
        loop {
            let mut n: *mut c_void = std::ptr::null_mut();
            let mut got = 0u32;
            if en.f::<Next>(8)(en.0, 1, &mut n, &mut got) != 0 || got == 0 || n.is_null() {
                break;
            }
            let net = Com(n);
            let mut b: *mut u16 = std::ptr::null_mut();
            let mut nw = Network::default();
            if net.f::<GetBstr>(7)(net.0, &mut b) == 0 && !b.is_null() {
                nw.name = from_ptr(b);
                SysFreeString(b);
            }
            let mut cat = 0u32;
            net.f::<GetU32>(18)(net.0, &mut cat);
            nw.category = match cat {
                0 => tr!("Public network").into(),
                1 => tr!("Private network").into(),
                _ => tr!("Domain network").into(),
            };
            let mut conn = 0u32;
            net.f::<GetU32>(17)(net.0, &mut conn);
            nw.access = if conn & 0x440 != 0 {
                tr!("Internet").into()
            } else if conn & 0x220 != 0 {
                tr!("Local network").into()
            } else if conn & 0x110 != 0 {
                tr!("No internet access").into()
            } else {
                tr!("No network access").into()
            };
            let mut ce: *mut c_void = std::ptr::null_mut();
            if net.f::<GetObj>(13)(net.0, &mut ce) == 0 && !ce.is_null() {
                let ce = Com(ce);
                loop {
                    let mut c: *mut c_void = std::ptr::null_mut();
                    let mut got = 0u32;
                    if ce.f::<Next>(8)(ce.0, 1, &mut c, &mut got) != 0 || got == 0 || c.is_null() {
                        break;
                    }
                    let c = Com(c);
                    let mut g = GUID::default();
                    if c.f::<GetGuid>(12)(c.0, &mut g) == 0 {
                        let id = guid_str(&g);
                        let name = adapters.iter().find(|a| a.id.eq_ignore_ascii_case(&id)).map_or(id, |a| a.name.clone());
                        nw.adapters.push(name);
                    }
                }
            }
            out.push(nw);
        }
    }
    out
}

pub fn net_info() -> NetInfo {
    let adapters = adapters();
    NetInfo { networks: networks(&adapters), adapters }
}

// ------------------------------------------------------------------ devices and printers
#[derive(Clone, Debug, Default)]
pub struct Printer {
    pub name: String,
    pub status: String,
    pub jobs: u32,
    pub default: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Device {
    pub name: String,
    pub class: String,
    pub instance: String,
}
#[derive(Clone, Debug, Default)]
pub struct DevInfo {
    pub printers: Vec<Printer>,
    pub devices: Vec<Device>,
}

fn default_printer() -> String {
    let mut buf = [0u16; 512];
    let mut n = 512u32;
    unsafe {
        if GetDefaultPrinterW(buf.as_mut_ptr(), &mut n) != 0 {
            return from_wz(&buf);
        }
    }
    String::new()
}
fn printer_status(s: u32) -> String {
    const NAMES: [(u32, &str); 9] = [(0x1, "Paused"), (0x2, "Error"), (0x8, "Paper jam"), (0x10, "Out of paper"), (0x80, "Offline"), (0x400, "Printing"), (0x1000, "Not available"), (0x40000, "Toner low"), (0x100000, "User intervention required")];
    let v: Vec<&str> = NAMES.iter().filter(|(b, _)| s & b != 0).map(|x| crate::i18n::tr(x.1)).collect();
    if v.is_empty() {
        tr!("Ready").into()
    } else {
        v.join(", ")
    }
}

fn printers() -> Vec<Printer> {
    let mut out = Vec::new();
    let def = default_printer();
    unsafe {
        let flags = 0x2 | 0x4; // PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS
        let mut need = 0u32;
        let mut n = 0u32;
        EnumPrintersW(flags, std::ptr::null(), 2, std::ptr::null_mut(), 0, &mut need, &mut n);
        if need == 0 {
            return out;
        }
        let mut buf = vec![0u64; need as usize / 8 + 1];
        if EnumPrintersW(flags, std::ptr::null(), 2, buf.as_mut_ptr() as *mut u8, need, &mut need, &mut n) == 0 {
            return out;
        }
        // PRINTER_INFO_2W: 13 pointers then 8 DWORDs.
        let stride = 13 * 8 + 8 * 4;
        let base = buf.as_ptr() as *const u8;
        for i in 0..n as usize {
            let e = base.add(i * stride);
            let ptr = |k: usize| *(e.add(k * 8) as *const *const u16);
            let dw = |k: usize| *(e.add(13 * 8 + k * 4) as *const u32);
            let name = from_ptr(ptr(1));
            out.push(Printer { default: name == def, name, status: printer_status(dw(5)), jobs: dw(6) });
        }
    }
    out.sort_by_key(|p| (!p.default, p.name.to_lowercase()));
    out
}

/// Classes shown in Devices and Printers, with headings.
pub const DEVICE_CLASSES: [(&str, &str); 9] = [
    ("Monitor", "Displays"),
    ("Keyboard", "Keyboards"),
    ("Mouse", "Mice and pointing devices"),
    ("AudioEndpoint", "Audio"),
    ("Bluetooth", "Bluetooth"),
    ("Camera", "Cameras"),
    ("Image", "Cameras and scanners"),
    ("WPD", "Portable devices"),
    ("Biometric", "Biometric devices"),
];

fn devices() -> Vec<Device> {
    let mut out: Vec<Device> = Vec::new();
    unsafe {
        let set = SetupDiGetClassDevsW(std::ptr::null(), std::ptr::null(), 0, 0x2 | 0x4);
        if set == -1 {
            return out;
        }
        let prop = |d: &SP_DEVINFO_DATA, id: u32| -> String {
            let mut buf = [0u16; 512];
            let mut t = 0u32;
            if SetupDiGetDeviceRegistryPropertyW(set, d, id, &mut t, buf.as_mut_ptr() as *mut u8, 1024, std::ptr::null_mut()) != 0 {
                from_wz(&buf)
            } else {
                String::new()
            }
        };
        let mut i = 0;
        loop {
            let mut d: SP_DEVINFO_DATA = zeroed();
            d.cb = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
            if SetupDiEnumDeviceInfo(set, i, &mut d) == 0 {
                break;
            }
            i += 1;
            let class = prop(&d, 7); // SPDRP_CLASS
            if !DEVICE_CLASSES.iter().any(|c| c.0.eq_ignore_ascii_case(&class)) {
                continue;
            }
            let mut name = prop(&d, 0xC); // SPDRP_FRIENDLYNAME
            if name.is_empty() {
                name = prop(&d, 0); // SPDRP_DEVICEDESC
            }
            let low = name.to_ascii_lowercase();
            if name.is_empty() || ["enumerator", "protocol", "rfcomm", "transport", "avrcp", "generic attribute", "generic access", "service", "radio"].iter().any(|w| low.contains(w)) {
                continue;
            }
            let mut ib = [0u16; 512];
            SetupDiGetDeviceInstanceIdW(set, &d, ib.as_mut_ptr(), 512, std::ptr::null_mut());
            out.push(Device { name, class, instance: from_wz(&ib) });
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    out.sort_by_key(|d| (DEVICE_CLASSES.iter().position(|c| c.0.eq_ignore_ascii_case(&d.class)).unwrap_or(99), d.name.to_lowercase()));
    out.dedup_by(|a, b| a.name == b.name && a.class == b.class);
    out
}

pub fn dev_info() -> DevInfo {
    DevInfo { printers: printers(), devices: devices() }
}

/// Make a printer the default (user action only).
pub fn set_default_printer(name: &str) -> bool {
    unsafe { SetDefaultPrinterW(wz(name).as_ptr()) != 0 }
}

// ------------------------------------------------------------------ power
#[derive(Clone, Debug, Default)]
pub struct PowerInfo {
    /// (scheme guid, name, active)
    pub plans: Vec<(GUID, String, bool)>,
}

fn friendly_name(scheme: &GUID) -> String {
    unsafe {
        let mut size = 0u32;
        PowerReadFriendlyName(0, scheme, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), &mut size);
        if size == 0 {
            return String::new();
        }
        let mut buf = vec![0u16; size as usize / 2 + 1];
        if PowerReadFriendlyName(0, scheme, std::ptr::null(), std::ptr::null(), buf.as_mut_ptr() as *mut u8, &mut size) != 0 {
            return String::new();
        }
        from_wz(&buf)
    }
}

pub fn power_info() -> PowerInfo {
    let mut out = PowerInfo::default();
    unsafe {
        let mut act: *mut GUID = std::ptr::null_mut();
        let active = if PowerGetActiveScheme(0, &mut act) == 0 && !act.is_null() {
            let g = *act;
            LocalFree(act as isize);
            Some(g)
        } else {
            None
        };
        let mut i = 0;
        loop {
            let mut g = GUID::default();
            let mut size = std::mem::size_of::<GUID>() as u32;
            if PowerEnumerate(0, std::ptr::null(), std::ptr::null(), 16 /*ACCESS_SCHEME*/, i, &mut g as *mut GUID as *mut u8, &mut size) != 0 {
                break;
            }
            i += 1;
            let name = friendly_name(&g);
            out.plans.push((g, if name.is_empty() { guid_str(&g) } else { name }, Some(g) == active));
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub id: GUID,
    pub name: String,
    pub active: bool,
}
/// Windows' three plans. Laptops often list only Balanced; the others are
/// still there as templates.
const STANDARD_PLANS: [(GUID, &str); 3] = [
    (guid(0x381b4222, 0xf694, 0x41f0, [0x96, 0x85, 0xff, 0x5b, 0xb2, 0x60, 0xdf, 0x2e]), "Balanced"),
    (guid(0xa1841308, 0x3541, 0x4fab, [0xbc, 0x81, 0xf7, 0x15, 0x56, 0xf2, 0x0b, 0x4a]), "Power saver"),
    (guid(0x8c5e7fda, 0xe8bf, 0x4a96, [0x9a, 0x85, 0xa6, 0xe2, 0x3a, 0x8c, 0x63, 0x5c]), "High performance"),
];

/// The plans to choose from: Windows' three, then the ones someone added.
pub fn power_plans() -> Vec<Plan> {
    let have = power_info().plans;
    let mut v: Vec<Plan> = STANDARD_PLANS
        .iter()
        .map(|(id, name)| match have.iter().find(|p| p.0 == *id) {
            Some(p) => Plan { id: *id, name: p.1.clone(), active: p.2 },
            None => Plan { id: *id, name: name.to_string(), active: false },
        })
        .collect();
    v.extend(have.iter().filter(|p| !STANDARD_PLANS.iter().any(|s| s.0 == p.0)).take(4).map(|p| Plan { id: p.0, name: p.1.clone(), active: p.2 }));
    v
}

/// Switch to a plan, first creating it from its template when it isn't listed.
pub fn select_power_plan(id: &GUID) -> bool {
    unsafe {
        if !power_info().plans.iter().any(|p| p.0 == *id) {
            let mut want = *id;
            let mut dst: *mut GUID = &mut want;
            let r = PowerDuplicateScheme(0, id, &mut dst);
            if r != 0 {
                warn!("power plan: can't create {} ({r})", guid_str(id));
            }
        }
    }
    set_power_plan(id)
}

/// Switch the active power plan (user action only).
pub fn set_power_plan(g: &GUID) -> bool {
    unsafe { PowerSetActiveScheme(0, g) == 0 }
}
