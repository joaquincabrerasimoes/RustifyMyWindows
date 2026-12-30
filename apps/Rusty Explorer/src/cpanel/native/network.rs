//! Network and internet: Wi-Fi and its saved networks, Ethernet, VPN and dial-up
//! (RAS phonebook), mobile hotspot, airplane mode, proxy, adapters, sharing, data
//! usage and the reset. Reading needs no rights; what changes the machine goes
//! through `run_elevated("network", ..)` and is checked again there.
use super::super::catalog::CLSID_CONNECTIONS;
use super::super::sysdata::{self, Key};
use super::*;
use crate::dialogs::{self, Field, Value};
use crate::fileops::set_clipboard_text;
use crate::quick::winrt::{self, iid, HStr};
use core::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::process::CommandExt;

type Done = Result<(), String>;

/// Functions looked up on first use: a missing DLL or export returns `fail`.
macro_rules! late {
    ($dll:literal; $( fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty = $fail:expr; )*) => {
        $(
            #[allow(non_snake_case)]
            unsafe fn $name($($arg: $ty),*) -> $ret {
                static P: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
                let p = *P.get_or_init(|| dynproc($dll, concat!(stringify!($name), "\0").as_bytes()).map_or(0, |p| p as usize));
                if p == 0 {
                    return $fail;
                }
                let f: unsafe extern "system" fn($($ty),*) -> $ret = std::mem::transmute(p);
                f($($arg),*)
            }
        )*
    };
}

mod cellular;
mod eap;
mod limit;
mod qr;
mod share;
mod wps;

late! {
    "wlanapi.dll";
    fn WlanOpenHandle(ver: u32, res: *mut c_void, neg: *mut u32, h: *mut HANDLE) -> u32 = 1;
    fn WlanCloseHandle(h: HANDLE, res: *mut c_void) -> u32 = 1;
    fn WlanEnumInterfaces(h: HANDLE, res: *mut c_void, list: *mut *mut u8) -> u32 = 1;
    fn WlanGetAvailableNetworkList(h: HANDLE, g: *const GUID, flags: u32, res: *mut c_void, list: *mut *mut u8) -> u32 = 1;
    fn WlanScan(h: HANDLE, g: *const GUID, ssid: *const c_void, ie: *const c_void, res: *mut c_void) -> u32 = 1;
    fn WlanFreeMemory(p: *mut u8) -> () = ();
    fn WlanQueryInterface(h: HANDLE, g: *const GUID, op: u32, res: *mut c_void, size: *mut u32, data: *mut *mut u8, ty: *mut u32) -> u32 = 1;
    fn WlanSetInterface(h: HANDLE, g: *const GUID, op: u32, size: u32, data: *const c_void, res: *mut c_void) -> u32 = 1;
    fn WlanConnect(h: HANDLE, g: *const GUID, params: *const ConnParams, res: *mut c_void) -> u32 = 1;
    fn WlanDisconnect(h: HANDLE, g: *const GUID, res: *mut c_void) -> u32 = 1;
    fn WlanGetProfileList(h: HANDLE, g: *const GUID, res: *mut c_void, list: *mut *mut u8) -> u32 = 1;
    fn WlanGetProfile(h: HANDLE, g: *const GUID, name: *const u16, res: *mut c_void, xml: *mut *mut u16, flags: *mut u32, access: *mut u32) -> u32 = 1;
    fn WlanSetProfile(h: HANDLE, g: *const GUID, flags: u32, xml: *const u16, sec: *const u16, overwrite: BOOL, res: *mut c_void, reason: *mut u32) -> u32 = 1;
    fn WlanGetNetworkBssList(h: HANDLE, g: *const GUID, ssid: *const c_void, kind: u32, secure: BOOL, res: *mut c_void, list: *mut *mut u8) -> u32 = 1;
    fn WlanDeleteProfile(h: HANDLE, g: *const GUID, name: *const u16, res: *mut c_void) -> u32 = 1;
}
late! {
    "wcmapi.dll";
    fn WcmQueryProperty(g: *const GUID, profile: *const u16, prop: i32, res: *mut c_void, size: *mut u32, data: *mut *mut u8) -> u32 = 1;
    fn WcmSetProperty(g: *const GUID, profile: *const u16, prop: i32, res: *mut c_void, size: u32, data: *const u8) -> u32 = 1;
    fn WcmFreeMemory(p: *mut u8) -> () = ();
}
late! {
    "rasapi32.dll";
    fn RasEnumEntriesW(res: *const u16, pbk: *const u16, out: *mut u8, cb: *mut u32, n: *mut u32) -> u32 = 126;
    fn RasEnumConnectionsW(out: *mut u8, cb: *mut u32, n: *mut u32) -> u32 = 126;
    fn RasEnumDevicesW(out: *mut u8, cb: *mut u32, n: *mut u32) -> u32 = 126;
    fn RasGetEntryPropertiesW(pbk: *const u16, name: *const u16, e: *mut u8, cb: *mut u32, dev: *mut u8, cbdev: *mut u32) -> u32 = 126;
    fn RasSetEntryPropertiesW(pbk: *const u16, name: *const u16, e: *const u8, cb: u32, dev: *const u8, cbdev: u32) -> u32 = 126;
    fn RasRenameEntryW(pbk: *const u16, old: *const u16, new: *const u16) -> u32 = 126;
    fn RasDeleteEntryW(pbk: *const u16, name: *const u16) -> u32 = 126;
    fn RasGetEntryDialParamsW(pbk: *const u16, p: *mut u8, has_password: *mut BOOL) -> u32 = 126;
    fn RasSetCredentialsW(pbk: *const u16, name: *const u16, c: *const u8, clear: BOOL) -> u32 = 126;
    fn RasDialW(ext: *const c_void, pbk: *const u16, p: *const u8, kind: u32, notify: *const c_void, conn: *mut isize) -> u32 = 126;
    fn RasHangUpW(conn: isize) -> u32 = 126;
    fn RasGetConnectStatusW(conn: isize, st: *mut u8) -> u32 = 126;
    fn RasSetCustomAuthDataW(pbk: *const u16, name: *const u16, data: *const u8, n: u32) -> u32 = 126;
    fn RasGetEapUserIdentityW(pbk: *const u16, name: *const u16, flags: u32, hwnd: HWND, out: *mut *mut u8) -> u32 = 126;
    fn RasFreeEapUserIdentityW(p: *mut u8) -> () = ();
    fn RasGetErrorStringW(code: u32, buf: *mut u16, n: u32) -> u32 = 126;
}
late! {
    "wininet.dll";
    fn InternetQueryOptionW(h: isize, opt: u32, buf: *mut c_void, n: *mut u32) -> BOOL = 0;
    fn InternetSetOptionW(h: isize, opt: u32, buf: *const c_void, n: u32) -> BOOL = 0;
}
// the DNS calls are newer than the rest of iphlpapi
late! {
    "iphlpapi.dll";
    fn GetInterfaceDnsSettings(g: GUID, s: *mut DnsSettings) -> u32 = 127;
    fn SetInterfaceDnsSettings(g: GUID, s: *const DnsSettings) -> u32 = 127;
    fn FreeInterfaceDnsSettings(s: *mut DnsSettings) -> () = ();
    fn GetIfEntry2(row: *mut u8) -> u32 = 127;
}

#[link(name = "iphlpapi", kind = "raw-dylib")]
extern "system" {
    fn GetAdaptersAddresses(family: u32, flags: u32, r: *mut c_void, buf: *mut u8, size: *mut u32) -> u32;
}
#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn CM_Locate_DevNodeW(dev: *mut u32, id: *const u16, flags: u32) -> u32;
    fn CM_Get_DevNode_Status(status: *mut u32, problem: *mut u32, dev: u32, flags: u32) -> u32;
    fn CM_Disable_DevNode(dev: u32, flags: u32) -> u32;
    fn CM_Enable_DevNode(dev: u32, flags: u32) -> u32;
}
#[link(name = "oleaut32", kind = "raw-dylib")]
extern "system" {
    fn SysAllocString(s: *const u16) -> *mut u16;
    fn SysFreeString(s: *mut u16);
}
#[link(name = "netapi32", kind = "raw-dylib")]
extern "system" {
    fn NetApiBufferFree(p: *mut c_void) -> u32;
    fn NetUserEnum(server: *const u16, level: u32, filter: u32, buf: *mut *mut UserInfo20, max: u32, read: *mut u32, total: *mut u32, resume: *mut u32) -> u32;
    fn NetUserSetInfo(server: *const u16, name: *const u16, level: u32, buf: *const u32, err: *mut u32) -> u32;
    fn NetShareAdd(server: *const u16, level: u32, buf: *const ShareInfo502, err: *mut u32) -> u32;
    fn NetShareDel(server: *const u16, name: *const u16, res: u32) -> u32;
    fn NetShareGetInfo(server: *const u16, name: *const u16, level: u32, buf: *mut *mut c_void) -> u32;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(s: *const u16, rev: u32, sd: *mut *mut c_void, n: *mut u32) -> BOOL;
    fn LookupAccountNameW(sys: *const u16, name: *const u16, sid: *mut u8, cb: *mut u32, dom: *mut u16, cd: *mut u32, kind: *mut u32) -> BOOL;
    fn LsaOpenPolicy(sys: *const c_void, attrs: *const LsaAttrs, access: u32, h: *mut isize) -> i32;
    fn LsaAddAccountRights(h: isize, sid: *const u8, rights: *const LsaString, n: u32) -> i32;
    fn LsaRemoveAccountRights(h: isize, sid: *const u8, all: u8, rights: *const LsaString, n: u32) -> i32;
    fn LsaClose(h: isize) -> i32;
}

#[repr(C)]
struct ConnParams {
    mode: u32,
    profile: *const u16,
    ssid: *const c_void,
    bssids: *const c_void,
    bss_type: u32,
    flags: u32,
}
/// DNS_INTERFACE_SETTINGS3; the older versions are its first fields.
#[repr(C)]
struct DnsSettings {
    version: u32,
    flags: u64,
    domain: *const u16,
    servers: *const u16,
    search: *const u16,
    registration: u32,
    register_name: u32,
    llmnr: u32,
    query_name: u32,
    profile_servers: *const u16,
    disable_unconstrained: u32,
    more_search: *const u16,
    n_props: u32,
    props: *const DnsProp,
    n_profile_props: u32,
    profile_props: *const DnsProp,
}
#[repr(C)]
struct DnsProp {
    version: u32,
    index: u32,
    kind: u32,
    doh: *const DnsDoh,
}
#[repr(C)]
struct DnsDoh {
    template: *const u16,
    flags: u64,
}
#[repr(C)]
struct UserInfo20 {
    name: *const u16,
    full: *const u16,
    comment: *const u16,
    flags: u32,
    id: u32,
}
#[repr(C)]
struct ShareInfo502 {
    name: *const u16,
    kind: u32,
    remark: *const u16,
    permissions: u32,
    max_uses: u32,
    uses: u32,
    path: *const u16,
    password: *const u16,
    reserved: u32,
    sd: *mut c_void,
}
#[repr(C)]
struct LsaString {
    len: u16,
    max: u16,
    buf: *const u16,
}
#[repr(C)]
struct LsaAttrs {
    len: u32,
    root: isize,
    name: *const c_void,
    attrs: u32,
    sd: *const c_void,
    qos: *const c_void,
}
const _: () = assert!(std::mem::size_of::<DnsSettings>() == 112 && std::mem::size_of::<DnsProp>() == 24 && std::mem::size_of::<DnsDoh>() == 16 && std::mem::size_of::<ConnParams>() == 40);

// ------------------------------------------------------------------ pages
pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    Some(match key {
        "Network/Wifi" => Box::new(WifiPage { c: Ctx::new(hwnd, || (wifi_read(), ads_read("Wi-Fi"))) }),
        "Network/WifiProfiles" => Box::new(Profiles { c: Ctx::new(hwnd, wifi_profiles), one: false, open: None, by_name: false }),
        "Network/WifiProfileProperties" => Box::new(Profiles { c: Ctx::new(hwnd, wifi_profiles), one: true, open: None, by_name: false }),
        "Network/Ethernet" => Box::new(Adapters { c: Ctx::new(hwnd, || ads_read("Ethernet")), open: None, kind: "Ethernet" }),
        "Network/MobileBroadband" => Box::new(cellular::Mobile::new(hwnd, Adapters { c: Ctx::new(hwnd, || ads_read(tr!("Mobile broadband"))), open: None, kind: tr!("Mobile broadband") })),
        "Network/VPN" => Box::new(Ras { c: Ctx::new(hwnd, ras_read), vpn: true, open: None }),
        "Network/Dialup" => Box::new(Ras { c: Ctx::new(hwnd, ras_read), vpn: false, open: None }),
        "Network/MobileHotspot" => Box::new(Hotspot { c: Ctx::new(hwnd, || mta(hotspot_read).unwrap_or_default()) }),
        "Network/AirplaneMode" => Box::new(Airplane { c: Ctx::new(hwnd, || mta(radios_read).unwrap_or_default()) }),
        "Network/Proxy" => Box::new(ProxyPage { c: Ctx::new(hwnd, || proxy_read("")) }),
        "Network/DirectAccess" => Box::new(DirectAccess(reg_exists("SOFTWARE\\Policies\\Microsoft\\Windows\\NetworkConnectivityAssistant"))),
        "Network/ManageAdapterOptions" => Box::new(Nics { c: Ctx::new(hwnd, nics_read), open: None }),
        "Network/AdvancedSharing" => Box::new(SharingPage { c: Ctx::new(hwnd, sharing_read) }),
        "Network/HardwareAndConnectionProperties" => Box::new(Hardware { c: Ctx::new(hwnd, || ads_read("")) }),
        "Network/NetworkReset" => Box::new(Reset { c: Ctx::new(hwnd, || ()), done: Arc::new(Mutex::new(false)) }),
        "Network/DataUsage" => {
            let sel = Arc::new(Mutex::new((String::new(), 2usize)));
            let s = sel.clone();
            Box::new(Usage { c: Ctx::new(hwnd, move || {
                let (name, period) = s.lock().unwrap().clone();
                mta(move || usage_read(&name, period)).unwrap_or_default()
            }), sel })
        }
        _ => return None,
    })
}

#[derive(Default)]
struct Job {
    busy: Option<String>,
    note: Option<String>,
}
/// What a page shows, how to read it again, and the change under way.
struct Ctx<T> {
    hwnd: HWND,
    data: Load<T>,
    read: Arc<dyn Fn() -> T + Send + Sync>,
    job: Arc<Mutex<Job>>,
}
impl<T: Send + 'static> Ctx<T> {
    fn new(hwnd: HWND, read: impl Fn() -> T + Send + Sync + 'static) -> Ctx<T> {
        let read: Arc<dyn Fn() -> T + Send + Sync> = Arc::new(read);
        let r = read.clone();
        Ctx { hwnd, data: Load::new(hwnd, move || r()), read, job: Default::default() }
    }
    /// Change something on a thread, then read the page again.
    fn run(&self, what: &str, work: impl FnOnce() -> Done + Send + 'static) {
        {
            let mut j = self.job.lock().unwrap();
            if j.busy.is_some() {
                return;
            }
            *j = Job { busy: Some(what.to_string()), note: None };
        }
        let (job, read, hwnd) = (self.job.clone(), self.read.clone(), self.hwnd);
        self.data.again(hwnd, move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(tr!("Something went wrong.").into()));
            {
                let mut j = job.lock().unwrap();
                j.busy = None;
                j.note = r.err().filter(|e| !e.is_empty());
            }
            invalidate(hwnd);
            read()
        });
    }
    /// The change under way or what went wrong. False (after a line of text) while loading.
    fn head(&self, p: &mut Pen) -> bool {
        {
            let j = self.job.lock().unwrap();
            if let Some(b) = &j.busy {
                p.para(b, p.t.dim);
            }
            if let Some(n) = &j.note {
                p.para(n, p.t.danger);
            }
        }
        let ready = self.data.get().is_some();
        if !ready {
            p.para(tr!("Loading..."), p.t.dim);
        }
        ready
    }
    fn busy(&self) -> bool {
        self.job.lock().unwrap().busy.is_some()
    }
}

// ------------------------------------------------------------------ helpers
fn elev(args: &[&str]) -> Done {
    if run_elevated("network", args) {
        Ok(())
    } else {
        Err(tr!("The change wasn't made.").into())
    }
}
/// WinRT work in a multithreaded apartment.
fn mta<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::spawn(move || {
        unsafe { CoInitializeEx(std::ptr::null_mut(), 0) };
        f()
    }).join().ok()
}
fn code(e: u32) -> Done {
    if e == 0 {
        Ok(())
    } else {
        Err(error_text(e))
    }
}
/// Run a tool of System32 without a window; what it printed when it fails.
fn tool(exe: &str, args: &[&str]) -> Done {
    let path = expand_env(&format!("%SystemRoot%\\System32\\{exe}"));
    match std::process::Command::new(path).args(args).creation_flags(0x0800_0000).output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => {
            let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
            Err(if t.is_empty() { tf!("{0} failed.", exe) } else { t })
        }
        Err(e) => Err(e.to_string()),
    }
}
fn reg_exists(path: &str) -> bool {
    Key::open(HKEY_LOCAL_MACHINE, path, 0).is_some()
}
fn reg_put(path: &str, name: &str, kind: u32, data: &[u8]) -> Done {
    unsafe {
        let mut k: HKEY = 0;
        let r = RegCreateKeyExW(HKEY_LOCAL_MACHINE, wz(path).as_ptr(), 0, std::ptr::null(), 0, KEY_WRITE, std::ptr::null_mut(), &mut k, std::ptr::null_mut());
        if r != 0 {
            return Err(error_text(r as u32));
        }
        let r = RegSetValueExW(k, wz(name).as_ptr(), 0, kind, data.as_ptr(), data.len() as u32);
        RegCloseKey(k);
        code(r as u32)
    }
}
fn reg_put_dword(path: &str, name: &str, v: u32) -> Done {
    reg_put(path, name, REG_DWORD, &v.to_le_bytes())
}
/// The strings of a REG_MULTI_SZ.
fn reg_multi(path: &str, name: &str) -> Vec<String> {
    let b = reg_get_binary(HKEY_LOCAL_MACHINE, path, name).unwrap_or_default();
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    w.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy).collect()
}
fn parse_guid(s: &str) -> Option<GUID> {
    let t = s.trim_matches(|c| c == '{' || c == '}');
    let b = t.as_bytes();
    let ok = b.len() == 36 && b.iter().enumerate().all(|(i, c)| if matches!(i, 8 | 13 | 18 | 23) { *c == b'-' } else { c.is_ascii_hexdigit() });
    ok.then(|| iid(t))
}
fn guid_text(g: &GUID) -> String {
    let d = &g.data4;
    format!("{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}", g.data1, g.data2, g.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7])
}
unsafe fn r32(p: *const u8, at: usize) -> u32 {
    (p.add(at) as *const u32).read_unaligned()
}
unsafe fn rptr(p: *const u8, at: usize) -> *const u8 {
    (p.add(at) as *const *const u8).read_unaligned()
}
/// A string of at most `max` characters at a byte offset.
unsafe fn rstr(p: *const u8, at: usize, max: usize) -> String {
    let v: Vec<u16> = (0..max).map(|i| (p.add(at + i * 2) as *const u16).read_unaligned()).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&v)
}
fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}
fn on_off(b: bool) -> &'static str {
    if b { "1" } else { "0" }
}

// ------------------------------------------------------------------ adapters: addresses, DNS
#[derive(Clone, Default, Debug, PartialEq)]
struct Dns {
    addr: String,
    /// 0 off, 1 the known template of the server, 2 a template of its own
    doh: u8,
    template: String,
    fallback: bool,
}
#[derive(Clone, Default)]
struct Ad {
    a: sysdata::Adapter,
    index: u32,
    index6: u32,
    dhcp: bool,
    v4: Vec<(String, u8)>,
    /// address, prefix length, entered by hand
    v6: Vec<(String, u8, bool)>,
    /// Static IPv4 settings saved for the adapter: address, mask, gateway.
    fixed: Vec<String>,
    dns4: Vec<Dns>,
    dns6: Vec<Dns>,
    net: Option<(String, String, String)>,
    metered: bool,
    driver: String,
    maker: String,
}

fn dusm_key(guid: &str) -> String {
    format!("SOFTWARE\\Microsoft\\DusmSvc\\Profiles\\{guid}\\*")
}
/// Adapters of a kind ("" = all) with their settings.
fn ads_read(kind: &str) -> Vec<Ad> {
    let info = sysdata::net_info();
    let ips = ip_read();
    let drivers = nic_keys();
    info.adapters.iter().filter(|a| kind.is_empty() || a.kind == kind).map(|a| {
        let mut d = ips.iter().find(|i| i.a.id.eq_ignore_ascii_case(&a.id)).cloned().unwrap_or_default();
        d.a = a.clone();
        let tcp = format!("SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces\\{}", a.id);
        if reg_get_dword(HKEY_LOCAL_MACHINE, &tcp, "EnableDHCP") == Some(0) {
            d.dhcp = false;
            let first = |n: &str| reg_multi(&tcp, n).into_iter().next().unwrap_or_default();
            let ip = first("IPAddress");
            if !ip.is_empty() && ip != "0.0.0.0" {
                d.fixed = vec![ip, first("SubnetMask"), first("DefaultGateway")];
            }
        }
        d.dns4 = dns_read(&a.id, false);
        d.dns6 = dns_read(&a.id, true);
        d.net = info.networks.iter().find(|n| n.adapters.contains(&a.name)).map(|n| (n.name.clone(), n.category.clone(), n.access.clone()));
        d.metered = reg_get_dword(HKEY_LOCAL_MACHINE, &dusm_key(&a.id), "UserCost") == Some(2);
        if let Some(n) = drivers.iter().find(|n| n.guid.eq_ignore_ascii_case(&a.id)) {
            d.driver = n.driver.clone();
            d.maker = n.maker.clone();
        }
        d
    }).collect()
}
/// Index, DHCP and addresses of every adapter (offsets of IP_ADAPTER_ADDRESSES).
fn ip_read() -> Vec<Ad> {
    let mut out = vec![];
    unsafe {
        let mut size = 32 * 1024u32;
        let mut buf: Vec<u64> = vec![];
        let mut r = 111;
        for _ in 0..4 {
            buf = vec![0; size as usize / 8 + 1];
            r = GetAdaptersAddresses(0, 0x80 | 0x2 | 0x4, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, &mut size);
            if r != 111 {
                break;
            }
        }
        if r != 0 {
            return out;
        }
        let mut p = buf.as_ptr() as *const u8;
        while !p.is_null() {
            let mut d = Ad { index: r32(p, 4), index6: r32(p, 108), dhcp: r32(p, 92) & 4 != 0, ..Default::default() };
            d.a.id = std::ffi::CStr::from_ptr(rptr(p, 16) as *const _).to_string_lossy().to_string();
            let mut u = rptr(p, 24);
            while !u.is_null() {
                let sa = rptr(u, 16);
                let len = *u.add(56);
                if !sa.is_null() {
                    match (sa as *const u16).read_unaligned() {
                        2 => d.v4.push((Ipv4Addr::from(*(sa.add(4) as *const [u8; 4])).to_string(), len)),
                        23 => d.v6.push((Ipv6Addr::from(*(sa.add(8) as *const [u8; 16])).to_string(), len, r32(u, 32) == 1 /*IpPrefixOriginManual*/)),
                        _ => {}
                    }
                }
                u = rptr(u, 8);
            }
            out.push(d);
            p = rptr(p, 8);
        }
    }
    out
}

/// The DNS servers set by hand; none when they come from the network.
fn dns_read(guid: &str, v6: bool) -> Vec<Dns> {
    let Some(g) = parse_guid(guid) else { return vec![] };
    for version in [3u32, 1] {
        unsafe {
            let mut s: DnsSettings = std::mem::zeroed();
            s.version = version;
            s.flags = v6 as u64;
            if GetInterfaceDnsSettings(g, &mut s) != 0 {
                continue;
            }
            let list = if s.servers.is_null() { String::new() } else { from_ptr(s.servers) };
            let mut out: Vec<Dns> = list.split([',', ' ', ';']).filter(|x| !x.is_empty()).map(|x| Dns { addr: x.into(), ..Default::default() }).collect();
            if version == 3 && !s.props.is_null() {
                for i in 0..s.n_props.min(32) as usize {
                    let pr = &*s.props.add(i);
                    if pr.kind == 1 && !pr.doh.is_null() {
                        if let Some(d) = out.get_mut(pr.index as usize) {
                            let q = &*pr.doh;
                            d.doh = if q.flags & 2 != 0 { 2 } else { (q.flags & 1) as u8 };
                            d.fallback = q.flags & 4 != 0;
                            d.template = if q.template.is_null() { String::new() } else { from_ptr(q.template) };
                        }
                    }
                }
            }
            FreeInterfaceDnsSettings(&mut s);
            return out;
        }
    }
    vec![]
}
fn dns_write(guid: &str, v6: bool, servers: &[Dns]) -> Done {
    let g = parse_guid(guid).ok_or(tr!("Unknown adapter."))?;
    let list = wz(&servers.iter().map(|d| d.addr.as_str()).collect::<Vec<_>>().join(","));
    let templates: Vec<Vec<u16>> = servers.iter().map(|d| wz(&d.template)).collect();
    let used: Vec<usize> = (0..servers.len()).filter(|&i| servers[i].doh != 0).collect();
    let doh: Vec<DnsDoh> = used.iter().map(|&i| DnsDoh {
        template: if servers[i].doh == 2 { templates[i].as_ptr() } else { std::ptr::null() },
        flags: servers[i].doh as u64 | if servers[i].fallback { 4 } else { 0 },
    }).collect();
    let props: Vec<DnsProp> = used.iter().zip(&doh).map(|(&i, d)| DnsProp { version: 1, index: i as u32, kind: 1, doh: d }).collect();
    unsafe {
        let mut s: DnsSettings = std::mem::zeroed();
        s.version = 3;
        s.flags = v6 as u64 | 2 /*NAMESERVER*/ | 0x1000 /*DOH*/;
        s.servers = list.as_ptr();
        s.n_props = props.len() as u32;
        s.props = if props.is_empty() { std::ptr::null() } else { props.as_ptr() };
        let mut e = SetInterfaceDnsSettings(g, &s);
        if e != 0 && props.is_empty() {
            // Windows without DNS over HTTPS
            s.version = 1;
            s.flags = v6 as u64 | 2;
            e = SetInterfaceDnsSettings(g, &s);
        }
        code(e)
    }
}
fn doh_known(addr: &str) -> bool {
    reg_exists(&format!("SYSTEM\\CurrentControlSet\\Services\\Dnscache\\Parameters\\DohWellKnownServers\\{addr}"))
}

/// Subnet mask or prefix length ("255.255.255.0", "24", "/24").
fn parse_mask(s: &str) -> Option<u8> {
    let s = s.trim().trim_start_matches('/');
    let n = match s.parse::<u8>() {
        Ok(n) => n,
        Err(_) => {
            let m = u32::from(s.parse::<Ipv4Addr>().ok()?);
            if m.leading_ones() + m.trailing_zeros() != 32 {
                return None;
            }
            m.leading_ones() as u8
        }
    };
    (1..=32).contains(&n).then_some(n)
}
fn mask_text(n: u8) -> String {
    Ipv4Addr::from(u32::MAX.checked_shl(32 - n as u32).unwrap_or(0)).to_string()
}
fn check_v4(addr: &str, mask: &str, gw: &str) -> Result<(Ipv4Addr, u8, Option<Ipv4Addr>), String> {
    let ip: Ipv4Addr = addr.trim().parse().map_err(|_| tr!("Enter the IP address as four numbers, for example 192.168.1.20."))?;
    let n = parse_mask(mask).ok_or(tr!("Enter a valid subnet mask, for example 255.255.255.0 (or its length, 24)."))?;
    let m = u32::MAX.checked_shl(32 - n as u32).unwrap_or(0);
    let v = u32::from(ip);
    if ip.is_loopback() || ip.is_multicast() || ip.is_broadcast() || ip.octets()[0] == 0 || ip.octets()[0] >= 240 {
        return Err(tr!("That address can't be used by an adapter.").into());
    }
    if n < 31 && (v & !m == 0 || v & !m == !m) {
        return Err(tr!("That address is the network's own or its broadcast address: use another one.").into());
    }
    let gw = gw.trim();
    if gw.is_empty() {
        return Ok((ip, n, None));
    }
    let g: Ipv4Addr = gw.parse().map_err(|_| tr!("Enter the gateway as four numbers, or leave it empty."))?;
    if u32::from(g) & m != v & m || g == ip {
        return Err(tr!("The gateway must be another address of the same subnet.").into());
    }
    Ok((ip, n, Some(g)))
}
fn check_v6(addr: &str, len: &str, gw: &str) -> Result<(Ipv6Addr, u8, Option<Ipv6Addr>), String> {
    let ip: Ipv6Addr = addr.trim().parse().map_err(|_| tr!("Enter a valid IPv6 address."))?;
    if ip.is_loopback() || ip.is_multicast() || ip.is_unspecified() {
        return Err(tr!("That address can't be used by an adapter.").into());
    }
    let n: u8 = len.trim().trim_start_matches('/').parse().ok().filter(|n| (1..=128).contains(n)).ok_or(tr!("Enter the subnet prefix length, 1 to 128 (usually 64)."))?;
    let gw = gw.trim();
    if gw.is_empty() {
        return Ok((ip, n, None));
    }
    let g: Ipv6Addr = gw.parse().map_err(|_| tr!("Enter a valid gateway, or leave it empty."))?;
    if g == ip || g.is_unspecified() || g.is_multicast() {
        return Err(tr!("Enter a valid gateway, or leave it empty.").into());
    }
    Ok((ip, n, Some(g)))
}
fn check_dns(d: &Dns, v6: bool) -> Done {
    let ip: IpAddr = d.addr.parse().map_err(|_| tf!("\"{0}\" isn't a valid DNS server address.", d.addr))?;
    if ip.is_ipv6() != v6 || ip.is_unspecified() || ip.is_multicast() {
        return Err(tf!("\"{0}\" isn't an {1} server address.", d.addr, if v6 { "IPv6" } else { "IPv4" }));
    }
    if d.doh == 2 && !(d.template.starts_with("https://") && d.template.len() > 10 && !d.template.contains(char::is_whitespace)) {
        return Err(tr!("The DNS over HTTPS template must be an address that starts with https://").into());
    }
    if d.doh > 2 {
        return Err(tr!("Unknown DNS over HTTPS choice.").into());
    }
    Ok(())
}

// controls of one adapter
const AD_PROFILE: u32 = 1;
const AD_METERED: u32 = 2;
const AD_IP4: u32 = 3;
const AD_DNS4: u32 = 4;
const AD_IP6: u32 = 5;
const AD_DNS6: u32 = 6;
const AD_COPY: u32 = 7;
const ROW: u32 = 1000;

fn ad_props(d: &Ad) -> Vec<(&'static str, String)> {
    let a = &d.a;
    let mut v = vec![(tr!("Name"), a.name.clone()), (tr!("Description"), a.description.clone())];
    v.push((tr!("Status"), match &d.net {
        Some(n) => format!("{}, {}", n.0, n.2),
        None if a.up => tr!("Connected").into(),
        None => tr!("Not connected").into(),
    }));
    v.push((tr!("Link speed"), sysdata::fmt_speed(a.speed)));
    v.push(("IPv4 address", d.v4.iter().map(|x| format!("{}/{}", x.0, x.1)).collect::<Vec<_>>().join("\n")));
    v.push(("IPv6 address", d.v6.iter().map(|x| format!("{}/{}", x.0, x.1)).collect::<Vec<_>>().join("\n")));
    v.push((tr!("Default gateway"), a.gateways.join("\n")));
    v.push((tr!("DNS servers"), a.dns.join("\n")));
    v.push((tr!("Manufacturer"), d.maker.clone()));
    v.push((tr!("Driver version"), d.driver.clone()));
    v.push((tr!("Physical address (MAC)"), a.mac.clone()));
    v.retain(|x| !x.1.is_empty());
    v
}
fn dns_text(v: &[Dns]) -> String {
    if v.is_empty() {
        return tr!("Automatic (DHCP)").into();
    }
    tf!("Manual: {0}", v.iter().map(|d| format!("{}{}", d.addr, if d.doh != 0 { tr!(" (encrypted)") } else { "" })).collect::<Vec<_>>().join(", "))
}
fn draw_ad(p: &mut Pen, d: &Ad, metered: bool) {
    if let Some((_, cat, _)) = &d.net {
        if cat == tr!("Domain network") {
            p.native_row(tr!("Network profile type"), tr!("This PC is on its organization's network"), 1, Ctl::Text(cat.clone()), true, AD_PROFILE);
        } else {
            p.native_row(tr!("Network profile type"), tr!("Public: this PC is hidden from other devices on the network. Private: for a network you trust, where you share files or use apps that talk to other devices."), 1, Ctl::Combo(cat.clone()), true, AD_PROFILE);
        }
    }
    if metered {
        p.native_row(tr!("Metered connection"), tr!("Some apps might work differently to reduce data usage when you're connected to this network"), 1, Ctl::Switch(d.metered), true, AD_METERED);
    }
    let edit = || Ctl::Button(tr!("Edit").into());
    let ip4 = if d.dhcp { tr!("Automatic (DHCP)").to_string() } else { tf!("Manual: {0}", d.fixed.first().cloned().unwrap_or_default()) };
    p.native_row(tr!("IP assignment"), &ip4, 1, edit(), d.index != 0, AD_IP4);
    p.native_row(tr!("DNS server assignment"), &dns_text(&d.dns4), 1, edit(), true, AD_DNS4);
    let ip6 = d.v6.iter().find(|x| x.2).map_or(tr!("Automatic").to_string(), |x| tf!("Manual: {0}", x.0));
    p.native_row("IPv6 assignment", &ip6, 1, edit(), d.index6 != 0, AD_IP6);
    p.native_row(tr!("IPv6 DNS server assignment"), &dns_text(&d.dns6), 1, edit(), true, AD_DNS6);
    p.gap(6);
    for (k, v) in ad_props(d) {
        p.kv(k, &v);
    }
    p.native_row(tr!("Copy these properties"), "", 1, Ctl::Button(tr!("Copy").into()), true, AD_COPY);
    p.gap(6);
}
/// Use a control of `draw_ad`. `run` starts the change.
fn act_ad(id: u32, d: &Ad, hwnd: HWND, x: i32, y: i32, run: &dyn Fn(&str, Box<dyn FnOnce() -> Done + Send>)) {
    let guid = d.a.id.clone();
    match id {
        AD_PROFILE => {
            let Some((_, cat, _)) = &d.net else { return };
            if cat == tr!("Domain network") {
                return;
            }
            let cur = (cat == tr!("Private network")) as usize;
            if let Some(i) = choose(hwnd, x, y, &strs(&[tr!("Public network"), tr!("Private network")]), Some(cur)).filter(|&i| i != cur) {
                run(tr!("Changing the network profile..."), Box::new(move || elev(&["category", &guid, on_off(i == 1)])));
            }
        }
        AD_METERED => {
            let v = !d.metered;
            run(tr!("Changing the metered connection..."), Box::new(move || elev(&["metered", &guid, on_off(v)])));
        }
        AD_IP4 => {
            let first = d.fixed.clone();
            let mut v = if first.len() == 3 { first } else { vec![d.v4.first().map_or(String::new(), |a| a.0.clone()), d.v4.first().map_or("255.255.255.0".into(), |a| mask_text(a.1)), d.a.gateways.iter().find(|g| g.contains('.')).cloned().unwrap_or_default()] };
            let mut manual = !d.dhcp;
            let note = if d.fixed.len() == 3 && d.v4.len() > 1 { tr!("This adapter has more than one address: saving a manual one keeps only that.") } else { tr!("A wrong address cuts this PC off the network, and a remote session with it.") };
            loop {
                let f = vec![Field::choice(tr!("IP settings"), strs(&[tr!("Automatic (DHCP)"), tr!("Manual")]), manual as usize), Field::text(tr!("IP address"), &v[0]), Field::text(tr!("Subnet mask"), &v[1]), Field::text(tr!("Gateway"), &v[2])];
                let Some(r) = dialogs::form(hwnd, tr!("Edit IP settings"), note, f, tr!("Save")) else { return };
                manual = r[0].index() == 1;
                v = r[1..].iter().map(Value::text).collect();
                let idx = d.index.to_string();
                if !manual {
                    if !d.dhcp {
                        run(tr!("Saving the IP settings..."), Box::new(move || elev(&["ip4", &idx, "auto"])));
                    }
                    return;
                }
                match check_v4(&v[0], &v[1], &v[2]) {
                    Ok((ip, n, gw)) => {
                        let gw = gw.map_or(String::new(), |g| g.to_string());
                        return run(tr!("Saving the IP settings..."), Box::new(move || elev(&["ip4", &idx, &ip.to_string(), &n.to_string(), &gw])));
                    }
                    Err(e) => dialogs::error(hwnd, &e),
                }
            }
        }
        AD_IP6 => {
            let cur = d.v6.iter().find(|x| x.2).cloned();
            let mut manual = cur.is_some();
            let was = manual;
            let c = cur.unwrap_or((String::new(), 64, false));
            let mut v = vec![c.0, c.1.to_string(), if was { d.a.gateways.iter().find(|g| g.contains(':')).cloned().unwrap_or_default() } else { String::new() }];
            loop {
                let f = vec![Field::choice("IPv6 settings", strs(&[tr!("Automatic"), tr!("Manual")]), manual as usize), Field::text(tr!("IP address"), &v[0]), Field::text(tr!("Subnet prefix length"), &v[1]), Field::text(tr!("Gateway"), &v[2])];
                let Some(r) = dialogs::form(hwnd, tr!("Edit IPv6 settings"), "", f, tr!("Save")) else { return };
                manual = r[0].index() == 1;
                v = r[1..].iter().map(Value::text).collect();
                let idx = d.index6.to_string();
                if !manual {
                    if was {
                        run(tr!("Saving the IP settings..."), Box::new(move || elev(&["ip6", &idx, "auto"])));
                    }
                    return;
                }
                match check_v6(&v[0], &v[1], &v[2]) {
                    Ok((ip, n, gw)) => {
                        let gw = gw.map_or(String::new(), |g| g.to_string());
                        return run(tr!("Saving the IP settings..."), Box::new(move || elev(&["ip6", &idx, &ip.to_string(), &n.to_string(), &gw])));
                    }
                    Err(e) => dialogs::error(hwnd, &e),
                }
            }
        }
        AD_DNS4 | AD_DNS6 => {
            let v6 = id == AD_DNS6;
            let now = if v6 { &d.dns6 } else { &d.dns4 };
            let mut manual = !now.is_empty();
            let mut s: Vec<Dns> = now.iter().take(2).cloned().collect();
            s.resize(2, Dns::default());
            let more: Vec<Dns> = now.iter().skip(2).cloned().collect();
            let modes = strs(&[tr!("Off"), tr!("On (automatic template)"), tr!("On (manual template)")]);
            loop {
                let mut f = vec![Field::choice(tr!("DNS settings"), strs(&[tr!("Automatic (DHCP)"), tr!("Manual")]), manual as usize)];
                for (n, x) in [tr!("Preferred DNS"), tr!("Alternate DNS")].iter().zip(&s) {
                    f.push(Field::text(n, &x.addr));
                    f.push(Field::choice(tr!("DNS over HTTPS"), modes.clone(), x.doh as usize));
                    f.push(Field::text(tr!("DNS over HTTPS template"), &x.template));
                }
                f.push(Field::check(tr!("Fall back to plaintext when the encrypted query fails"), s.iter().any(|x| x.fallback)));
                let Some(r) = dialogs::form(hwnd, if v6 { tr!("Edit IPv6 DNS settings") } else { tr!("Edit DNS settings") }, "", f, tr!("Save")) else { return };
                manual = r[0].index() == 1;
                for (i, x) in s.iter_mut().enumerate() {
                    *x = Dns { addr: r[1 + i * 3].text().trim().into(), doh: r[2 + i * 3].index() as u8, template: r[3 + i * 3].text().trim().into(), fallback: r[7].bool() };
                }
                let mut all: Vec<Dns> = s.iter().filter(|x| !x.addr.is_empty()).cloned().collect();
                let mut err = None;
                if !manual {
                    all.clear();
                    if now.is_empty() {
                        return;
                    }
                } else if all.is_empty() {
                    err = Some(tr!("Enter at least one DNS server.").to_string());
                } else {
                    all.extend(more.iter().cloned());
                    err = all.iter().find_map(|x| check_dns(x, v6).err());
                    if err.is_none() {
                        err = all.iter().find(|x| x.doh == 1 && !doh_known(&x.addr)).map(|x| tf!("Windows knows no DNS over HTTPS template for {0}: choose the manual template and enter it.", x.addr));
                    }
                }
                if let Some(e) = err {
                    dialogs::error(hwnd, &e);
                    continue;
                }
                return run(tr!("Saving the DNS settings..."), Box::new(move || {
                    let mut a: Vec<String> = vec!["dns".into(), guid, on_off(v6).into()];
                    for x in all {
                        a.extend([x.addr, x.doh.to_string(), on_off(x.fallback).into(), x.template]);
                    }
                    elev(&a.iter().map(String::as_str).collect::<Vec<_>>())
                }));
            }
        }
        AD_COPY => set_clipboard_text(hwnd, &ad_props(d).iter().map(|(k, v)| format!("{k}:\t{}", v.replace('\n', ", "))).collect::<Vec<_>>().join("\r\n")),
        _ => {}
    }
}

/// Ethernet and mobile broadband: each adapter with its settings.
struct Adapters {
    c: Ctx<Vec<Ad>>,
    /// Adapter the user opened ("" = all closed); the first one when None.
    open: Option<String>,
    kind: &'static str,
}
impl Adapters {
    fn is_open(&self, i: usize, d: &Ad) -> bool {
        self.open.as_ref().map_or(i == 0, |o| *o == d.a.id)
    }
}
impl Native for Adapters {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let v = g.as_deref().unwrap_or(&[]);
        if v.is_empty() {
            p.para(&tf!("No {0} adapter is turned on in this PC.", self.kind.to_lowercase().replace("ethernet", "Ethernet")), p.t.dim);
        }
        for (i, d) in v.iter().enumerate() {
            let st = match &d.net {
                Some(n) => format!("{}  \u{2022}  {}", n.0, n.2),
                None if d.a.up => tr!("Connected").into(),
                None => tr!("Not connected").into(),
            };
            p.nav_row(&d.a.name, &format!("{}  \u{2022}  {st}", d.a.description), 0, Hot::Native(ROW + i as u32, false));
            if self.is_open(i, d) {
                draw_ad(p, d, true);
            }
        }
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Advanced network settings"), tr!("View all network adapters, network reset"), 0, go("Network/ManageAdapterOptions"));
        p.nav_row(tr!("Data usage"), "", 0, go("Network/DataUsage"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let v = self.c.data.get().clone().unwrap_or_default();
        if id >= ROW {
            if let Some(d) = v.get((id - ROW) as usize) {
                self.open = Some(if self.is_open((id - ROW) as usize, d) { String::new() } else { d.a.id.clone() });
            }
            return;
        }
        if let Some((_, d)) = v.iter().enumerate().find(|(i, d)| self.is_open(*i, d)) {
            act_ad(id, d, hwnd, x, y, &|w, f| self.c.run(w, f));
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ Wi-Fi
struct Wlan(HANDLE, GUID);
impl Wlan {
    fn open() -> Option<Wlan> {
        unsafe {
            let (mut neg, mut h) = (0u32, 0 as HANDLE);
            if WlanOpenHandle(2, std::ptr::null_mut(), &mut neg, &mut h) != 0 {
                return None;
            }
            let mut w = Wlan(h, GUID::default());
            let mut list: *mut u8 = std::ptr::null_mut();
            if WlanEnumInterfaces(h, std::ptr::null_mut(), &mut list) != 0 || list.is_null() {
                return None;
            }
            let n = r32(list, 0);
            if n > 0 {
                w.1 = (list.add(8) as *const GUID).read_unaligned();
            }
            WlanFreeMemory(list);
            (n > 0).then_some(w)
        }
    }
    /// (XML, flags) of a saved network.
    fn xml(&self, name: &str, key: bool) -> Result<(String, u32), u32> {
        unsafe {
            let mut x: *mut u16 = std::ptr::null_mut();
            let mut flags = if key { 4u32 } else { 0 };
            let e = WlanGetProfile(self.0, &self.1, wz(name).as_ptr(), std::ptr::null_mut(), &mut x, &mut flags, std::ptr::null_mut());
            if e != 0 || x.is_null() {
                return Err(e.max(1));
            }
            let s = from_ptr(x);
            WlanFreeMemory(x as *mut u8);
            Ok((s, flags))
        }
    }
    fn set_xml(&self, xml: &str, flags: u32) -> u32 {
        let mut reason = 0u32;
        unsafe { WlanSetProfile(self.0, &self.1, flags & 3, wz(xml).as_ptr(), std::ptr::null(), 1, std::ptr::null_mut(), &mut reason) }
    }
    fn connect(&self, profile: &str) -> u32 {
        let n = wz(profile);
        let c = ConnParams { mode: 0, profile: n.as_ptr(), ssid: std::ptr::null(), bssids: std::ptr::null(), bss_type: 1, flags: 0 };
        unsafe { WlanConnect(self.0, &self.1, &c, std::ptr::null_mut()) }
    }
    fn query(&self, op: u32, f: impl FnOnce(*const u8, usize)) -> bool {
        unsafe {
            let (mut n, mut t, mut d) = (0u32, 0u32, std::ptr::null_mut::<u8>());
            if WlanQueryInterface(self.0, &self.1, op, std::ptr::null_mut(), &mut n, &mut d, &mut t) != 0 || d.is_null() {
                return false;
            }
            f(d, n as usize);
            WlanFreeMemory(d);
            true
        }
    }
    fn current(&self) -> Option<Link> {
        let mut l = None;
        self.query(7 /*current_connection*/, |d, n| unsafe {
            if n >= 604 && r32(d, 0) == 1 {
                l = Some(Link { profile: rstr(d, 8, 256), phy: r32(d, 568), signal: r32(d, 576), rx: r32(d, 580), tx: r32(d, 584), auth: r32(d, 596), cipher: r32(d, 600), ssid: String::from_utf8_lossy(std::slice::from_raw_parts(d.add(524), (r32(d, 520) as usize).min(32))).to_string(), bssid: std::array::from_fn(|i| *d.add(560 + i)), ..Default::default() });
            }
        });
        l
    }
    /// Frequency (kHz) and strength (dBm) of an access point. Needs the location permission.
    fn access_point(&self, bssid: &[u8; 6]) -> Option<(u32, i32)> {
        unsafe {
            let mut list: *mut u8 = std::ptr::null_mut();
            if WlanGetNetworkBssList(self.0, &self.1, std::ptr::null(), 1, 0, std::ptr::null_mut(), &mut list) != 0 || list.is_null() {
                return None;
            }
            // WLAN_BSS_LIST: size, count, then entries of 360 bytes
            let r = (0..(r32(list, 4) as usize).min(1000)).map(|i| list.add(8 + i * 360)).find(|e| (0..6).all(|k| *e.add(40 + k) == bssid[k])).map(|e| (r32(e, 92), r32(e, 56) as i32));
            WlanFreeMemory(list);
            r
        }
    }
}
impl Drop for Wlan {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, std::ptr::null_mut()) };
    }
}
#[derive(Clone, Default)]
struct Link {
    profile: String,
    phy: u32,
    signal: u32,
    rx: u32,
    tx: u32,
    auth: u32,
    cipher: u32,
    ssid: String,
    bssid: [u8; 6],
    /// kHz, 0 when Windows doesn't say
    freq: u32,
    dbm: i32,
    channel: u32,
}
fn cipher_name(c: u32) -> &'static str {
    match c {
        0 => tr!("None"),
        1 | 5 | 0x101 => "WEP",
        2 => "TKIP",
        4 => tr!("AES (CCMP)"),
        8 => "GCMP-128",
        9 => "GCMP-256",
        10 => "CCMP-256",
        _ => "",
    }
}
/// Band and channel of a frequency in kHz.
fn band(khz: u32) -> Option<(&'static str, u32)> {
    let mhz = khz / 1000;
    Some(match mhz {
        2484 => ("2.4 GHz", 14),
        2407..=2483 => ("2.4 GHz", (mhz - 2407) / 5),
        5000..=5924 => ("5 GHz", (mhz - 5000) / 5),
        5935 => ("6 GHz", 2),
        5925..=7125 => ("6 GHz", mhz.saturating_sub(5950) / 5),
        _ => return None,
    })
}
#[derive(Clone, Default)]
struct Net {
    ssid: String,
    signal: u32,
    auth: u32,
    cipher: u32,
    connected: bool,
    profile: Option<String>,
}
#[derive(Clone, Default)]
struct Wifi {
    present: bool,
    on: bool,
    hw_off: bool,
    link: Option<Link>,
    nets: Vec<Net>,
    error: u32,
    random: bool,
}
fn auth_name(a: u32) -> &'static str {
    match a {
        1 => tr!("Open"),
        2 => "WEP",
        3 => "WPA-Enterprise",
        4 => "WPA-Personal",
        6 => "WPA2-Enterprise",
        7 => "WPA2-Personal",
        8 | 11 => "WPA3-Enterprise",
        9 => "WPA3-Personal",
        10 => tr!("Enhanced Open"),
        _ => tr!("Secured"),
    }
}
fn random_key(g: &GUID) -> String {
    format!("SOFTWARE\\Microsoft\\WlanSvc\\Interfaces\\{}", guid_text(g))
}
fn wifi_read() -> Wifi {
    let mut w = Wifi::default();
    let Some(c) = Wlan::open() else { return w };
    w.present = true;
    w.on = true;
    // WLAN_RADIO_STATE: count, then { phy, software, hardware } (1 on, 2 off)
    c.query(4, |d, n| unsafe {
        let k = (r32(d, 0) as usize).min(n.saturating_sub(4) / 12);
        if k > 0 {
            w.on = (0..k).any(|i| r32(d, 4 + i * 12 + 4) == 1);
            w.hw_off = !(0..k).any(|i| r32(d, 4 + i * 12 + 8) == 1);
        }
    });
    w.random = reg_get_binary(HKEY_LOCAL_MACHINE, &random_key(&c.1), "RandomMacState").is_some_and(|b| b.first() == Some(&1));
    if !w.on || w.hw_off {
        return w;
    }
    w.link = c.current();
    if let Some(l) = &mut w.link {
        if let Some((f, dbm)) = c.access_point(&l.bssid) {
            (l.freq, l.dbm) = (f, dbm);
        }
        c.query(8 /*channel_number*/, |d, n| if n >= 4 { l.channel = unsafe { r32(d, 0) } });
    }
    unsafe {
        let mut list: *mut u8 = std::ptr::null_mut();
        w.error = WlanGetAvailableNetworkList(c.0, &c.1, 0, std::ptr::null_mut(), &mut list);
        if w.error != 0 || list.is_null() {
            return w;
        }
        for i in 0..(r32(list, 0) as usize).min(512) {
            let r = list.add(8 + i * 628);
            let len = (r32(r, 512) as usize).min(32);
            let ssid = String::from_utf8_lossy(std::slice::from_raw_parts(r.add(516), len)).to_string();
            if ssid.is_empty() {
                continue;
            }
            let (flags, prof) = (r32(r, 620), rstr(r, 0, 256));
            let n = Net { ssid, signal: r32(r, 604).min(100), auth: r32(r, 612), cipher: r32(r, 616), connected: flags & 1 != 0, profile: (flags & 2 != 0 && !prof.is_empty()).then_some(prof) };
            // one entry per name: the connected one, then the saved one, with the best signal
            match w.nets.iter_mut().find(|o| o.ssid == n.ssid) {
                Some(o) => {
                    let s = o.signal.max(n.signal);
                    if (n.connected, n.profile.is_some()) > (o.connected, o.profile.is_some()) {
                        *o = n;
                    }
                    o.signal = s;
                }
                None => w.nets.push(n),
            }
        }
        WlanFreeMemory(list);
    }
    w.nets.sort_by_key(|n| (!n.connected, 100 - n.signal));
    w
}

/// Profile XML of a new network: open, enhanced open, or with a password.
fn wifi_xml(ssid: &str, auth: u32, cipher: u32, key: &str, auto: bool, hidden: bool) -> Result<String, String> {
    if ssid.is_empty() || ssid.len() > 32 {
        return Err(tr!("A network name has 1 to 32 characters.").into());
    }
    let raw = key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit());
    let (a, e) = match auth {
        1 => ("open", "none"),
        10 => ("OWE", "AES"),
        4 => ("WPAPSK", if cipher == 2 { "TKIP" } else { "AES" }),
        7 => ("WPA2PSK", if cipher == 2 { "TKIP" } else { "AES" }),
        9 => ("WPA3SAE", "AES"),
        _ => return Err(tr!("This network needs an organization's sign-in (802.1X), which isn't a password.").into()),
    };
    let secret = if matches!(auth, 1 | 10) {
        String::new()
    } else {
        if !raw && !(8..=63).contains(&key.len()) {
            return Err(tr!("The password must have 8 to 63 characters.").into());
        }
        format!("<sharedKey><keyType>{}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", if raw { "networkKey" } else { "passPhrase" }, esc(key))
    };
    let hex: String = ssid.bytes().map(|b| format!("{b:02X}")).collect();
    Ok(format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{n}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{n}</name></SSID>{h}</SSIDConfig><connectionType>ESS</connectionType><connectionMode>{m}</connectionMode><MSM><security><authEncryption><authentication>{a}</authentication><encryption>{e}</encryption><useOneX>false</useOneX></authEncryption>{secret}</security></MSM></WLANProfile>",
        n = esc(ssid), h = if hidden { "<nonBroadcast>true</nonBroadcast>" } else { "" }, m = if auto { "auto" } else { "manual" }))
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}
fn unesc(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}
/// Start and end of the text of the first `<tag>`.
fn tag_at(xml: &str, tag: &str) -> Option<(usize, usize)> {
    let a = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    Some((a, a + xml[a..].find(&format!("</{tag}>"))?))
}
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    tag_at(xml, name).map(|(a, b)| xml[a..b].trim())
}
fn with_tag(xml: &str, name: &str, v: &str) -> Option<String> {
    let (a, b) = tag_at(xml, name)?;
    Some(format!("{}{v}{}", &xml[..a], &xml[b..]))
}
/// The profile with one thing changed.
fn xml_change(xml: &str, what: &str, v: &str) -> Option<String> {
    match what {
        "auto" => {
            let m = if v == "1" { "auto" } else { "manual" };
            with_tag(xml, "connectionMode", m).or_else(|| {
                let at = xml.find("</connectionType>")? + "</connectionType>".len();
                Some(format!("{}<connectionMode>{m}</connectionMode>{}", &xml[..at], &xml[at..]))
            })
        }
        // 0 off, 1 on, 2 changes every day
        "random" => {
            let el = format!("<MacRandomization xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v3\"><enableRandomization>{}</enableRandomization><randomizeEveryday>{}</randomizeEveryday></MacRandomization>", v != "0", v == "2");
            let (a, b) = match (xml.find("<MacRandomization"), xml.find("</MacRandomization>")) {
                (Some(a), Some(b)) if a < b => (a, b + "</MacRandomization>".len()),
                _ => {
                    let e = xml.rfind("</WLANProfile>")?;
                    (e, e)
                }
            };
            Some(format!("{}{el}{}", &xml[..a], &xml[b..]))
        }
        _ => None,
    }
}
/// Change or remove a saved network: Win32 error (0 = done).
fn profile_change(name: &str, what: &str, v: &str) -> u32 {
    let Some(c) = Wlan::open() else { return 2 };
    match what {
        "delete" => unsafe { WlanDeleteProfile(c.0, &c.1, wz(name).as_ptr(), std::ptr::null_mut()) },
        "cost" => {
            // WCM_CONNECTION_COST_DATA { unrestricted 1 or fixed 2, set by the user 2 }
            let d: Vec<u8> = [if v == "1" { 2u32 } else { 1 }, 2].iter().flat_map(|x| x.to_le_bytes()).collect();
            unsafe { WcmSetProperty(&c.1, wz(name).as_ptr(), 4 /*connection_cost*/, std::ptr::null_mut(), 8, d.as_ptr()) }
        }
        _ => match c.xml(name, false) {
            Ok((x, flags)) => xml_change(&x, what, v).map_or(87, |x| c.set_xml(&x, flags)),
            Err(e) => e,
        },
    }
}
/// The same, with administrator rights when it needs them.
fn profile_set(name: &str, what: &str, v: &str) -> Done {
    match profile_change(name, what, v) {
        0 => Ok(()),
        5 => elev(&["profile", name, what, v]),
        e => Err(error_text(e)),
    }
}

#[derive(Clone, Default)]
struct Profile {
    name: String,
    ssid: String,
    auto: bool,
    random: usize,
    auth: String,
    hidden: bool,
    policy: bool,
    metered: bool,
    connected: bool,
    /// Organization's sign-in: EAP type (25 PEAP, 13 TLS), 0 for another one.
    onex: Option<u32>,
}
/// The name of the network of a profile, which can have another one.
fn profile_ssid(x: &str) -> String {
    let part = tag(x, "SSID").unwrap_or("");
    let hex = tag(part, "hex").unwrap_or("");
    let bytes: Vec<u8> = hex.as_bytes().chunks_exact(2).filter_map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
    if bytes.is_empty() { tag(part, "name").map(unesc).unwrap_or_default() } else { String::from_utf8_lossy(&bytes).to_string() }
}
fn wifi_profiles() -> Option<Vec<Profile>> {
    let c = Wlan::open()?;
    let on = c.current().map(|l| l.profile).unwrap_or_default();
    let mut out = vec![];
    unsafe {
        let mut list: *mut u8 = std::ptr::null_mut();
        if WlanGetProfileList(c.0, &c.1, std::ptr::null_mut(), &mut list) != 0 || list.is_null() {
            return Some(out);
        }
        for i in 0..(r32(list, 0) as usize).min(1000) {
            let r = list.add(8 + i * 516);
            let name = rstr(r, 0, 256);
            let mut p = Profile { connected: name == on, policy: r32(r, 512) & 1 != 0, ..Default::default() };
            if let Ok((x, _)) = c.xml(&name, false) {
                p.auto = tag(&x, "connectionMode") != Some("manual");
                p.ssid = profile_ssid(&x);
                p.hidden = tag(&x, "nonBroadcast") == Some("true");
                p.random = match (tag(&x, "enableRandomization"), tag(&x, "randomizeEveryday")) {
                    (Some("true"), Some("true")) => 2,
                    (Some("true"), _) => 1,
                    _ => 0,
                };
                p.auth = tag(&x, "authentication").unwrap_or("").to_string();
                p.onex = (tag(&x, "useOneX") == Some("true")).then(|| tag(&x, "Type").and_then(|t| t.parse().ok()).unwrap_or(0));
            }
            let (mut n, mut d) = (0u32, std::ptr::null_mut::<u8>());
            if WcmQueryProperty(&c.1, wz(&name).as_ptr(), 4, std::ptr::null_mut(), &mut n, &mut d) == 0 && !d.is_null() {
                p.metered = n >= 8 && r32(d, 0) & 6 != 0;
                WcmFreeMemory(d);
            }
            p.name = name;
            out.push(p);
        }
        WlanFreeMemory(list);
    }
    Some(out)
}

const W_RADIO: u32 = 50;
const W_RANDOM: u32 = 51;
const W_SCAN: u32 = 52;
const W_DISCONNECT: u32 = 53;
const W_LOCATION: u32 = 54;
const W_SHARE: u32 = 55;

struct WifiPage {
    c: Ctx<(Wifi, Vec<Ad>)>,
}
impl Native for WifiPage {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some((w, ads)) = g.as_ref() else { return };
        if !w.present {
            return p.para(tr!("This PC has no Wi-Fi adapter that is turned on."), p.t.dim);
        }
        p.native_row("Wi-Fi", if w.hw_off { tr!("Turned off by a switch or key of this PC") } else { "" }, 0, Ctl::Switch(w.on && !w.hw_off), !w.hw_off, W_RADIO);
        if let Some(l) = &w.link {
            p.section(&tf!("{0} properties", l.profile));
            let phy = match l.phy {
                4 => tr!("Wi-Fi (802.11a)"),
                5 => tr!("Wi-Fi (802.11b)"),
                6 => tr!("Wi-Fi (802.11g)"),
                7 => "Wi-Fi 4 (802.11n)",
                8 => "Wi-Fi 5 (802.11ac)",
                10 => "Wi-Fi 6 (802.11ax)",
                11 => "Wi-Fi 7 (802.11be)",
                _ => "Wi-Fi",
            };
            p.native_row(&l.profile, &tf!("Connected  •  {0}  •  {1}  •  signal {2}%  •  {3}/{4} Mbps (receive/transmit)", auth_name(l.auth), phy, l.signal, l.rx / 1000, l.tx / 1000), 0, Ctl::Button(tr!("Disconnect").into()), !self.c.busy(), W_DISCONNECT);
            p.nav_row(tr!("Network properties"), tr!("Connect automatically, metered connection, random hardware address, password"), 1, go("Network/WifiProfileProperties"));
            if wifi_personal(l.auth) || l.auth == 1 {
                p.native_row(tr!("Share this network"), tr!("Its password and a QR code for phones"), 1, Ctl::Button(tr!("Show").into()), !self.c.busy(), W_SHARE);
            }
            p.kv(tr!("Network (SSID)"), &l.ssid);
            p.kv(tr!("Protocol"), phy);
            p.kv(tr!("Security type"), auth_name(l.auth));
            p.kv(tr!("Encryption"), cipher_name(l.cipher));
            match band(l.freq) {
                Some((b, ch)) => p.kv(tr!("Network band (channel)"), &format!("{b} ({ch})")),
                None if l.channel != 0 => p.kv(tr!("Channel"), &l.channel.to_string()),
                None => {}
            }
            p.kv(tr!("Signal"), &if l.dbm != 0 { format!("{}% ({} dBm)", l.signal, l.dbm) } else { format!("{}%", l.signal) });
            p.kv(tr!("Access point (BSSID)"), &l.bssid.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-"));
            p.kv(tr!("Link speed (receive/transmit)"), &format!("{}/{} Mbps", l.rx / 1000, l.tx / 1000));
            if let Some(d) = ads.first() {
                draw_ad(p, d, false);
            }
        }
        if w.on && !w.hw_off {
            p.section(tr!("Available networks"));
            if w.error == 5 {
                p.native_row(tr!("Windows doesn't allow this app to see the networks"), tr!("Turn on location services and let desktop apps use your location"), 0, Ctl::Button(tr!("Location").into()), true, W_LOCATION);
            }
            p.native_row(tr!("Look for networks"), "", 0, Ctl::Button(tr!("Search").into()), !self.c.busy(), W_SCAN);
            for (i, n) in w.nets.iter().enumerate().filter(|(_, n)| !n.connected) {
                let d = format!("{}  \u{2022}  signal {}%{}", auth_name(n.auth), n.signal, if n.profile.is_some() { "  \u{2022}  saved" } else { "" });
                p.native_row(&n.ssid, &d, 1, Ctl::Button(tr!("Connect").into()), !self.c.busy(), ROW + i as u32);
            }
        }
        p.section(tr!("More settings"));
        p.nav_row(tr!("Manage known networks"), tr!("Add, remove and edit networks"), 0, go("Network/WifiProfiles"));
        p.native_row(tr!("Random hardware addresses"), tr!("Help protect your privacy by making it harder for people to track your device's location when you connect to new Wi-Fi networks"), 0, Ctl::Switch(w.random), true, W_RANDOM);
        p.nav_row(tr!("Advanced network settings"), "", 0, go("Network/ManageAdapterOptions"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some((w, ads)) = self.c.data.get().clone() else { return };
        match id {
            W_RADIO => {
                let on = !w.on;
                self.c.run(if on { tr!("Turning Wi-Fi on...") } else { tr!("Turning Wi-Fi off...") }, move || {
                    let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
                    let st = [0u32, if on { 1 } else { 2 }, 0];
                    let e = unsafe { WlanSetInterface(c.0, &c.1, 4, 12, st.as_ptr() as *const c_void, std::ptr::null_mut()) };
                    std::thread::sleep(std::time::Duration::from_millis(if on { 3000 } else { 500 }));
                    code(e)
                });
            }
            W_RANDOM => {
                let v = !w.random;
                self.c.run(tr!("Changing random hardware addresses..."), move || elev(&["randommac", on_off(v)]));
            }
            W_SCAN => self.c.run(tr!("Looking for networks..."), || {
                let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
                let e = unsafe { WlanScan(c.0, &c.1, std::ptr::null(), std::ptr::null(), std::ptr::null_mut()) };
                std::thread::sleep(std::time::Duration::from_secs(4));
                code(e)
            }),
            W_DISCONNECT => self.c.run(tr!("Disconnecting..."), || {
                let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
                let e = unsafe { WlanDisconnect(c.0, &c.1, std::ptr::null_mut()) };
                std::thread::sleep(std::time::Duration::from_secs(1));
                code(e)
            }),
            W_SHARE => {
                let Some(l) = w.link else { return };
                if l.auth == 1 {
                    return share::show(hwnd, &l.ssid, None, false);
                }
                self.c.run("", move || wifi_share(&l.profile));
            }
            W_LOCATION => {
                crate::cpanel::open_uri("ms-settings:privacy-location");
            }
            _ if id >= ROW => {
                let Some(n) = w.nets.get((id - ROW) as usize).cloned() else { return };
                if let Some(pr) = n.profile {
                    return self.c.run(&tf!("Connecting to {0}...", n.ssid), move || wifi_connect(&pr));
                }
                if eap::is_enterprise(n.auth) {
                    let Some(e) = eap::ask(hwnd, &n.ssid, n.auth == 8) else { return };
                    let xml = match eap::wifi_xml(&n.ssid, n.auth, n.cipher, &e, true, false) {
                        Ok(x) => x,
                        Err(e) => return dialogs::error(hwnd, &e),
                    };
                    return self.c.run(&tf!("Connecting to {0}...", n.ssid), move || {
                        let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
                        code(c.set_xml(&xml, 0))?;
                        let r = eap::save_sign_in(&c, &n.ssid, &e).and_then(|_| wifi_connect(&n.ssid));
                        r.map_err(|e| {
                            profile_change(&n.ssid, "delete", "");
                            tf!("{0} Check the sign-in info, and the name and authority of the server.", e)
                        })
                    });
                }
                let mut auto = true;
                let xml = loop {
                    let secured = !matches!(n.auth, 1 | 10);
                    if secured {
                        if let Err(e) = wifi_xml(&n.ssid, n.auth, n.cipher, "12345678", true, false) {
                            return dialogs::error(hwnd, &e);
                        }
                    }
                    let mut f = vec![Field::check(tr!("Connect automatically"), auto)];
                    if secured {
                        f.push(Field::password(tr!("Network security key"), ""));
                    }
                    // WPS never works with WPA3 alone
                    let wps = matches!(n.auth, 4 | 7);
                    if wps {
                        f.push(Field::check(tr!("Use the WPS button of the router instead of the key"), false));
                    }
                    let intro = if n.auth == 1 { tr!("This network has no password: other people might see what you send over it.") } else { "" };
                    let Some(r) = dialogs::form(hwnd, &n.ssid, intro, f, tr!("Connect")) else { return };
                    auto = r[0].bool();
                    if wps && r[2].bool() {
                        return self.c.run(tr!("Press the WPS button of the router now. Waiting for it, 2 minutes at most..."), move || mta(move || wps::connect(&n.ssid)).unwrap_or(Err(tr!("Something went wrong.").into())));
                    }
                    match wifi_xml(&n.ssid, n.auth, n.cipher, &r.get(1).map(Value::text).unwrap_or_default(), auto, false) {
                        Ok(x) => break x,
                        Err(e) => dialogs::error(hwnd, &e),
                    }
                };
                self.c.run(&tf!("Connecting to {0}...", n.ssid), move || {
                    let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
                    code(c.set_xml(&xml, 0))?;
                    let r = wifi_connect(&n.ssid);
                    if r.is_err() {
                        // don't keep a network with a wrong password
                        profile_change(&n.ssid, "delete", "");
                    }
                    r
                });
            }
            _ => {
                if let Some(d) = ads.first() {
                    act_ad(id, d, hwnd, x, y, &|w, f| self.c.run(w, f));
                }
            }
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
/// Connect with a saved network and wait until it is.
fn wifi_connect(profile: &str) -> Done {
    let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
    code(c.connect(profile))?;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if c.current().is_some_and(|l| l.profile == profile) {
            return Ok(());
        }
    }
    Err(tr!("Can't connect to this network. Check the password and that the network is in range.").into())
}
fn wifi_personal(auth: u32) -> bool {
    matches!(auth, 4 | 7 | 9)
}
/// Windows only gives the password to an administrator, so that run shows it (and its own errors).
fn wifi_share(profile: &str) -> Done {
    run_elevated("network", &["wifikey", profile]);
    Ok(())
}

const P_ADD: u32 = 100;
const P_AUTO: u32 = 101;
const P_METERED: u32 = 102;
const P_RANDOM: u32 = 103;
const P_VIEW: u32 = 104;
const P_KEY: u32 = 105;
const P_FORGET: u32 = 106;
const P_SORT: u32 = 107;
const P_CONNECT: u32 = 108;
const P_SHARE: u32 = 109;
const P_EAP: u32 = 110;

/// Known networks, or only the connected one.
struct Profiles {
    c: Ctx<Option<Vec<Profile>>>,
    one: bool,
    open: Option<String>,
    by_name: bool,
}
impl Profiles {
    fn is_open(&self, q: &Profile) -> bool {
        if self.one { q.connected } else { self.open.as_ref() == Some(&q.name) }
    }
}
impl Native for Profiles {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(Some(v)) = g.as_ref() else {
            return p.para(tr!("This PC has no Wi-Fi adapter that is turned on."), p.t.dim);
        };
        if !self.one {
            p.native_row(tr!("Add a new network"), "", 0, Ctl::Button(tr!("Add network").into()), true, P_ADD);
            p.native_row(tr!("Sort by"), "", 0, Ctl::Combo(if self.by_name { tr!("Name") } else { tr!("Preference") }.into()), true, P_SORT);
        } else if !v.iter().any(|q| q.connected) {
            p.para(tr!("This PC isn't connected to a Wi-Fi network."), p.t.dim);
        }
        let mut order: Vec<usize> = (0..v.len()).collect();
        if self.by_name {
            order.sort_by_key(|&i| v[i].name.to_lowercase());
        }
        for i in order {
            let q = &v[i];
            if self.one && !q.connected {
                continue;
            }
            let d = format!("{}{}{}{}", if q.connected { "Connected  \u{2022}  " } else { "" }, q.auth, if q.hidden { "  \u{2022}  hidden" } else { "" }, if q.policy { tr!("  •  set by your organization") } else { "" });
            p.nav_row(&q.name, &d, 0, Hot::Native(ROW + i as u32, false));
            if !self.is_open(q) {
                continue;
            }
            let on = !q.policy;
            if !q.connected {
                p.native_row(tr!("Connect to this network"), "", 1, Ctl::Button(tr!("Connect").into()), !self.c.busy(), P_CONNECT);
            }
            p.native_row(tr!("Connect automatically when in range"), "", 1, Ctl::Switch(q.auto), on, P_AUTO);
            p.native_row(tr!("Metered connection"), tr!("Some apps might work differently to reduce data usage when you're connected to this network"), 1, Ctl::Switch(q.metered), true, P_METERED);
            p.native_row(tr!("Random hardware addresses"), tr!("Help protect your privacy by making it harder for people to track your device's location. The setting takes effect the next time you connect to this network."), 1, Ctl::Combo(RANDOM[q.random].into()), on, P_RANDOM);
            let personal = q.auth.contains("PSK") || q.auth.contains("SAE");
            if personal {
                p.native_row(tr!("Password and QR code"), tr!("See the security key, or share the network with a phone"), 1, Ctl::Button(tr!("View").into()), true, P_VIEW);
                p.native_row(tr!("Change the security key"), tr!("For when the network's password changed"), 1, Ctl::Button(tr!("Edit").into()), on, P_KEY);
            }
            if q.auth == "open" && q.onex.is_none() {
                p.native_row(tr!("QR code"), tr!("Share the network with a phone"), 1, Ctl::Button(tr!("Show").into()), true, P_SHARE);
            }
            if matches!(q.onex, Some(13 | 25)) {
                p.native_row(tr!("Sign-in info"), if q.onex == Some(13) { tr!("Certificate (EAP-TLS)") } else { tr!("User name and password (PEAP)") }, 1, Ctl::Button(tr!("Change").into()), true, P_EAP);
            }
            p.native_row(tr!("Forget this network"), "", 1, Ctl::Button(tr!("Forget").into()), on, P_FORGET);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(Some(v)) = self.c.data.get().clone() else { return };
        match id {
            P_ADD => {
                let kinds = [(tr!("WPA2-Personal AES"), 7u32), ("WPA3-Personal", 9), (tr!("Enhanced Open"), 10), (tr!("Open"), 1), (tr!("WPA2-Enterprise AES"), 6), ("WPA3-Enterprise", 11), ("WPA3-Enterprise 192-bit", 8)];
                let (mut ssid, mut k, mut auto, mut hidden) = (String::new(), 0usize, true, false);
                let mut sign = None;
                let xml = loop {
                    let f = vec![Field::text(tr!("Network name"), &ssid), Field::choice(tr!("Security type"), kinds.iter().map(|k| k.0.to_string()).collect(), k), Field::password(tr!("Security key (not for Enterprise)"), ""), Field::check(tr!("Connect automatically"), auto), Field::check(tr!("Connect even if this network is not broadcasting"), hidden)];
                    let Some(r) = dialogs::form(hwnd, tr!("Add a new network"), "", f, tr!("Save")) else { return };
                    (ssid, k, auto, hidden) = (r[0].text(), r[1].index().min(kinds.len() - 1), r[3].bool(), r[4].bool());
                    if v.iter().any(|q| q.name == ssid) {
                        dialogs::error(hwnd, tr!("This network is already in the list."));
                        continue;
                    }
                    if eap::is_enterprise(kinds[k].1) {
                        // a wrong name is said before the longer questions
                        if let Err(e) = wifi_xml(&ssid, 1, 0, "", auto, hidden) {
                            dialogs::error(hwnd, &e);
                            continue;
                        }
                        let Some(e) = eap::ask(hwnd, &ssid, kinds[k].1 == 8) else { continue };
                        match eap::wifi_xml(&ssid, kinds[k].1, 4, &e, auto, hidden) {
                            Ok(x) => {
                                sign = Some(e);
                                break x;
                            }
                            Err(e) => dialogs::error(hwnd, &e),
                        }
                        continue;
                    }
                    match wifi_xml(&ssid, kinds[k].1, 4, &r[2].text(), auto, hidden) {
                        Ok(x) => break x,
                        Err(e) => dialogs::error(hwnd, &e),
                    }
                };
                self.c.run(tr!("Saving the network..."), move || {
                    let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
                    code(c.set_xml(&xml, 0))?;
                    match sign {
                        Some(e) => eap::save_sign_in(&c, &ssid, &e).inspect_err(|_| {
                            profile_change(&ssid, "delete", "");
                        }),
                        None => Ok(()),
                    }
                });
            }
            P_SORT => {
                if let Some(i) = choose(hwnd, x, y, &strs(&[tr!("Preference"), tr!("Name")]), Some(self.by_name as usize)) {
                    self.by_name = i == 1;
                }
            }
            _ if id >= ROW => {
                if let Some(q) = v.get((id - ROW) as usize) {
                    self.open = if self.is_open(q) { None } else { Some(q.name.clone()) };
                }
            }
            _ => {
                let Some(q) = v.iter().find(|q| self.is_open(q)).cloned() else { return };
                let name = q.name.clone();
                match id {
                    P_CONNECT => self.c.run(&tf!("Connecting to {0}...", name), move || wifi_connect(&name)),
                    P_AUTO => self.c.run(tr!("Saving..."), move || profile_set(&name, "auto", on_off(!q.auto))),
                    P_METERED => self.c.run(tr!("Saving..."), move || profile_set(&name, "cost", on_off(!q.metered))),
                    P_RANDOM => {
                        if let Some(i) = choose(hwnd, x, y, &strs(&RANDOM), Some(q.random)) {
                            self.c.run(tr!("Saving..."), move || profile_set(&name, "random", &i.to_string()));
                        }
                    }
                    P_VIEW => self.c.run("", move || wifi_share(&name)),
                    P_SHARE => share::show(hwnd, &q.ssid, None, q.hidden),
                    P_EAP => {
                        if let Some(e) = eap::ask_sign_in(hwnd, &name, q.onex == Some(13)) {
                            self.c.run(tr!("Saving..."), move || eap::save_sign_in(&Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?, &name, &e));
                        }
                    }
                    P_KEY => {
                        let Some(r) = dialogs::form(hwnd, &name, "", vec![Field::password(tr!("New security key"), "")], tr!("Save")) else { return };
                        let key = r[0].text();
                        let raw = key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit());
                        if !raw && !(8..=63).contains(&key.len()) {
                            return dialogs::error(hwnd, tr!("The password must have 8 to 63 characters."));
                        }
                        self.c.run(tr!("Saving..."), move || {
                            let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
                            let (x, flags) = c.xml(&name, false).map_err(error_text)?;
                            let x = with_tag(&x, "keyType", if raw { "networkKey" } else { "passPhrase" })
                                .and_then(|x| with_tag(&x, "protected", "false"))
                                .and_then(|x| with_tag(&x, "keyMaterial", &esc(&key)))
                                .ok_or(tr!("This network has no password to change."))?;
                            code(c.set_xml(&x, flags))
                        });
                    }
                    P_FORGET => {
                        if dialogs::confirm(hwnd, tr!("Forget this network"), &tf!("Do you want to forget {0}? You'll need its password to connect again.", name)) {
                            self.c.run(tr!("Forgetting the network..."), move || profile_set(&name, "delete", ""));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
const RANDOM: [&str; 3] = ["Off", "On", "Change daily"];

// ------------------------------------------------------------------ VPN and dial-up (RAS)
/// A RAS structure as bytes (ras.h packs them to 4).
struct Raw(Vec<u64>);
impl Raw {
    fn new(size: usize, room: usize) -> Raw {
        let mut r = Raw(vec![0; (size + room).div_ceil(8)]);
        r.put(0, size as u32);
        r
    }
    fn p(&self) -> *const u8 {
        self.0.as_ptr() as *const u8
    }
    fn m(&mut self) -> *mut u8 {
        self.0.as_mut_ptr() as *mut u8
    }
    fn put(&mut self, at: usize, v: u32) {
        assert!(at + 4 <= self.0.len() * 8);
        unsafe { (self.m().add(at) as *mut u32).write_unaligned(v) };
    }
    fn get(&self, at: usize) -> u32 {
        assert!(at + 4 <= self.0.len() * 8);
        unsafe { r32(self.p(), at) }
    }
    /// A string field of `max` characters, its end included.
    fn puts(&mut self, at: usize, max: usize, s: &str) {
        assert!(at + max * 2 <= self.0.len() * 8);
        let v: Vec<u16> = s.encode_utf16().take(max - 1).collect();
        for i in 0..max {
            unsafe { (self.m().add(at + i * 2) as *mut u16).write_unaligned(v.get(i).copied().unwrap_or(0)) };
        }
    }
    fn gets(&self, at: usize, max: usize) -> String {
        assert!(at + max * 2 <= self.0.len() * 8);
        unsafe { rstr(self.p(), at, max) }
    }
}
// sizes and offsets of the Windows 10 and 11 SDK (x64)
const RASENTRY: usize = 6724;
const E_OPTIONS: usize = 4;
const E_NUMBER: usize = 38; // [129]
const E_PROTOCOLS: usize = 324;
const E_FRAMING: usize = 328;
const E_DEVTYPE: usize = 1892; // [17]
const E_DEVNAME: usize = 1926; // [129]
const E_DNS: usize = 304; // two IPv4 addresses
const E_IDLE: usize = 3492;
const E_SUFFIX: usize = 4056; // [256]
const E_TYPE: usize = 3496;
const E_ENCRYPTION: usize = 3500;
const E_EAP: usize = 3504;
const E_STRATEGY: usize = 4044;
const E_OPTIONS2: usize = 4048;
const RASDIALPARAMS: usize = 2120;
const D_NAME: usize = 4; // [257]
const D_USER: usize = 1034; // [257]
const D_PASSWORD: usize = 1548; // [257]
const D_DOMAIN: usize = 2062; // [16]
const RASCREDENTIALS: usize = 1068;

const O_DNS: u32 = 0x4;
const O_GATEWAY: u32 = 0x10;
const O_ENCRYPT: u32 = 0x1000;
const O_EAP: u32 = 0x20000;
const O_PAP: u32 = 0x40000;
const O_CHAP: u32 = 0x0800_0000;
const O_MSCHAP2: u32 = 0x2000_0000;
const O_PREVIEW: u32 = 0x0300_0000;
const O_AUTH: u32 = 0x400 | 0x800 | O_ENCRYPT | O_EAP | 0x40000 | 0x80000 | 0x100000 | 0x0800_0000 | 0x1000_0000 | O_MSCHAP2 | 0x4000_0000;
const O2_PSK: u32 = 0x10;
const O2_GATEWAY6: u32 = 0x2000;
const O2_RECONNECT: u32 = 0x100;
const O2_MACHINE_CERT: u32 = 0x0040_0000;

const VPN_TYPES: [&str; 6] = ["Automatic", "IKEv2", "Secure Socket Tunneling Protocol (SSTP)", "L2TP/IPsec with certificate", "L2TP/IPsec with pre-shared key", "Point to Point Tunneling Protocol (PPTP)"];

/// How a VPN signs in (Conn::sign); 3 is another EAP method, which is kept.
const SIGN: [&str; 4] = ["User name and password", "Your certificate (EAP-TLS)", "Certificate of this PC (IKEv2)", "Smart card or other (EAP)"];
const ENCRYPTION: [(&str, u32); 4] = [("Required", 1), ("Maximum strength", 2), ("Optional", 3), ("Not allowed", 0)];
const IDLE: [(&str, u32); 7] = [("Never", u32::MAX), ("Windows' default", 0), ("5 minutes", 300), ("10 minutes", 600), ("30 minutes", 1800), ("1 hour", 3600), ("24 hours", 86400)];

/// The advanced settings of a VPN.
#[derive(Clone, Default, Debug, PartialEq)]
struct Adv {
    /// ET_*, a value of ENCRYPTION
    encryption: u32,
    /// Password protocols allowed: PAP, CHAP, MS-CHAP v2.
    pap: bool,
    chap: bool,
    mschap: bool,
    dns: Vec<Ipv4Addr>,
    suffix: String,
    idle: u32,
    reconnect: bool,
}
fn adv_get(e: &Raw) -> Adv {
    let o = e.get(E_OPTIONS);
    let dns = if o & O_DNS != 0 { [0, 4].iter().map(|i| Ipv4Addr::from(e.get(E_DNS + i).to_le_bytes())).filter(|a| !a.is_unspecified()).collect() } else { vec![] };
    Adv { encryption: e.get(E_ENCRYPTION), pap: o & O_PAP != 0, chap: o & O_CHAP != 0, mschap: o & O_MSCHAP2 != 0, dns, suffix: e.gets(E_SUFFIX, 256), idle: e.get(E_IDLE), reconnect: e.get(E_OPTIONS2) & O2_RECONNECT != 0 }
}
fn adv_put(e: &mut Raw, a: &Adv) {
    let mut o = e.get(E_OPTIONS) & !(O_DNS | O_ENCRYPT);
    // with EAP or a certificate there is no password protocol to choose
    if o & O_EAP == 0 && e.get(E_OPTIONS2) & O2_MACHINE_CERT == 0 {
        o &= !(O_PAP | O_CHAP | O_MSCHAP2);
        for (on, bit) in [(a.pap, O_PAP), (a.chap, O_CHAP), (a.mschap, O_MSCHAP2)] {
            o |= if on { bit } else { 0 };
        }
    }
    o |= if matches!(a.encryption, 1 | 2) { O_ENCRYPT } else { 0 };
    o |= if a.dns.is_empty() { 0 } else { O_DNS };
    e.put(E_OPTIONS, o);
    for i in 0..2 {
        e.put(E_DNS + i * 4, a.dns.get(i).map_or(0, |d| u32::from_le_bytes(d.octets())));
    }
    e.put(E_ENCRYPTION, a.encryption);
    e.puts(E_SUFFIX, 256, &a.suffix);
    e.put(E_IDLE, a.idle);
    e.put(E_OPTIONS2, e.get(E_OPTIONS2) & !O2_RECONNECT | if a.reconnect { O2_RECONNECT } else { 0 });
}
/// DNS servers separated by spaces, commas or ;
fn parse_dns4(s: &str) -> Result<Vec<Ipv4Addr>, String> {
    let v: Result<Vec<Ipv4Addr>, _> = s.split([' ', ',', ';']).filter(|x| !x.is_empty()).map(str::parse).collect();
    v.ok().filter(|v| v.len() <= 2 && v.iter().all(|a| !a.is_unspecified())).ok_or(tr!("Enter one or two IPv4 addresses, for example 10.0.0.1").into())
}

#[derive(Clone, Default)]
struct Conn {
    name: String,
    pbk: String,
    all_users: bool,
    /// RASET_*: 1 phone, 2 VPN, 5 broadband
    kind: u32,
    server: String,
    vpn: usize,
    /// index in SIGN
    sign: usize,
    adv: Adv,
    gateway: bool,
    user: String,
    saved: bool,
    handle: isize,
    state: u32,
}
#[derive(Clone, Default)]
struct RasData {
    list: Vec<Conn>,
    modems: Vec<(String, String)>,
    no_metered: bool,
    no_roaming: bool,
    error: Option<String>,
}
const VPN_COST: &str = "SYSTEM\\CurrentControlSet\\Services\\RasMan\\Parameters\\Config\\VpnCostedNetworkSettings";

fn ras_error(e: u32) -> String {
    let mut b = [0u16; 512];
    if (600..1000).contains(&e) && unsafe { RasGetErrorStringW(e, b.as_mut_ptr(), 512) } == 0 {
        return tf!("{0} (error {1})", from_wz(&b).trim(), e);
    }
    error_text(e)
}
fn ras(e: u32) -> Done {
    if e == 0 { Ok(()) } else { Err(ras_error(e)) }
}
/// Call an enumeration with room for all: the buffer and the number of items.
fn ras_list(size: usize, f: impl Fn(*mut u8, *mut u32, *mut u32) -> u32) -> Result<(Raw, usize), u32> {
    let mut cb = size as u32 * 16;
    for _ in 0..4 {
        let mut b = Raw::new(size, cb as usize);
        let mut n = 0;
        match f(b.m(), &mut cb, &mut n) {
            0 => return Ok((b, n as usize)),
            603 => {}
            e => return Err(e),
        }
    }
    Err(603)
}
fn ras_entry(pbk: &str, name: &str) -> Result<Raw, u32> {
    let mut e = Raw::new(RASENTRY, 16384);
    let mut cb = (RASENTRY + 16384) as u32;
    match unsafe { RasGetEntryPropertiesW(wz(pbk).as_ptr(), wz(name).as_ptr(), e.m(), &mut cb, std::ptr::null_mut(), std::ptr::null_mut()) } {
        0 => Ok(e),
        r => Err(r),
    }
}
/// (name, phonebook, handle) of the connections in use.
fn ras_active() -> Vec<(String, String, isize)> {
    const N: usize = 1388;
    let Ok((b, n)) = ras_list(N, |p, cb, n| unsafe { RasEnumConnectionsW(p, cb, n) }) else { return vec![] };
    (0..n).map(|i| (b.gets(i * N + 12, 257), b.gets(i * N + 818, 260), unsafe { (b.p().add(i * N + 4) as *const isize).read_unaligned() })).collect()
}
fn ras_devices() -> Vec<(String, String)> {
    const N: usize = 296;
    let Ok((b, n)) = ras_list(N, |p, cb, n| unsafe { RasEnumDevicesW(p, cb, n) }) else { return vec![] };
    (0..n).map(|i| (b.gets(i * N + 4, 17), b.gets(i * N + 38, 129))).collect()
}
fn ras_read() -> RasData {
    const N: usize = 1048;
    let mut d = RasData {
        no_metered: reg_get_dword(HKEY_LOCAL_MACHINE, VPN_COST, "NoCostedNetwork") == Some(1),
        no_roaming: reg_get_dword(HKEY_LOCAL_MACHINE, VPN_COST, "NoRoamingNetwork") == Some(1),
        ..Default::default()
    };
    let (b, n) = match ras_list(N, |p, cb, n| unsafe { RasEnumEntriesW(std::ptr::null(), std::ptr::null(), p, cb, n) }) {
        Ok(x) => x,
        Err(e) => {
            if e != 621 && e != 623 {
                d.error = Some(ras_error(e));
            }
            return d;
        }
    };
    let active = ras_active();
    d.modems = ras_devices().into_iter().filter(|x| x.0.eq_ignore_ascii_case("modem")).collect();
    for i in 0..n {
        let mut c = Conn { name: b.gets(i * N + 4, 257), pbk: b.gets(i * N + 524, 261), all_users: b.get(i * N + 520) == 1, ..Default::default() };
        let Ok(e) = ras_entry(&c.pbk, &c.name) else { continue };
        c.kind = e.get(E_TYPE);
        c.server = e.gets(E_NUMBER, 129);
        c.vpn = match e.get(E_STRATEGY) {
            1 => 5,
            3 if e.get(E_OPTIONS2) & O2_PSK != 0 => 4,
            3 => 3,
            5 => 2,
            7 => 1,
            _ => 0,
        };
        c.sign = match (e.get(E_OPTIONS) & O_EAP != 0, e.get(E_EAP)) {
            (true, 13) => 1,
            (true, 26) => 0,
            (true, _) => 3,
            (false, _) => if e.get(E_OPTIONS2) & O2_MACHINE_CERT != 0 { 2 } else { 0 },
        };
        c.adv = adv_get(&e);
        c.gateway = e.get(E_OPTIONS) & O_GATEWAY != 0;
        let mut p = Raw::new(RASDIALPARAMS, 0);
        p.puts(D_NAME, 257, &c.name);
        let mut has = 0;
        if unsafe { RasGetEntryDialParamsW(wz(&c.pbk).as_ptr(), p.m(), &mut has) } == 0 {
            c.user = p.gets(D_USER, 257);
            c.saved = has != 0 && !c.user.is_empty();
        }
        if let Some(a) = active.iter().find(|a| a.0 == c.name && (a.1.is_empty() || a.1.eq_ignore_ascii_case(&c.pbk))) {
            c.handle = a.2;
            let mut s = Raw::new(608, 0);
            if unsafe { RasGetConnectStatusW(a.2, s.m()) } == 0 {
                c.state = s.get(4);
            }
        }
        d.list.push(c);
    }
    d
}
fn user_pbk() -> String {
    let dir = expand_env("%APPDATA%\\Microsoft\\Network\\Connections\\Pbk");
    let _ = std::fs::create_dir_all(&dir);
    format!("{dir}\\rasphone.pbk")
}
/// Save or clear (mask 0x7) the sign-in, or save the pre-shared key (0x10).
fn ras_credentials(pbk: &str, name: &str, mask: u32, user: &str, password: &str, clear: bool) -> u32 {
    let mut c = Raw::new(RASCREDENTIALS, 0);
    c.put(4, mask);
    c.puts(8, 257, user);
    c.puts(522, 257, password);
    unsafe { RasSetCredentialsW(wz(pbk).as_ptr(), wz(name).as_ptr(), c.p(), clear as BOOL) }
}
fn vpn_type(e: &mut Raw, vpn: usize) {
    let (strategy, tag) = [(0, "IKEv2"), (7, "IKEv2"), (5, "SSTP"), (3, "L2TP"), (3, "L2TP"), (1, "PPTP")][vpn.min(5)];
    e.put(E_STRATEGY, strategy);
    // IKEv2 signs in with EAP-MSCHAPv2 (26), the others with MS-CHAP v2
    let auth = if vpn == 1 { O_EAP } else { O_MSCHAP2 };
    e.put(E_OPTIONS, e.get(E_OPTIONS) & !O_AUTH | auth | O_ENCRYPT);
    e.put(E_EAP, if vpn == 1 { 26 } else { 0 });
    e.put(E_ENCRYPTION, 1);
    e.put(E_OPTIONS2, e.get(E_OPTIONS2) & !O2_PSK | if vpn == 4 { O2_PSK } else { 0 });
    let dev = ras_devices().into_iter().find(|d| d.0.eq_ignore_ascii_case("vpn") && d.1.to_uppercase().contains(&format!("({})", tag.to_uppercase())));
    e.puts(E_DEVTYPE, 17, "vpn");
    e.puts(E_DEVNAME, 129, &dev.map_or(tf!("WAN Miniport ({0})", tag), |d| d.1));
}
/// How it signs in, after `vpn_type` set it up for a password.
fn vpn_sign(e: &mut Raw, sign: usize, other_eap: u32) {
    e.put(E_OPTIONS2, e.get(E_OPTIONS2) & !O2_MACHINE_CERT | if sign == 2 { O2_MACHINE_CERT } else { 0 });
    if sign != 0 {
        e.put(E_OPTIONS, e.get(E_OPTIONS) & !O_AUTH | O_ENCRYPT | if sign == 2 { 0 } else { O_EAP });
        e.put(E_EAP, [26, 13, 0, other_eap][sign.min(3)]);
    }
}
fn sign_ok(vpn: usize, sign: usize) -> Done {
    if sign == 2 && vpn != 1 { Err(tr!("Only IKEv2 signs in with the certificate of this PC. L2TP/IPsec with certificate also uses it, and asks for a user name too.").into()) } else { Ok(()) }
}
/// How EAP-TLS checks the server. The entry has to be saved with EAP-TLS before.
fn vpn_tls(pbk: &str, name: &str, check: eap::Eap) -> Done {
    let b = mta(move || eap::config_blob(&check)).unwrap_or(Err(tr!("Something went wrong.").into()))?;
    ras(unsafe { RasSetCustomAuthDataW(wz(pbk).as_ptr(), wz(name).as_ptr(), b.as_ptr(), b.len() as u32) })
}
fn ras_new(kind: u32) -> Raw {
    let mut e = Raw::new(RASENTRY, 0);
    e.put(E_TYPE, kind);
    e.put(E_PROTOCOLS, 4 | 8);
    e.put(E_FRAMING, 1);
    e.put(E_OPTIONS, O_GATEWAY | O_PREVIEW);
    e.put(E_OPTIONS2, 4 /*no multilink*/ | O2_GATEWAY6 | if kind == 2 { 0x100 /*reconnect*/ } else { 0x20 /*internet*/ });
    e
}
fn ras_save(pbk: &str, name: &str, e: &mut Raw) -> u32 {
    // the alternate numbers after the structure aren't kept
    e.put(0, RASENTRY as u32);
    e.put(296, 0);
    unsafe { RasSetEntryPropertiesW(wz(pbk).as_ptr(), wz(name).as_ptr(), e.p(), RASENTRY as u32, std::ptr::null(), 0) }
}
/// Connect; `sign` is a user name and password other than the saved ones.
fn ras_connect(c: &Conn, sign: Option<(String, String, bool)>) -> Done {
    let pbk = wz(&c.pbk);
    let mut p = Raw::new(RASDIALPARAMS, 0);
    p.puts(D_NAME, 257, &c.name);
    let mut has = 0;
    unsafe { RasGetEntryDialParamsW(pbk.as_ptr(), p.m(), &mut has) };
    if let Some((u, w, _)) = &sign {
        p.puts(D_USER, 257, u);
        p.puts(D_PASSWORD, 257, w);
        p.puts(D_DOMAIN, 16, "");
    }
    ras_dial(c, &p, std::ptr::null())?;
    if let Some((u, w, true)) = sign {
        ras_credentials(&c.pbk, &c.name, 7, &u, &w, false);
    }
    Ok(())
}
/// Connect with a certificate; Windows asks which one when there are several.
fn ras_connect_tls(c: &Conn, hwnd: HWND) -> Done {
    com_init();
    let (pbk, name) = (wz(&c.pbk), wz(&c.name));
    let mut id: *mut u8 = std::ptr::null_mut();
    unsafe {
        let mut e = RasGetEapUserIdentityW(pbk.as_ptr(), name.as_ptr(), 2 /*without asking*/, 0, &mut id);
        if e == 703 {
            e = RasGetEapUserIdentityW(pbk.as_ptr(), name.as_ptr(), 0, hwnd, &mut id);
        }
        ras(e)?;
        if id.is_null() {
            return dialer(c);
        }
        // RASEAPUSERIDENTITY: name [257], size at 516, data at 520
        let mut p = Raw::new(RASDIALPARAMS, 0);
        p.puts(D_NAME, 257, &c.name);
        p.puts(D_USER, 257, &rstr(id, 0, 257));
        // RASDIALEXTENSIONS: the EAP data is { size at 32, pointer at 36 }
        let mut x = Raw::new(60, 4);
        x.put(32, r32(id, 516));
        let data = id.add(520) as usize as u64;
        x.put(36, data as u32);
        x.put(40, (data >> 32) as u32);
        let r = ras_dial(c, &p, x.p() as *const c_void);
        RasFreeEapUserIdentityW(id);
        r
    }
}
fn ras_dial(c: &Conn, p: &Raw, ext: *const c_void) -> Done {
    let mut h = 0isize;
    let e = unsafe { RasDialW(ext, wz(&c.pbk).as_ptr(), p.p(), 0, std::ptr::null(), &mut h) };
    if e != 0 {
        if h != 0 {
            unsafe { RasHangUpW(h) };
        }
        if e == 703 {
            // it needs to ask something: Windows' own dialer
            return dialer(c);
        }
        return Err(ras_error(e));
    }
    Ok(())
}
fn dialer(c: &Conn) -> Done {
    let exe = expand_env("%SystemRoot%\\System32\\rasphone.exe");
    if !path_exists(&exe) {
        return Err("This connection needs Windows' dialer (rasphone.exe), which isn't installed.".into());
    }
    std::process::Command::new(exe).args(["-f", &c.pbk, "-d", &c.name]).status().map(|_| ()).map_err(|e| e.to_string())
}
/// A name that can go in the phonebook.
fn ras_name_ok(name: &str, others: &[Conn]) -> Done {
    if name.is_empty() || name.chars().count() > 256 || name.starts_with('.') || name.contains(['|', '<', '>', '?', '*', '\\', '/', ':', '"', '[', ']']) {
        return Err(tr!("Enter a name without any of these: | < > ? * \\ / : \" [ ]").into());
    }
    if others.iter().any(|c| c.name.eq_ignore_ascii_case(name)) {
        return Err(tr!("There is already a connection with this name.").into());
    }
    Ok(())
}

const V_ADD: u32 = 200;
const V_METERED: u32 = 201;
const V_ROAMING: u32 = 202;
const V_EDIT: u32 = 203;
const V_CLEAR: u32 = 204;
const V_REMOVE: u32 = 205;
const V_GATEWAY: u32 = 206;
const V_SIGNIN: u32 = 207;
const V_ADD_PPPOE: u32 = 208;
const V_ADVANCED: u32 = 209;
const V_PROXY: u32 = 210;
const V_CHECK: u32 = 211;
const V_ROW: u32 = 3000;

struct Ras {
    c: Ctx<RasData>,
    vpn: bool,
    open: Option<String>,
}
impl Ras {
    fn mine(&self, c: &Conn) -> bool {
        (c.kind == 2) == self.vpn
    }
}
impl Native for Ras {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(d) = g.as_ref() else { return };
        if let Some(e) = &d.error {
            p.para(e, p.t.danger);
        }
        if self.vpn {
            p.native_row(tr!("VPN connections"), "", 0, Ctl::Button(tr!("Add VPN").into()), true, V_ADD);
        }
        let mut any = false;
        for (i, c) in d.list.iter().enumerate().filter(|(_, c)| self.mine(c)) {
            any = true;
            let st = match (c.handle != 0, c.state) {
                (false, _) => tr!("Not connected"),
                (true, 0x2000) => tr!("Connected"),
                _ => tr!("Connecting"),
            };
            p.native_row(&c.name, st, 0, Ctl::Button(if c.handle != 0 { tr!("Disconnect") } else { tr!("Connect") }.into()), !self.c.busy(), ROW + i as u32);
            p.nav_row(if self.open.as_ref() == Some(&c.name) { tr!("Hide the options") } else { tr!("Advanced options") }, "", 1, Hot::Native(V_ROW + i as u32, false));
            if self.open.as_ref() != Some(&c.name) {
                continue;
            }
            p.gap(4);
            p.kv(if self.vpn { tr!("Server name or address") } else if c.kind == 5 { tr!("Service name") } else { tr!("Phone number") }, &c.server);
            if self.vpn {
                p.kv(tr!("VPN type"), VPN_TYPES[c.vpn]);
            }
            p.kv(tr!("Sign-in info"), SIGN[c.sign]);
            if !c.user.is_empty() {
                p.kv(tr!("User name"), &c.user);
            }
            p.kv(tr!("Available to"), if c.all_users { tr!("All users of this PC") } else { tr!("You") });
            p.native_row(tr!("Edit the connection"), "", 1, Ctl::Button(tr!("Edit").into()), true, V_EDIT);
            match c.sign {
                1 => p.native_row(tr!("Check of the server"), tr!("The names and the authority its certificate must have"), 1, Ctl::Button(tr!("Change").into()), true, V_CHECK),
                2 => {}
                _ => {
                    p.native_row(tr!("Sign-in info"), if c.saved { tr!("Saved") } else { tr!("Asked for when connecting") }, 1, Ctl::Button(tr!("Change").into()), true, V_SIGNIN);
                    p.native_row(tr!("Clear sign-in info"), "", 1, Ctl::Button(tr!("Clear").into()), c.saved, V_CLEAR);
                }
            }
            if self.vpn {
                p.native_row(tr!("Advanced settings"), tr!("Encryption, password protocols, DNS, disconnecting when idle"), 1, Ctl::Button(tr!("Edit").into()), true, V_ADVANCED);
                p.native_row(tr!("Proxy"), tr!("Only for this connection"), 1, Ctl::Button(tr!("Edit").into()), true, V_PROXY);
            }
            p.native_row(if self.vpn { tr!("Send all traffic through the VPN") } else { tr!("Use as the default gateway") }, tr!("Takes effect the next time you connect"), 1, Ctl::Switch(c.gateway), true, V_GATEWAY);
            p.native_row(tr!("Remove this connection"), "", 1, Ctl::Button(tr!("Remove").into()), true, V_REMOVE);
            p.gap(4);
        }
        if !any {
            p.para(if self.vpn { tr!("No VPN connections yet.") } else { tr!("No dial-up or broadband connections yet.") }, p.t.dim);
        }
        if self.vpn {
            p.section(tr!("Advanced settings for all VPN connections"));
            p.native_row(tr!("Allow VPN over metered networks"), "", 0, Ctl::Switch(!d.no_metered), true, V_METERED);
            p.native_row(tr!("Allow VPN while roaming"), "", 0, Ctl::Switch(!d.no_roaming), true, V_ROAMING);
        } else {
            p.section(tr!("Set up a new connection"));
            p.native_row(tr!("Broadband (PPPoE)"), tr!("With the user name and password of your internet provider"), 0, Ctl::Button(tr!("Add").into()), true, V_ADD_PPPOE);
            p.native_row(tr!("Dial-up"), if d.modems.is_empty() { tr!("This PC has no modem") } else { tr!("With a modem and a phone number") }, 0, Ctl::Button(tr!("Add").into()), !d.modems.is_empty(), V_ADD);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let Some(d) = self.c.data.get().clone() else { return };
        match id {
            V_ADD if self.vpn => {
                let mut v = strs(&["", "", "", "", ""]);
                let (mut t, mut remember, mut sign) = (0usize, true, 0usize);
                loop {
                    let f = vec![Field::text(tr!("Connection name"), &v[0]), Field::text(tr!("Server name or address"), &v[1]), Field::choice(tr!("VPN type"), strs(&VPN_TYPES), t), Field::password(tr!("Pre-shared key (L2TP/IPsec with pre-shared key)"), &v[2]), Field::text(tr!("User name (optional)"), &v[3]), Field::password(tr!("Password (optional)"), &v[4]), Field::check(tr!("Remember my sign-in info"), remember), Field::choice(tr!("Type of sign-in info"), strs(&SIGN[..3]), sign)];
                    let Some(r) = dialogs::form(hwnd, tr!("Add a VPN connection"), "", f, tr!("Save")) else { return };
                    v = [0, 1, 3, 4, 5].iter().map(|&i| r[i].text()).collect();
                    v[0] = v[0].trim().to_string();
                    v[1] = v[1].trim().to_string();
                    (t, remember, sign) = (r[2].index(), r[6].bool(), r[7].index());
                    let e = ras_name_ok(&v[0], &d.list).and_then(|_| check_server(&v[1])).and_then(|_| if t == 4 && v[2].is_empty() { Err(tr!("Enter the pre-shared key.").into()) } else { sign_ok(t, sign) });
                    match e {
                        Ok(()) => break,
                        Err(e) => dialogs::error(hwnd, &e),
                    }
                }
                let check = if sign == 1 {
                    let Some(e) = eap::ask_server(hwnd, &v[0]) else { return };
                    Some(e)
                } else {
                    None
                };
                self.open = None;
                self.c.run(tr!("Saving the connection..."), move || {
                    let pbk = user_pbk();
                    let mut e = ras_new(2);
                    vpn_type(&mut e, t);
                    vpn_sign(&mut e, sign, 0);
                    e.puts(E_NUMBER, 129, &v[1]);
                    ras(ras_save(&pbk, &v[0], &mut e))?;
                    if let Some(k) = check {
                        vpn_tls(&pbk, &v[0], k).inspect_err(|_| {
                            unsafe { RasDeleteEntryW(wz(&pbk).as_ptr(), wz(&v[0]).as_ptr()) };
                        })?;
                    }
                    if t == 4 {
                        ras(ras_credentials(&pbk, &v[0], 0x10, "", &v[2], false))?;
                    }
                    if sign == 0 && remember && !v[3].is_empty() {
                        ras(ras_credentials(&pbk, &v[0], 7, &v[3], &v[4], false))?;
                    }
                    Ok(())
                });
            }
            V_ADD | V_ADD_PPPOE => {
                let pppoe = id == V_ADD_PPPOE;
                let mut v = strs(&[if pppoe { tr!("Broadband Connection") } else { tr!("Dial-up Connection") }, "", "", ""]);
                let mut m = 0;
                loop {
                    let mut f = vec![Field::text(tr!("Connection name"), &v[0]), Field::text(if pppoe { tr!("Service name (optional)") } else { tr!("Phone number") }, &v[1]), Field::text(tr!("User name"), &v[2]), Field::password(tr!("Password"), &v[3])];
                    if !pppoe {
                        f.push(Field::choice(tr!("Modem"), d.modems.iter().map(|m| m.1.clone()).collect(), m));
                    }
                    let Some(r) = dialogs::form(hwnd, if pppoe { tr!("Broadband (PPPoE)") } else { tr!("Dial-up connection") }, "", f, tr!("Save")) else { return };
                    v = r[..4].iter().map(Value::text).collect();
                    v[0] = v[0].trim().to_string();
                    m = r.get(4).map_or(0, Value::index);
                    match ras_name_ok(&v[0], &d.list).and_then(|_| if !pppoe && v[1].trim().is_empty() { Err(tr!("Enter the phone number.").into()) } else { Ok(()) }) {
                        Ok(()) => break,
                        Err(e) => dialogs::error(hwnd, &e),
                    }
                }
                let modem = d.modems.get(m).cloned().unwrap_or_default();
                self.c.run(tr!("Saving the connection..."), move || {
                    let pbk = user_pbk();
                    let mut e = ras_new(if pppoe { 5 } else { 1 });
                    let dev = if pppoe { ras_devices().into_iter().find(|x| x.0.eq_ignore_ascii_case("pppoe")).unwrap_or(("PPPoE".into(), tr!("WAN Miniport (PPPOE)").into())) } else { modem };
                    e.puts(E_DEVTYPE, 17, &dev.0);
                    e.puts(E_DEVNAME, 129, &dev.1);
                    e.puts(E_NUMBER, 129, v[1].trim());
                    e.put(E_ENCRYPTION, 3 /*optional*/);
                    ras(ras_save(&pbk, &v[0], &mut e))?;
                    if v[2].is_empty() { Ok(()) } else { ras(ras_credentials(&pbk, &v[0], 7, &v[2], &v[3], false)) }
                });
            }
            V_METERED | V_ROAMING => {
                let (name, v) = if id == V_METERED { ("NoCostedNetwork", !d.no_metered) } else { ("NoRoamingNetwork", !d.no_roaming) };
                self.c.run(tr!("Saving..."), move || elev(&["vpncost", name, on_off(v)]));
            }
            _ if id >= V_ROW => {
                if let Some(c) = d.list.get((id - V_ROW) as usize) {
                    self.open = if self.open.as_ref() == Some(&c.name) { None } else { Some(c.name.clone()) };
                }
            }
            _ if id >= ROW => {
                let Some(c) = d.list.get((id - ROW) as usize).cloned() else { return };
                if c.handle != 0 {
                    return self.c.run(&tf!("Disconnecting {0}...", c.name), move || {
                        let Some(a) = ras_active().into_iter().find(|a| a.0 == c.name) else { return Ok(()) };
                        ras(unsafe { RasHangUpW(a.2) })?;
                        // the port closes a little later
                        for _ in 0..20 {
                            if unsafe { RasGetConnectStatusW(a.2, Raw::new(608, 0).m()) } != 0 {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(150));
                        }
                        Ok(())
                    });
                }
                let what = tf!("Connecting to {0}...", c.name);
                match c.sign {
                    1 => return self.c.run(&what, move || ras_connect_tls(&c, hwnd)),
                    3 => return self.c.run(&what, move || dialer(&c)),
                    _ => {}
                }
                let sign = if c.saved || c.sign == 2 {
                    None
                } else {
                    let Some(s) = ask_sign_in(hwnd, &c, tr!("Connect")) else { return };
                    Some(s)
                };
                self.c.run(&what, move || ras_connect(&c, sign));
            }
            _ => {
                let Some(c) = d.list.iter().find(|c| self.open.as_ref() == Some(&c.name)).cloned() else { return };
                match id {
                    V_EDIT => {
                        let mut v = vec![c.name.clone(), c.server.clone(), String::new()];
                        let (mut t, mut sign) = (c.vpn, c.sign);
                        let others: Vec<Conn> = d.list.iter().filter(|o| o.name != c.name).cloned().collect();
                        loop {
                            let mut f = vec![Field::text(tr!("Connection name"), &v[0]), Field::text(if self.vpn { tr!("Server name or address") } else if c.kind == 5 { tr!("Service name") } else { tr!("Phone number") }, &v[1])];
                            if self.vpn {
                                f.push(Field::choice(tr!("VPN type"), strs(&VPN_TYPES), t));
                                f.push(Field::password(tr!("Pre-shared key (empty: don't change it)"), &v[2]));
                                f.push(Field::choice(tr!("Type of sign-in info"), strs(&SIGN[..if c.sign == 3 { 4 } else { 3 }]), sign));
                            }
                            let Some(r) = dialogs::form(hwnd, tr!("Edit connection"), "", f, tr!("Save")) else { return };
                            v[0] = r[0].text().trim().to_string();
                            v[1] = r[1].text().trim().to_string();
                            if self.vpn {
                                t = r[2].index();
                                v[2] = r[3].text();
                                sign = r[4].index();
                            }
                            match ras_name_ok(&v[0], &others).and_then(|_| if self.vpn { check_server(&v[1]).and_then(|_| sign_ok(t, sign)) } else { Ok(()) }) {
                                Ok(()) => break,
                                Err(e) => dialogs::error(hwnd, &e),
                            }
                        }
                        if c.name != v[0] && c.handle != 0 {
                            return dialogs::error(hwnd, tr!("Disconnect it before changing its name."));
                        }
                        let check = if sign == 1 && c.sign != 1 {
                            let Some(e) = eap::ask_server(hwnd, &v[0]) else { return };
                            Some(e)
                        } else {
                            None
                        };
                        self.open = Some(v[0].clone());
                        self.c.run(tr!("Saving the connection..."), move || {
                            let mut e = ras_entry(&c.pbk, &c.name).map_err(ras_error)?;
                            e.puts(E_NUMBER, 129, &v[1]);
                            if t != c.vpn || sign != c.sign {
                                let other = e.get(E_EAP);
                                vpn_type(&mut e, t);
                                vpn_sign(&mut e, sign, other);
                            }
                            ras(ras_save(&c.pbk, &c.name, &mut e))?;
                            if let Some(k) = check {
                                vpn_tls(&c.pbk, &c.name, k)?;
                            }
                            if t == 4 && !v[2].is_empty() {
                                ras(ras_credentials(&c.pbk, &c.name, 0x10, "", &v[2], false))?;
                            }
                            if c.name != v[0] {
                                ras(unsafe { RasRenameEntryW(wz(&c.pbk).as_ptr(), wz(&c.name).as_ptr(), wz(&v[0]).as_ptr()) })?;
                                // the proxy goes by the name of the connection
                                if let Some(q) = proxy_read(&c.name).filter(|q| q.flags & !1 != 0) {
                                    let _ = proxy_write(&q, &v[0]);
                                }
                            }
                            Ok(())
                        });
                    }
                    V_SIGNIN => {
                        if let Some((u, w, _)) = ask_sign_in(hwnd, &c, tr!("Save")) {
                            self.c.run(tr!("Saving..."), move || ras(ras_credentials(&c.pbk, &c.name, 7, &u, &w, false)));
                        }
                    }
                    V_CHECK => {
                        if let Some(e) = eap::ask_server(hwnd, &c.name) {
                            self.c.run(tr!("Saving..."), move || vpn_tls(&c.pbk, &c.name, e));
                        }
                    }
                    V_ADVANCED => {
                        let Some(a) = ask_advanced(hwnd, &c) else { return };
                        self.c.run(tr!("Saving..."), move || {
                            let mut e = ras_entry(&c.pbk, &c.name).map_err(ras_error)?;
                            adv_put(&mut e, &a);
                            ras(ras_save(&c.pbk, &c.name, &mut e))
                        });
                    }
                    V_PROXY => {
                        let Some(q) = ask_vpn_proxy(hwnd, &c.name) else { return };
                        self.c.run(tr!("Saving..."), move || proxy_write(&q, &c.name));
                    }
                    V_CLEAR => self.c.run(tr!("Clearing the sign-in info..."), move || ras(ras_credentials(&c.pbk, &c.name, 7, "", "", true))),
                    V_GATEWAY => self.c.run(tr!("Saving..."), move || {
                        let mut e = ras_entry(&c.pbk, &c.name).map_err(ras_error)?;
                        let (o, o2) = (e.get(E_OPTIONS), e.get(E_OPTIONS2));
                        e.put(E_OPTIONS, if c.gateway { o & !O_GATEWAY } else { o | O_GATEWAY });
                        e.put(E_OPTIONS2, if c.gateway { o2 & !O2_GATEWAY6 } else { o2 | O2_GATEWAY6 });
                        ras(ras_save(&c.pbk, &c.name, &mut e))
                    }),
                    V_REMOVE => {
                        if c.handle != 0 {
                            return dialogs::error(hwnd, tr!("Disconnect it before removing it."));
                        }
                        if dialogs::confirm(hwnd, tr!("Remove connection"), &tf!("Do you want to remove {0} and its sign-in info?", c.name)) {
                            self.c.run(tr!("Removing the connection..."), move || ras(unsafe { RasDeleteEntryW(wz(&c.pbk).as_ptr(), wz(&c.name).as_ptr()) }));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
fn check_server(s: &str) -> Done {
    if s.is_empty() || s.chars().count() > 128 || s.contains(char::is_whitespace) {
        return Err(tr!("Enter the name or address of the VPN server.").into());
    }
    Ok(())
}
fn ask_advanced(hwnd: HWND, c: &Conn) -> Option<Adv> {
    let mut a = c.adv.clone();
    let mut dns = a.dns.iter().map(|d| d.to_string()).collect::<Vec<_>>().join(", ");
    let mut idle: Vec<(String, u32)> = IDLE.iter().map(|i| (i.0.to_string(), i.1)).collect();
    if !idle.iter().any(|i| i.1 == a.idle) {
        idle.push((tf!("{0} seconds", a.idle), a.idle));
    }
    // IKEv2 and certificates don't use these
    let passwords = c.sign == 0 && c.vpn != 1;
    loop {
        let mut f = vec![
            Field::choice(tr!("Data encryption"), ENCRYPTION.iter().map(|e| e.0.to_string()).collect(), ENCRYPTION.iter().position(|e| e.1 == a.encryption).unwrap_or(0)),
            Field::text(tr!("DNS servers (empty: the ones of the VPN)"), &dns),
            Field::text(tr!("DNS suffix of this connection (optional)"), &a.suffix),
            Field::choice(tr!("Disconnect when idle"), idle.iter().map(|i| i.0.clone()).collect(), idle.iter().position(|i| i.1 == a.idle).unwrap_or(0)),
            Field::check(tr!("Connect again if the line drops"), a.reconnect),
        ];
        if passwords {
            f.push(Field::check(tr!("Allow MS-CHAP v2"), a.mschap));
            f.push(Field::check(tr!("Allow CHAP"), a.chap));
            f.push(Field::check(tr!("Allow unencrypted password (PAP)"), a.pap));
        }
        let r = dialogs::form(hwnd, &c.name, tr!("These settings are used the next time you connect."), f, tr!("Save"))?;
        a.encryption = ENCRYPTION[r[0].index().min(3)].1;
        dns = r[1].text();
        a.suffix = r[2].text().trim().to_string();
        a.idle = idle.get(r[3].index()).map_or(0, |i| i.1);
        a.reconnect = r[4].bool();
        if passwords {
            (a.mschap, a.chap, a.pap) = (r[5].bool(), r[6].bool(), r[7].bool());
        }
        match parse_dns4(&dns) {
            Ok(v) => a.dns = v,
            Err(e) => {
                dialogs::error(hwnd, &e);
                continue;
            }
        }
        if a.suffix.chars().count() > 255 || a.suffix.contains(char::is_whitespace) {
            dialogs::error(hwnd, tr!("The DNS suffix is a domain, for example corp.example.com"));
        } else if passwords && !(a.mschap || a.chap || a.pap) {
            dialogs::error(hwnd, tr!("Allow at least one password protocol."));
        } else if !passwords || !(a.pap || a.chap) || !matches!(c.vpn, 0 | 5) || dialogs::confirm(hwnd, tr!("Less secure sign-in"), tr!("With PAP or CHAP, a PPTP connection isn't encrypted and others could read the password. Do you want to allow it?")) {
            return Some(a);
        }
    }
}
fn ask_vpn_proxy(hwnd: HWND, name: &str) -> Option<Proxy> {
    let mut q = proxy_read(name).unwrap_or_default();
    let mut kind = if q.flags & 2 != 0 { 2 } else { (q.flags & (4 | 8) != 0) as usize };
    loop {
        let f = vec![Field::choice(tr!("Proxy"), strs(&[tr!("None"), tr!("Automatic"), tr!("Manual")]), kind), Field::text(tr!("Address of the setup script (automatic, optional)"), &q.script), Field::text(tr!("Proxy server and port (manual), for example proxy:8080"), &q.server), Field::text(tr!("Don't use it for addresses that start with (separate them with ;)"), &q.bypass)];
        let r = dialogs::form(hwnd, name, "", f, tr!("Save"))?;
        kind = r[0].index();
        (q.script, q.server, q.bypass) = (r[1].text().trim().to_string(), r[2].text().trim().to_string(), r[3].text().trim().to_string());
        q.flags = match kind {
            1 if q.script.is_empty() => 1 | 8,
            1 => 1 | 4 | 8,
            2 => 1 | 2,
            _ => 1,
        };
        if kind == 1 && !q.script.is_empty() && !q.script.contains("://") {
            dialogs::error(hwnd, tr!("Enter the address of the script, for example http://proxy/proxy.pac"));
        } else if kind == 2 && (q.server.is_empty() || q.server.contains(char::is_whitespace)) {
            dialogs::error(hwnd, tr!("Enter the address of the proxy server."));
        } else {
            return Some(q);
        }
    }
}
fn ask_sign_in(hwnd: HWND, c: &Conn, ok: &str) -> Option<(String, String, bool)> {
    let mut f = vec![Field::text(tr!("User name"), &c.user), Field::password(tr!("Password"), "")];
    if ok == tr!("Connect") {
        f.push(Field::check(tr!("Remember my sign-in info"), true));
    }
    let r = dialogs::form(hwnd, &c.name, "", f, ok)?;
    Some((r[0].text().trim().to_string(), r[1].text(), r.get(2).is_none_or(Value::bool)))
}

// ------------------------------------------------------------------ mobile hotspot
const NETINFO: &str = "Windows.Networking.Connectivity.NetworkInformation";
const IID_NETINFO: GUID = iid("5074f851-950d-4165-9c15-365619481eea");
const TETHERING: &str = "Windows.Networking.NetworkOperators.NetworkOperatorTetheringManager";
const IID_TETHERING2: GUID = iid("5b235412-35f0-49e7-9b08-16d278fbaa42");
const IID_TETHERING4: GUID = iid("b3b9f9d0-ebff-46a4-a847-d663d8b0977e");
const IID_AP2: GUID = iid("b1809142-7238-59a0-928b-74ab46fd64b6");
const IID_AP3: GUID = iid("a9bb0081-9eed-5d18-b676-24b74a182b8c");
const IID_CLIENTS: GUID = iid("91b14016-8dca-4225-bbed-eef8b8d718d7");
const BANDS: [&str; 4] = ["Any available", "2.4 GHz", "5 GHz", "6 GHz"];
const SECURITY: [&str; 3] = ["WPA2", "WPA2/WPA3 (transition)", "WPA3"];
/// Connection to share, by name; the one with internet when empty.
static SHARED: Mutex<String> = Mutex::new(String::new());

#[derive(Clone, Default)]
struct Hot2 {
    from: Vec<String>,
    shared: String,
    /// TetheringCapability (0 = can), -1 without a connection
    cap: i32,
    state: i32,
    ssid: String,
    pass: String,
    band: usize,
    bands: Vec<usize>,
    /// None: this Windows can't choose it
    auth: Option<usize>,
    auths: Vec<usize>,
    clients: Vec<String>,
    max: i32,
    timeout: Option<bool>,
}
/// Every connection of this PC as (name, ConnectionProfile), and the name of the one with internet.
fn conn_profiles() -> (Vec<(String, Com)>, String) {
    let Some(ni) = winrt::factory(NETINFO, &IID_NETINFO) else { return (vec![], String::new()) };
    let all = winrt::get_obj(&ni, 6).map(|v| winrt::vector_items(&v)).unwrap_or_default();
    let net = winrt::get_obj(&ni, 7).map(|p| winrt::get_string(&p, 6)).unwrap_or_default();
    (all.into_iter().map(|p| (winrt::get_string(&p, 6), p)).filter(|x| !x.0.is_empty()).collect(), net)
}
fn tethering() -> Option<(Com, i32, Vec<String>, String)> {
    let (all, net) = conn_profiles();
    let want = SHARED.lock().unwrap().clone();
    let shared = if all.iter().any(|x| x.0 == want) { want } else { net };
    // only what is connected can be shared (NetworkConnectivityLevel above None)
    let from = all.iter().filter(|x| winrt::get_i32(&x.1, 7).unwrap_or(0) > 0).map(|x| x.0.clone()).collect();
    let p = all.into_iter().find(|x| x.0 == shared)?.1;
    let st = winrt::factory(TETHERING, &IID_TETHERING2)?;
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i32) -> HRESULT = unsafe { st.f(6) };
    let mut cap = 6;
    unsafe { f(st.0, p.0, &mut cap) };
    let m = winrt::get_obj_with(&st, 7, p.0)?;
    Some((m, cap, from, shared))
}
fn supported(c: &Com, n: usize) -> Vec<usize> {
    let f: unsafe extern "system" fn(*mut c_void, i32, *mut u8) -> HRESULT = unsafe { c.f(6) };
    (0..n).filter(|&i| {
        let mut b = 0u8;
        unsafe { f(c.0, i as i32, &mut b) == 0 && b != 0 }
    }).collect()
}
fn hotspot_read() -> Hot2 {
    let Some((m, cap, from, shared)) = tethering() else { return Hot2 { cap: -1, ..Default::default() } };
    let mut h = Hot2 { from, shared, cap, state: winrt::get_i32(&m, 8).unwrap_or(0), max: winrt::get_i32(&m, 6).unwrap_or(0), ..Default::default() };
    if let Some(c) = winrt::get_obj(&m, 9) {
        h.ssid = winrt::get_string(&c, 6);
        h.pass = winrt::get_string(&c, 8);
        if let Some(c2) = unsafe { c.query(&IID_AP2) } {
            h.band = winrt::get_i32(&c2, 8).unwrap_or(0).clamp(0, 3) as usize;
            h.bands = supported(&c2, 4);
        }
        if let Some(c3) = unsafe { c.query(&IID_AP3) } {
            h.auth = winrt::get_i32(&c3, 8).map(|a| a.clamp(0, 2) as usize);
            h.auths = supported(&c3, 3);
        }
    }
    if let Some(cm) = unsafe { m.query(&IID_CLIENTS) } {
        for c in winrt::get_obj(&cm, 6).map(|v| winrt::vector_items(&v)).unwrap_or_default() {
            let mac = winrt::get_string(&c, 6);
            let mut names: Vec<String> = winrt::get_obj(&c, 7).map(|v| winrt::vector_items(&v)).unwrap_or_default().iter().map(|n| winrt::get_string(n, 8)).collect();
            names.push(mac);
            names.retain(|n| !n.is_empty());
            h.clients.push(names.join("  \u{2022}  "));
        }
    }
    h.timeout = winrt::factory(TETHERING, &IID_TETHERING4).and_then(|s| winrt::get_bool(&s, 6));
    h
}
fn hotspot_switch(on: bool) -> Done {
    let (m, cap, ..) = tethering().ok_or(tr!("There is no connection to share."))?;
    if cap != 0 {
        return Err(cap_text(cap).into());
    }
    let r = winrt::await_obj(winrt::get_obj(&m, if on { 11 } else { 12 }), 30000).ok_or(tr!("The mobile hotspot doesn't answer."))?;
    let why = match winrt::get_i32(&r, 6) {
        Some(0 | 9) => return Ok(()),
        Some(2) => tr!("Mobile broadband is turned off."),
        Some(3) => tr!("Turn on Wi-Fi first."),
        Some(4 | 5) => tr!("Your mobile operator doesn't allow sharing this connection."),
        Some(6) => tr!("The mobile hotspot is still changing: try again in a moment."),
        Some(7) => tr!("Turn on Bluetooth first."),
        Some(8) => tr!("The shared connection has no internet access."),
        _ => tr!("The mobile hotspot can't be changed now."),
    };
    let more = winrt::get_string(&r, 7);
    Err(if more.is_empty() { why.into() } else { format!("{why} {more}") })
}
fn hotspot_configure(ssid: &str, pass: &str, band: usize, auth: Option<usize>) -> Done {
    let (m, ..) = tethering().ok_or(tr!("There is no connection to share."))?;
    let c = winrt::get_obj(&m, 9).ok_or(tr!("The mobile hotspot has no settings."))?;
    type PutStr = unsafe extern "system" fn(*mut c_void, winrt::HSTRING) -> HRESULT;
    type PutInt = unsafe extern "system" fn(*mut c_void, i32) -> HRESULT;
    let (s, w) = (HStr::new(ssid), HStr::new(pass));
    let ok = |hr: HRESULT| if hr == 0 { Ok(()) } else { Err(error_text(hr as u32)) };
    unsafe {
        ok(c.f::<PutStr>(7)(c.0, s.0))?;
        ok(c.f::<PutStr>(9)(c.0, w.0))?;
        if let Some(c2) = c.query(&IID_AP2) {
            ok(c2.f::<PutInt>(9)(c2.0, band as i32))?;
        }
        if let (Some(a), Some(c3)) = (auth, c.query(&IID_AP3)) {
            ok(c3.f::<PutInt>(9)(c3.0, a as i32))?;
        }
    }
    let op = winrt::get_obj_with(&m, 10, c.0).ok_or(tr!("Windows doesn't accept these settings."))?;
    if winrt::wait(&op, 15000) { Ok(()) } else { Err(tr!("The settings of the mobile hotspot couldn't be saved.").into()) }
}
fn cap_text(cap: i32) -> &'static str {
    match cap {
        -1 => tr!("To use a mobile hotspot, this PC needs an internet connection by Ethernet, Wi-Fi or mobile data."),
        1 => tr!("Your organization turned off the mobile hotspot."),
        2 => tr!("This PC can't be a mobile hotspot: it has no Wi-Fi adapter that can share a connection."),
        3 => tr!("Your mobile operator doesn't allow sharing this connection."),
        4 => tr!("This edition of Windows has no mobile hotspot."),
        5 => tr!("Your mobile operator needs an app to share this connection."),
        _ => tr!("The mobile hotspot can't be used on this PC."),
    }
}

const H_ON: u32 = 1;
const H_FROM: u32 = 2;
const H_EDIT: u32 = 3;
const H_TIMEOUT: u32 = 4;
const H_REFRESH: u32 = 5;
const H_SHARE: u32 = 6;
struct Hotspot {
    c: Ctx<Hot2>,
}
impl Native for Hotspot {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(h) = g.as_ref() else { return };
        if h.cap != 0 {
            p.para(cap_text(h.cap), p.t.dim);
        }
        let can = h.cap == 0 && !self.c.busy();
        p.native_row(tr!("Mobile hotspot"), tr!("Share your internet connection with other devices"), 0, Ctl::Switch(matches!(h.state, 1 | 3)), can, H_ON);
        p.native_row(tr!("Share my internet connection from"), "", 0, Ctl::Combo(if h.shared.is_empty() { tr!("None").into() } else { h.shared.clone() }), h.state != 1 && !h.from.is_empty(), H_FROM);
        if h.cap != 0 {
            return;
        }
        p.native_row(tr!("Share over"), "", 0, Ctl::Text("Wi-Fi".into()), true, 0);
        p.section(tr!("Properties"));
        p.kv(tr!("Name"), &h.ssid);
        p.kv(tr!("Password"), &h.pass);
        p.kv(tr!("Band"), BANDS[h.band]);
        if let Some(a) = h.auth {
            p.kv(tr!("Security"), SECURITY[a]);
        }
        p.native_row(tr!("Network properties"), tr!("Name, password, band and security"), 0, Ctl::Button(tr!("Edit").into()), can, H_EDIT);
        p.native_row(tr!("QR code"), tr!("Share the hotspot with a phone"), 0, Ctl::Button(tr!("Show").into()), !h.ssid.is_empty() && !h.pass.is_empty(), H_SHARE);
        if let Some(t) = h.timeout {
            p.native_row(tr!("Power saving"), tr!("When no devices are connected, turn off mobile hotspot automatically"), 0, Ctl::Switch(t), can, H_TIMEOUT);
        }
        p.section(tr!("Devices connected"));
        p.native_row(&format!("{} of {}", h.clients.len(), h.max), "", 0, Ctl::Button(tr!("Refresh").into()), true, H_REFRESH);
        for c in &h.clients {
            p.para(c, p.t.text);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(h) = self.c.data.get().clone() else { return };
        let go = |f: fn(bool) -> Done, v: bool| move || mta(move || f(v)).unwrap_or(Ok(()));
        match id {
            H_ON => {
                let on = h.state != 1;
                self.c.run(if on { tr!("Turning the mobile hotspot on...") } else { tr!("Turning the mobile hotspot off...") }, go(hotspot_switch, on));
            }
            H_FROM => {
                if let Some(i) = choose(hwnd, x, y, &h.from, h.from.iter().position(|f| *f == h.shared)) {
                    *SHARED.lock().unwrap() = h.from[i].clone();
                    self.c.run("", || Ok(()));
                }
            }
            H_EDIT => {
                let (mut ssid, mut pass, mut band, mut auth) = (h.ssid, h.pass, h.band, h.auth);
                let bands = if h.bands.is_empty() { vec![h.band] } else { h.bands };
                loop {
                    let mut f = vec![Field::text(tr!("Network name"), &ssid), Field::text(tr!("Network password (at least 8 characters)"), &pass), Field::choice(tr!("Network band"), bands.iter().map(|&b| BANDS[b].to_string()).collect(), bands.iter().position(|&b| b == band).unwrap_or(0))];
                    if let (Some(a), false) = (auth, h.auths.is_empty()) {
                        f.push(Field::choice(tr!("Security type"), h.auths.iter().map(|&b| SECURITY[b].to_string()).collect(), h.auths.iter().position(|&b| b == a).unwrap_or(0)));
                    }
                    let Some(r) = dialogs::form(hwnd, tr!("Edit network info"), "", f, tr!("Save")) else { return };
                    ssid = r[0].text();
                    pass = r[1].text();
                    band = bands.get(r[2].index()).copied().unwrap_or(0);
                    if let Some(v) = r.get(3) {
                        auth = h.auths.get(v.index()).copied();
                    }
                    if ssid.is_empty() || ssid.len() > 32 {
                        dialogs::error(hwnd, tr!("A network name has 1 to 32 characters."));
                    } else if !(8..=63).contains(&pass.len()) || !pass.is_ascii() {
                        dialogs::error(hwnd, tr!("The password must have 8 to 63 letters, numbers or symbols."));
                    } else {
                        break;
                    }
                }
                self.c.run(tr!("Saving..."), move || mta(move || hotspot_configure(&ssid, &pass, band, auth)).unwrap_or(Ok(())));
            }
            H_TIMEOUT => {
                fn set(on: bool) -> Done {
                    let s = winrt::factory(TETHERING, &IID_TETHERING4).ok_or(tr!("This Windows doesn't have this setting."))?;
                    let op = winrt::get_obj(&s, if on { 8 } else { 10 }).ok_or(tr!("The setting wasn't saved."))?;
                    if winrt::wait(&op, 10000) { Ok(()) } else { Err(tr!("The setting wasn't saved.").into()) }
                }
                self.c.run(tr!("Saving..."), go(set, h.timeout != Some(true)));
            }
            H_SHARE => share::show(hwnd, &h.ssid, Some(&h.pass), false),
            H_REFRESH => self.c.run("", || Ok(())),
            _ => {}
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ airplane mode
#[derive(Clone, Default)]
struct Radios {
    airplane: Option<bool>,
    /// kind, name, state (1 on, 2 off, 3 disabled)
    list: Vec<(i32, String, i32)>,
}
fn radio_objects() -> Vec<Com> {
    const IID: GUID = iid("5fb6a12e-67cb-46ae-aae9-65919f86eff4");
    let Some(st) = winrt::factory("Windows.Devices.Radios.Radio", &IID) else { return vec![] };
    winrt::await_obj(winrt::get_obj(&st, 6), 5000).map(|v| winrt::vector_items(&v)).unwrap_or_default()
}
/// The radio manager Windows' own airplane mode switch uses (see quick/radios.rs).
fn radio_manager() -> Option<Com> {
    const CLSID: GUID = iid("581333f6-28db-41be-bc7a-ff201f12f3f6");
    const IID: GUID = iid("db3afbfb-08e6-46c6-aa70-bf9a34c30ab7");
    let mut p: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID, std::ptr::null_mut(), CLSCTX_ALL, &IID, &mut p) };
    (hr == 0 && !p.is_null()).then(|| Com(p))
}
fn radios_read() -> Radios {
    let mut r = Radios::default();
    if let Some(m) = radio_manager() {
        let f: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32, *mut i32) -> HRESULT = unsafe { m.f(5) };
        let (mut on, mut b, mut c) = (0, 0, 0);
        if unsafe { f(m.0, &mut on, &mut b, &mut c) } == 0 {
            r.airplane = Some(on == 0);
        }
    }
    r.list = radio_objects().iter().map(|o| (winrt::get_i32(o, 11).unwrap_or(0), winrt::get_string(o, 10), winrt::get_i32(o, 9).unwrap_or(0))).collect();
    r
}
struct Airplane {
    c: Ctx<Radios>,
}
impl Native for Airplane {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(r) = g.as_ref() else { return };
        match r.airplane {
            Some(on) => p.native_row(tr!("Airplane mode"), tr!("Stop all wireless communication"), 0, Ctl::Switch(on), !self.c.busy(), 1),
            None => p.para(tr!("Windows' radio management isn't available on this PC."), p.t.dim),
        }
        p.section(tr!("Wireless devices"));
        if r.list.is_empty() {
            p.para(tr!("This PC has no wireless devices."), p.t.dim);
        }
        for (i, (kind, name, state)) in r.list.iter().enumerate() {
            let k = match kind {
                1 => "Wi-Fi",
                2 => tr!("Cellular"),
                3 => "Bluetooth",
                4 => tr!("FM radio"),
                _ => name.as_str(),
            };
            p.native_row(k, if *state == 3 { tr!("Turned off by a switch of this PC or by your organization") } else if k != name { name } else { "" }, 0, Ctl::Switch(*state == 1), *state != 3 && !self.c.busy(), ROW + i as u32);
        }
    }
    fn act(&mut self, id: u32, _hwnd: HWND, _x: i32, _y: i32) {
        let Some(r) = self.c.data.get().clone() else { return };
        if id == 1 {
            let on = r.airplane != Some(true);
            self.c.run(tr!("Changing airplane mode..."), move || mta(move || {
                let m = radio_manager().ok_or(tr!("Windows' radio management isn't available."))?;
                let f: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT = unsafe { m.f(6) };
                let hr = unsafe { f(m.0, !on as i32) };
                std::thread::sleep(std::time::Duration::from_secs(1));
                if hr == 0 { Ok(()) } else { Err(error_text(hr as u32)) }
            }).unwrap_or(Ok(())));
        } else if let Some((kind, name, state)) = r.list.get(id.wrapping_sub(ROW) as usize).cloned() {
            self.c.run(tr!("Changing the wireless device..."), move || mta(move || {
                let o = radio_objects().into_iter().find(|o| winrt::get_i32(o, 11) == Some(kind) && winrt::get_string(o, 10) == name).ok_or(tr!("The device is gone."))?;
                let f: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT = unsafe { o.f(6) };
                let mut op: *mut c_void = std::ptr::null_mut();
                let hr = unsafe { f(o.0, if state == 1 { 2 } else { 1 }, &mut op) };
                if hr != 0 || op.is_null() {
                    return Err(error_text(hr as u32));
                }
                if winrt::await_i32(Some(Com(op)), 8000) == Some(1) { Ok(()) } else { Err(tr!("Windows didn't let this app change the device.").into()) }
            }).unwrap_or(Ok(())));
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ proxy
#[derive(Clone, Default)]
struct Proxy {
    flags: u32,
    server: String,
    bypass: String,
    script: String,
    policy: bool,
}
#[repr(C)]
struct ProxyList {
    size: u32,
    conn: *const u16,
    n: u32,
    err: u32,
    opts: *mut ProxyOpt,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct ProxyOpt {
    id: u32,
    v: u64,
}
const _: () = assert!(std::mem::size_of::<ProxyList>() == 32 && std::mem::size_of::<ProxyOpt>() == 16);
const PER_CONNECTION: u32 = 75;

/// The proxy of a VPN or dial-up connection, or of the others (empty name).
fn proxy_read(conn: &str) -> Option<Proxy> {
    let name = wz(conn);
    let name = if conn.is_empty() { std::ptr::null() } else { name.as_ptr() };
    let mut q = None;
    // the flags as the user sees them (10), or the plain ones
    for flags in [10u32, 1] {
        let mut o = [flags, 2, 3, 4].map(|id| ProxyOpt { id, v: 0 });
        let mut l = ProxyList { size: 32, conn: name, n: 4, err: 0, opts: o.as_mut_ptr() };
        let mut n = 32u32;
        if unsafe { InternetQueryOptionW(0, PER_CONNECTION, &mut l as *mut _ as *mut c_void, &mut n) } == 0 {
            continue;
        }
        let take = |v: u64| unsafe {
            if v == 0 {
                return String::new();
            }
            let s = from_ptr(v as *const u16);
            GlobalFree(v as _);
            s
        };
        q = Some(Proxy { flags: o[0].v as u32, server: take(o[1].v), bypass: take(o[2].v), script: take(o[3].v), policy: reg_get_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Policies\\Microsoft\\Windows\\CurrentVersion\\Internet Settings", "ProxySettingsPerUser") == Some(0) });
        break;
    }
    q
}
fn proxy_write(q: &Proxy, conn: &str) -> Done {
    let name = wz(conn);
    let name = if conn.is_empty() { std::ptr::null() } else { name.as_ptr() };
    let (s, b, u) = (wz(&q.server), wz(&q.bypass), wz(&q.script));
    let mut o = [ProxyOpt { id: 1, v: (q.flags | 1) as u64 }, ProxyOpt { id: 2, v: s.as_ptr() as u64 }, ProxyOpt { id: 3, v: b.as_ptr() as u64 }, ProxyOpt { id: 4, v: u.as_ptr() as u64 }];
    let l = ProxyList { size: 32, conn: name, n: 4, err: 0, opts: o.as_mut_ptr() };
    unsafe {
        if InternetSetOptionW(0, PER_CONNECTION, &l as *const _ as *const c_void, 32) == 0 {
            return Err(last_error());
        }
        InternetSetOptionW(0, 39 /*SETTINGS_CHANGED*/, std::ptr::null(), 0);
        InternetSetOptionW(0, 37 /*REFRESH*/, std::ptr::null(), 0);
    }
    Ok(())
}
struct ProxyPage {
    c: Ctx<Option<Proxy>>,
}
impl Native for ProxyPage {
    fn draw(&self, p: &mut Pen) {
        p.para(tr!("Use a proxy server for Ethernet or Wi-Fi connections. These settings don't apply to VPN connections."), p.t.dim);
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(Some(q)) = g.as_ref() else {
            return p.para(tr!("The proxy settings can't be read."), p.t.danger);
        };
        if q.policy {
            p.para(tr!("Your organization set the proxy of this PC for all its users."), p.t.dim);
        }
        let on = !q.policy;
        p.section(tr!("Automatic proxy setup"));
        p.native_row(tr!("Automatically detect settings"), "", 0, Ctl::Switch(q.flags & 8 != 0), on, 1);
        p.native_row(tr!("Use setup script"), if q.flags & 4 != 0 { &q.script } else { tr!("Off") }, 0, Ctl::Button(if q.flags & 4 != 0 { tr!("Edit") } else { tr!("Set up") }.into()), on, 2);
        p.section(tr!("Manual proxy setup"));
        p.native_row(tr!("Use a proxy server"), if q.flags & 2 != 0 { &q.server } else { tr!("Off") }, 0, Ctl::Button(if q.flags & 2 != 0 { tr!("Edit") } else { tr!("Set up") }.into()), on, 3);
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let Some(Some(mut q)) = self.c.data.get().clone() else { return };
        match id {
            1 => q.flags ^= 8,
            2 => loop {
                let f = vec![Field::check(tr!("Use setup script"), q.flags & 4 != 0 || q.script.is_empty()), Field::text(tr!("Script address"), &q.script)];
                let Some(r) = dialogs::form(hwnd, tr!("Edit setup script"), "", f, tr!("Save")) else { return };
                q.script = r[1].text().trim().to_string();
                q.flags = q.flags & !4 | if r[0].bool() { 4 } else { 0 };
                if r[0].bool() && !q.script.contains("://") {
                    dialogs::error(hwnd, tr!("Enter the address of the script, for example http://proxy/proxy.pac"));
                    continue;
                }
                break;
            },
            3 => loop {
                // "http=a:1;https=b:2" stays in one field
                let (addr, port) = match q.server.rsplit_once(':') {
                    Some((a, b)) if !q.server.contains(['=', ';']) && b.parse::<u16>().is_ok() => (a.to_string(), b.to_string()),
                    _ => (q.server.clone(), String::new()),
                };
                let local = q.bypass.split(';').any(|b| b.trim().eq_ignore_ascii_case("<local>"));
                let list: Vec<&str> = q.bypass.split(';').map(str::trim).filter(|b| !b.is_empty() && !b.eq_ignore_ascii_case("<local>")).collect();
                let f = vec![Field::check(tr!("Use a proxy server"), q.flags & 2 != 0 || q.server.is_empty()), Field::text(tr!("Proxy IP address"), &addr), Field::text(tr!("Port"), &port), Field::text(tr!("Don't use the proxy for addresses that start with (separate them with ;)"), &list.join(";")), Field::check(tr!("Don't use the proxy server for local (intranet) addresses"), local)];
                let Some(r) = dialogs::form(hwnd, tr!("Edit proxy server"), "", f, tr!("Save")) else { return };
                let (addr, port) = (r[1].text().trim().to_string(), r[2].text().trim().to_string());
                q.flags = q.flags & !2 | if r[0].bool() { 2 } else { 0 };
                q.server = if port.is_empty() || addr.is_empty() { addr.clone() } else { format!("{addr}:{port}") };
                let mut b: Vec<String> = r[3].text().split([';', ' ']).map(str::trim).filter(|b| !b.is_empty()).map(str::to_string).collect();
                if r[4].bool() {
                    b.push("<local>".into());
                }
                q.bypass = b.join(";");
                if r[0].bool() && (addr.is_empty() || addr.contains(char::is_whitespace)) {
                    dialogs::error(hwnd, tr!("Enter the address of the proxy server."));
                    continue;
                }
                if !port.is_empty() && port.parse::<u16>().ok().filter(|p| *p > 0).is_none() {
                    dialogs::error(hwnd, tr!("The port is a number from 1 to 65535."));
                    q.server = addr;
                    continue;
                }
                break;
            },
            _ => return,
        }
        self.c.run("", move || proxy_write(&q, ""));
    }
    fn replaces(&self) -> bool {
        true
    }
}

struct DirectAccess(bool);
impl Native for DirectAccess {
    // Windows' own row says "set up correctly" on a PC without it
    fn replaces(&self) -> bool {
        !self.0
    }
    fn draw(&self, p: &mut Pen) {
        p.para(if self.0 { tr!("Your organization set up DirectAccess on this PC: it connects by itself when there is internet access.") } else { tr!("DirectAccess isn't set up on this PC. An organization sets it up on the PCs of its domain.") }, p.t.dim);
    }
    fn act(&mut self, _id: u32, _hwnd: HWND, _x: i32, _y: i32) {}
}

// ------------------------------------------------------------------ all adapters
const NET_CLASS: &str = "SYSTEM\\CurrentControlSet\\Control\\Class\\{4D36E972-E325-11CE-BFC1-08002BE10318}";
const NET_CONNECTIONS: &str = "SYSTEM\\CurrentControlSet\\Control\\Network\\{4D36E972-E325-11CE-BFC1-08002BE10318}";

#[derive(Clone, Default)]
struct Param {
    key: String,
    name: String,
    value: String,
    /// (value, text); empty: typed in
    choices: Vec<(String, String)>,
    range: Option<(i64, i64)>,
}
#[derive(Clone, Default)]
struct Nic {
    guid: String,
    name: String,
    desc: String,
    pnp: String,
    /// Subkey of NET_CLASS ("0003").
    class: String,
    maker: String,
    driver: String,
    date: String,
    enabled: bool,
    problem: u32,
    params: Vec<Param>,
    ad: Option<Ad>,
    sent: u64,
    received: u64,
}
/// State of a device: None when it isn't in the PC, else its problem code (0 = works).
fn dev_problem(pnp: &str) -> Option<u32> {
    let mut d = 0u32;
    let (mut st, mut pr) = (0u32, 0u32);
    unsafe {
        if pnp.is_empty() || CM_Locate_DevNodeW(&mut d, wz(pnp).as_ptr(), 0) != 0 || CM_Get_DevNode_Status(&mut st, &mut pr, d, 0) != 0 {
            return None;
        }
    }
    Some(if st & 0x400 /*DN_HAS_PROBLEM*/ != 0 { pr } else { 0 })
}
/// Every visible network adapter in the PC, from its driver key.
fn nic_keys() -> Vec<Nic> {
    let Some(root) = Key::open(HKEY_LOCAL_MACHINE, NET_CLASS, 0) else { return vec![] };
    let mut out = vec![];
    for (sub, _) in root.subkeys() {
        if sub.len() != 4 || !sub.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some(k) = root.sub(&sub) else { continue };
        let guid = k.string("NetCfgInstanceId");
        if guid.is_empty() || k.dword("Characteristics").unwrap_or(0) & 8 /*NCF_HIDDEN*/ != 0 {
            continue;
        }
        let Some(c) = Key::open(HKEY_LOCAL_MACHINE, &format!("{NET_CONNECTIONS}\\{guid}\\Connection"), 0) else { continue };
        let pnp = c.string("PnPInstanceId");
        let Some(problem) = dev_problem(&pnp) else { continue };
        out.push(Nic { guid, name: c.string("Name"), desc: k.string("DriverDesc"), pnp, class: sub, maker: k.string("ProviderName"), driver: k.string("DriverVersion"), date: k.string("DriverDate"), enabled: problem != 22, problem, ..Default::default() });
    }
    out
}
/// The advanced properties the driver declares (Ndi\Params).
fn nic_params(class: &str) -> Vec<Param> {
    let path = format!("{NET_CLASS}\\{class}");
    let (Some(k), Some(ps)) = (Key::open(HKEY_LOCAL_MACHINE, &path, 0), Key::open(HKEY_LOCAL_MACHINE, &format!("{path}\\Ndi\\Params"), 0)) else { return vec![] };
    let mut out = vec![];
    for (key, _) in ps.subkeys() {
        let Some(q) = ps.sub(&key) else { continue };
        let name = q.string("ParamDesc");
        if name.is_empty() || name.starts_with('@') {
            continue;
        }
        let mut v = k.string(&key);
        if v.is_empty() {
            v = q.string("Default");
        }
        let kind = q.string("type").to_lowercase();
        let choices: Vec<(String, String)> = if kind == "enum" { reg_values(HKEY_LOCAL_MACHINE, &format!("{path}\\Ndi\\Params\\{key}\\Enum"), false) } else { vec![] };
        if kind == "enum" && choices.is_empty() {
            continue;
        }
        let num = |n: &str| q.string(n).parse::<i64>().ok();
        let range = if matches!(kind.as_str(), "int" | "long" | "word" | "dword") { num("Min").zip(num("Max")) } else { None };
        // numbers in base 16 and free text (a MAC address): only as the driver says
        if kind != "enum" && range.is_none() || q.string("Base") == "16" {
            continue;
        }
        out.push(Param { key, name, value: v, choices, range });
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}
fn nics_read() -> Vec<Nic> {
    let mut v = nic_keys();
    let ads = ads_read("");
    for n in &mut v {
        n.params = nic_params(&n.class);
        n.ad = ads.iter().find(|a| a.a.id.eq_ignore_ascii_case(&n.guid)).cloned();
        if let Some(i) = n.ad.as_ref().map(|a| if a.index != 0 { a.index } else { a.index6 }).filter(|i| *i != 0) {
            // MIB_IF_ROW2, found by its index
            let mut r = vec![0u64; 1352 / 8];
            let p = r.as_mut_ptr() as *mut u8;
            unsafe {
                *(p.add(8) as *mut u32) = i;
                if GetIfEntry2(p) == 0 {
                    n.received = *(p.add(1208) as *const u64);
                    n.sent = *(p.add(1280) as *const u64);
                }
            }
        }
    }
    v.sort_by_key(|n| (!n.enabled, !n.ad.as_ref().is_some_and(|a| a.a.up), n.name.to_lowercase()));
    v
}

const N_RENAME: u32 = 300;
const N_PARAM: u32 = 400;
struct Nics {
    c: Ctx<Vec<Nic>>,
    open: Option<String>,
}
impl Native for Nics {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        p.section(tr!("Network adapters"));
        for (i, n) in g.as_deref().unwrap_or(&[]).iter().enumerate() {
            let st = match (&n.ad, n.enabled) {
                (_, false) => tr!("Disabled").to_string(),
                (Some(a), _) if a.a.up => a.net.as_ref().map_or(tr!("Connected").into(), |x| x.0.clone()),
                _ if n.problem != 0 => tf!("The device has a problem (code {0})", n.problem),
                _ => tr!("Not connected").into(),
            };
            p.native_row(&n.name, &format!("{}  \u{2022}  {st}", n.desc), 0, Ctl::Button(if n.enabled { tr!("Disable") } else { tr!("Enable") }.into()), !self.c.busy(), ROW + i as u32);
            let open = self.open.as_ref() == Some(&n.guid);
            p.nav_row(if open { tr!("Hide the properties") } else { tr!("Properties") }, "", 1, Hot::Native(V_ROW + i as u32, false));
            if !open {
                continue;
            }
            p.gap(4);
            p.native_row(tr!("Rename this adapter"), "", 1, Ctl::Edit(n.name.clone()), true, N_RENAME);
            if let Some(a) = &n.ad {
                draw_ad(p, a, a.a.kind == "Ethernet");
                p.kv(tr!("Bytes sent"), &fmt_size(n.sent));
                p.kv(tr!("Bytes received"), &fmt_size(n.received));
            }
            p.kv(tr!("Driver"), &format!("{} {} ({})", n.maker, n.driver, n.date));
            if !n.params.is_empty() {
                p.section(tr!("Advanced properties of the driver"));
                p.para(tr!("The adapter restarts when one of these changes: the connection drops for a few seconds."), p.t.dim);
                for (j, q) in n.params.iter().enumerate().take(500) {
                    let shown = q.choices.iter().find(|c| c.0 == q.value).map_or(q.value.clone(), |c| c.1.clone());
                    p.native_row(&q.name, "", 1, if q.choices.is_empty() { Ctl::Edit(shown) } else { Ctl::Combo(shown) }, !self.c.busy(), N_PARAM + j as u32);
                }
            }
        }
        p.section(tr!("More settings"));
        p.nav_row(tr!("Advanced sharing settings"), tr!("Change network discovery and sharing settings"), 0, go("Network/AdvancedSharing"));
        p.nav_row(tr!("Data usage"), "", 0, go("Network/DataUsage"));
        p.nav_row(tr!("Hardware and connection properties"), "", 0, go("Network/HardwareAndConnectionProperties"));
        p.nav_row(tr!("Network reset"), tr!("Reset all network adapters to factory settings"), 0, go("Network/NetworkReset"));
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Network Connections"), tr!("Protocols and services of each adapter, bridges, connection sharing"), 0, Hot::Act(Action::Explorer(format!("::{CLSID_CONNECTIONS}"))));
        p.nav_row(tr!("Internet Options"), "", 0, Hot::Act(Action::Run("control.exe inetcpl.cpl".into())));
        p.nav_row(tr!("Windows Firewall"), "", 0, Hot::Act(Action::Run("mmc.exe wf.msc".into())));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let v = self.c.data.get().clone().unwrap_or_default();
        if id >= V_ROW {
            if let Some(n) = v.get((id - V_ROW) as usize) {
                self.open = if self.open.as_ref() == Some(&n.guid) { None } else { Some(n.guid.clone()) };
            }
            return;
        }
        if id >= ROW {
            let Some(n) = v.get((id - ROW) as usize).cloned() else { return };
            if n.enabled && !dialogs::confirm(hwnd, tr!("Disable adapter"), &tf!("Do you want to disable {0}? Its connection will be cut, and a remote session that uses it too.", n.name)) {
                return;
            }
            return self.c.run(if n.enabled { tr!("Disabling the adapter...") } else { tr!("Enabling the adapter...") }, move || {
                let r = elev(&["adapter", &n.guid, on_off(!n.enabled)]);
                std::thread::sleep(std::time::Duration::from_secs(2));
                r
            });
        }
        let Some(n) = v.iter().find(|n| self.open.as_ref() == Some(&n.guid)).cloned() else { return };
        if id == N_RENAME {
            let Some(s) = dialogs::prompt(hwnd, tr!("Rename this adapter"), tr!("Name"), &n.name).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && *s != n.name) else { return };
            if let Err(e) = nic_name_ok(&s) {
                return dialogs::error(hwnd, &e);
            }
            if v.iter().any(|o| o.guid != n.guid && o.name.eq_ignore_ascii_case(&s)) {
                return dialogs::error(hwnd, tr!("Another adapter has this name."));
            }
            self.c.run(tr!("Renaming the adapter..."), move || elev(&["rename", &n.guid, &s]));
        } else if id >= N_PARAM {
            let Some(q) = n.params.get((id - N_PARAM) as usize).cloned() else { return };
            let new = if q.choices.is_empty() {
                let Some(s) = dialogs::prompt(hwnd, &n.name, &q.name, &q.value).map(|s| s.trim().to_string()) else { return };
                s
            } else {
                let Some(i) = choose(hwnd, x, y, &q.choices.iter().map(|c| c.1.clone()).collect::<Vec<_>>(), q.choices.iter().position(|c| c.0 == q.value)) else { return };
                q.choices[i].0.clone()
            };
            if new == q.value {
                return;
            }
            if let Err(e) = param_ok(&q, &new) {
                return dialogs::error(hwnd, &e);
            }
            self.c.run(tr!("Changing the adapter..."), move || {
                let r = elev(&["param", &n.guid, &q.key, &new]);
                std::thread::sleep(std::time::Duration::from_secs(2));
                r
            });
        } else if let Some(a) = &n.ad {
            act_ad(id, a, hwnd, x, y, &|w, f| self.c.run(w, f));
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
fn nic_name_ok(s: &str) -> Done {
    if s.is_empty() || s.chars().count() > 255 || s.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|', '\t']) {
        return Err(tr!("A name can't have any of these: \\ / : * ? \" < > |").into());
    }
    Ok(())
}
fn param_ok(q: &Param, v: &str) -> Done {
    if !q.choices.is_empty() {
        return if q.choices.iter().any(|c| c.0 == v) { Ok(()) } else { Err(tr!("The driver doesn't have this choice.").into()) };
    }
    match (q.range, v.parse::<i64>()) {
        (Some((lo, hi)), Ok(n)) if (lo..=hi).contains(&n) => Ok(()),
        (Some((lo, hi)), _) => Err(tf!("Enter a number from {0} to {1}.", lo, hi)),
        _ => Err(tr!("This value can't be changed.").into()),
    }
}

struct Hardware {
    c: Ctx<Vec<Ad>>,
}
impl Native for Hardware {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        p.native_row(tr!("Copy all the properties"), "", 0, Ctl::Button(tr!("Copy").into()), true, 1);
        for d in self.c.data.get().as_deref().unwrap_or(&[]) {
            p.section(&d.a.name);
            for (k, v) in ad_props(d).into_iter().skip(1) {
                p.kv(k, &v);
            }
            p.kv("DHCP", if d.dhcp { tr!("Yes") } else { tr!("No") });
        }
    }
    fn act(&mut self, _id: u32, hwnd: HWND, _x: i32, _y: i32) {
        let v = self.c.data.get().clone().unwrap_or_default();
        let t: Vec<String> = v.iter().map(|d| ad_props(d).iter().map(|(k, v)| format!("{k}:\t{}", v.replace('\n', ", "))).collect::<Vec<_>>().join("\r\n")).collect();
        set_clipboard_text(hwnd, &t.join("\r\n\r\n"));
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ advanced sharing
const FW_DISCOVERY: &str = "@FirewallAPI.dll,-32752";
const FW_FILES: &str = "@FirewallAPI.dll,-28502";
const NCD: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\NcdAutoSetup\\Private";
const MSV: &str = "SYSTEM\\CurrentControlSet\\Control\\Lsa\\MSV1_0";
const NTLM_128: u32 = 0x2000_0000;

#[derive(Clone, Default)]
struct Sharing {
    /// (discovery, files) of the private, public and domain profiles; None without the firewall
    fw: [Option<(bool, bool)>; 3],
    current: u32,
    ncd: bool,
    public: bool,
    strong: bool,
    password: Option<bool>,
}
/// NET_FW_PROFILE2 bits, in the order of the page.
const FW_BITS: [u32; 3] = [2, 4, 1];

fn firewall() -> Option<Com> {
    const CLSID: GUID = iid("e2b3c97f-6ae1-41ac-817a-f6f92166d7dd");
    const IID: GUID = iid("98325047-c671-4174-8d81-defcd3f03186");
    let mut p: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID, std::ptr::null_mut(), CLSCTX_ALL, &IID, &mut p) };
    (hr == 0 && !p.is_null()).then(|| Com(p))
}
fn fw_group(f: &Com, bit: u32, group: &str) -> Option<bool> {
    type Is = unsafe extern "system" fn(*mut c_void, i32, *mut u16, *mut i16) -> HRESULT;
    unsafe {
        let b = SysAllocString(wz(group).as_ptr());
        let mut v = 0i16;
        let hr = f.f::<Is>(21)(f.0, bit as i32, b, &mut v);
        SysFreeString(b);
        (hr == 0).then_some(v != 0)
    }
}
/// The guest account (RID 501): its name and flags.
fn guest() -> Option<(String, u32)> {
    unsafe {
        let mut p: *mut UserInfo20 = std::ptr::null_mut();
        let (mut n, mut t) = (0u32, 0u32);
        let e = NetUserEnum(std::ptr::null(), 20, 2 /*normal accounts*/, &mut p, u32::MAX, &mut n, &mut t, std::ptr::null_mut());
        if p.is_null() {
            return None;
        }
        let r = if e == 0 { (0..n as usize).map(|i| &*p.add(i)).find(|u| u.id == 501).map(|u| (from_ptr(u.name), u.flags)) } else { None };
        NetApiBufferFree(p as *mut c_void);
        r
    }
}
fn sharing_read() -> Sharing {
    let mut s = Sharing::default();
    if let Some(f) = firewall() {
        type Get = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;
        let mut c = 0;
        unsafe { f.f::<Get>(7)(f.0, &mut c) };
        s.current = c as u32;
        for (i, bit) in FW_BITS.iter().enumerate() {
            s.fw[i] = fw_group(&f, *bit, FW_DISCOVERY).zip(fw_group(&f, *bit, FW_FILES));
        }
    }
    s.ncd = reg_get_dword(HKEY_LOCAL_MACHINE, NCD, "AutoSetup") != Some(0);
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        s.public = NetShareGetInfo(std::ptr::null(), wz("Public").as_ptr(), 1, &mut p) == 0;
        if !p.is_null() {
            NetApiBufferFree(p);
        }
    }
    s.strong = reg_get_dword(HKEY_LOCAL_MACHINE, MSV, "NtlmMinServerSec").is_none_or(|v| v & NTLM_128 != 0);
    s.password = guest().map(|g| g.1 & 2 /*disabled*/ != 0);
    s
}
const S_NCD: u32 = 10;
const S_PUBLIC: u32 = 11;
const S_CIPHER: u32 = 12;
const S_PASSWORD: u32 = 13;
struct SharingPage {
    c: Ctx<Sharing>,
}
impl Native for SharingPage {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(s) = g.as_ref() else { return };
        for (i, name) in [tr!("Private networks"), tr!("Public networks"), tr!("Domain networks")].iter().enumerate() {
            let now = s.current & FW_BITS[i] != 0;
            if i == 2 && !now {
                continue;
            }
            p.section(&format!("{name}{}", if now { tr!(" (current profile)") } else { "" }));
            let Some((disc, files)) = s.fw[i] else {
                p.para(tr!("Windows Firewall isn't running: its rules can't be read."), p.t.dim);
                continue;
            };
            p.native_row(tr!("Network discovery"), tr!("Your PC can find and be found by other devices on the network"), 0, Ctl::Switch(disc), true, 20 + i as u32 * 2);
            if i == 0 {
                p.native_row(tr!("Set up network connected devices automatically"), "", 1, Ctl::Switch(s.ncd), disc, S_NCD);
            }
            p.native_row(tr!("File and printer sharing"), tr!("Allow others on the network to access shared files and printers on this device"), 0, Ctl::Switch(files), true, 21 + i as u32 * 2);
        }
        p.section(tr!("All networks"));
        p.native_row(tr!("Public folder sharing"), tr!("Allow others on the network to read and write files in the Public folder"), 0, Ctl::Switch(s.public), true, S_PUBLIC);
        p.native_row(tr!("File sharing connections"), tr!("128-bit encryption helps protect the connections. Some devices need 40- or 56-bit encryption."), 0, Ctl::Combo(CIPHERS[!s.strong as usize].into()), true, S_CIPHER);
        if let Some(on) = s.password {
            p.native_row(tr!("Password protected sharing"), tr!("Only allow people with a user account and password on this device to access shared files, printers and the Public folder"), 0, Ctl::Switch(on), true, S_PASSWORD);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(s) = self.c.data.get().clone() else { return };
        match id {
            20..=25 => {
                let (i, files) = (((id - 20) / 2) as usize, id % 2 == 1);
                let Some(f) = s.fw[i] else { return };
                let v = !if files { f.1 } else { f.0 };
                self.c.run(tr!("Changing the firewall rules..."), move || elev(&["firewall", &FW_BITS[i].to_string(), if files { "files" } else { "discovery" }, on_off(v)]));
            }
            S_NCD => self.c.run(tr!("Saving..."), move || elev(&["ncd", on_off(!s.ncd)])),
            S_PUBLIC => {
                if s.public || dialogs::confirm(hwnd, tr!("Public folder sharing"), tr!("Everyone on the network with access to this PC will be able to read, change and delete the files in the Public folder. Do you want to share it?")) {
                    self.c.run(tr!("Changing the Public folder..."), move || elev(&["public", on_off(!s.public)]));
                }
            }
            S_CIPHER => {
                if let Some(i) = choose(hwnd, x, y, &strs(&CIPHERS), Some(!s.strong as usize)) {
                    self.c.run(tr!("Saving..."), move || elev(&["cipher", on_off(i == 0)]));
                }
            }
            S_PASSWORD => {
                let on = s.password != Some(true);
                if on || dialogs::confirm(hwnd, tr!("Password protected sharing"), tr!("Anyone on the network will be able to open what this PC shares, without an account: Windows turns on the Guest account for that. Do you want to turn off password protected sharing?")) {
                    self.c.run(tr!("Changing password protected sharing..."), move || elev(&["password", on_off(on)]));
                }
            }
            _ => {}
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}
const CIPHERS: [&str; 2] = ["128-bit encryption", "40- or 56-bit encryption"];

// ------------------------------------------------------------------ data usage
#[derive(Clone, Default)]
struct UsageData {
    /// Every connection that used data: name, bytes.
    nets: Vec<(String, u64)>,
    name: String,
    sent: u64,
    received: u64,
    /// name, bytes; None when Windows doesn't say
    apps: Option<Vec<(String, u64)>>,
    /// Interface and saved network of the connection, when it can have a limit.
    plan: Option<(GUID, String)>,
    limit: Option<limit::Limit>,
    /// Bytes since the period of the limit started, and when the next one does.
    used: u64,
    next: i64,
    wifi: bool,
}
const PERIODS: [(&str, u64); 3] = [("Last 24 hours", 1), ("Last 7 days", 7), ("Last 30 days", 30)];
/// DataUsage objects have the bytes sent and received first.
fn bytes_of(o: &Com) -> (u64, u64) {
    let get = |slot: usize| {
        let mut v = 0u64;
        let f: unsafe extern "system" fn(*mut c_void, *mut u64) -> HRESULT = unsafe { o.f(slot) };
        if unsafe { f(o.0, &mut v) } == 0 { v } else { 0 }
    };
    (get(6), get(7))
}
fn usage_read(want: &str, period: usize) -> UsageData {
    const IID2: GUID = iid("e2045145-4c9f-400c-9150-7ec7d6e2888a");
    const IID3: GUID = iid("578c2528-4cd9-4161-8045-201cfd5b115c");
    let end = now_filetime() as i64;
    let start = end - PERIODS[period.min(2)].1 as i64 * 86400 * 10_000_000;
    let (all, net) = conn_profiles();
    let mut d = UsageData::default();
    let mut total = vec![];
    let usage = |p: &Com, start: i64| -> Option<(u64, u64)> {
        // GetNetworkUsageAsync(start, end, Total, any roaming and sharing state)
        type Usage2 = unsafe extern "system" fn(*mut c_void, i64, i64, i32, u64, *mut *mut c_void) -> HRESULT;
        let p2 = unsafe { p.query(&IID2) }?;
        let mut op: *mut c_void = std::ptr::null_mut();
        if unsafe { p2.f::<Usage2>(13)(p2.0, start, end, 3, 0, &mut op) } != 0 || op.is_null() {
            return None;
        }
        let v = winrt::await_obj(Some(Com(op)), 10000)?;
        Some(winrt::vector_items(&v).iter().map(bytes_of).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1)))
    };
    for (name, p) in &all {
        if let Some((s, r)) = usage(p, start) {
            total.push((name.clone(), s, r));
        }
    }
    d.nets = total.iter().map(|t| (t.0.clone(), t.1 + t.2)).collect();
    d.nets.sort_by_key(|n| std::cmp::Reverse(n.1));
    d.name = [want, net.as_str()].iter().find(|n| d.nets.iter().any(|x| x.0 == **n)).map(|n| n.to_string()).or_else(|| d.nets.first().map(|n| n.0.clone())).unwrap_or_default();
    if let Some(t) = total.iter().find(|t| t.0 == d.name) {
        (d.sent, d.received) = (t.1, t.2);
    }
    if let Some((_, p)) = all.iter().find(|x| x.0 == d.name) {
        let p2 = unsafe { p.query(&IID2) };
        let is = |slot: usize| p2.as_ref().and_then(|p| winrt::get_bool(p, slot)) == Some(true);
        d.wifi = is(7);
        // the plan of a mobile connection is the operator's
        if let (false, Some(a)) = (is(6), winrt::get_obj(p, 11)) {
            type GetGuid = unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT;
            let mut g = GUID::default();
            if unsafe { a.f::<GetGuid>(10)(a.0, &mut g) } == 0 {
                let name = if d.wifi { d.name.clone() } else { String::new() };
                if let Ok(l) = limit::read(&g, &name) {
                    if let Some(l) = l.as_ref().filter(|l| l.cycle < 3) {
                        let (from, next) = limit::period(l.cycle, limit::day_of(l), crate::calendar::now());
                        d.next = next;
                        d.used = usage(p, (from + 11_644_473_600) * 10_000_000).map_or(0, |u| u.0 + u.1);
                    }
                    (d.plan, d.limit) = (Some((g, name)), l);
                }
            }
        }
    }
    let p3 = all.iter().find(|x| x.0 == d.name).and_then(|x| unsafe { x.1.query(&IID3) });
    if let Some(p) = p3 {
        type Apps = unsafe extern "system" fn(*mut c_void, i64, i64, u64, *mut *mut c_void) -> HRESULT;
        let mut op: *mut c_void = std::ptr::null_mut();
        if unsafe { p.f::<Apps>(6)(p.0, start, end, 0, &mut op) } == 0 && !op.is_null() {
            d.apps = winrt::await_obj(Some(Com(op)), 15000).map(|v| {
                let mut a: Vec<(String, u64)> = vec![];
                for o in winrt::vector_items(&v) {
                    let (s, r) = bytes_of(&o);
                    let name = Some(winrt::get_string(&o, 9)).filter(|n| !n.is_empty()).unwrap_or_else(|| file_name(&winrt::get_string(&o, 8)).to_string());
                    match a.iter_mut().find(|x| x.0 == name) {
                        Some(x) => x.1 += s + r,
                        None if s + r > 0 && !name.is_empty() => a.push((name, s + r)),
                        None => {}
                    }
                }
                a.sort_by_key(|x| std::cmp::Reverse(x.1));
                a
            });
        }
    }
    d
}
struct Usage {
    c: Ctx<UsageData>,
    sel: Arc<Mutex<(String, usize)>>,
}
impl Native for Usage {
    fn draw(&self, p: &mut Pen) {
        if !self.c.head(p) {
            return;
        }
        let g = self.c.data.get();
        let Some(d) = g.as_ref() else { return };
        if d.nets.is_empty() {
            return p.para(tr!("Windows has no data usage for this PC's connections."), p.t.dim);
        }
        let period = self.sel.lock().unwrap().1;
        p.native_row(tr!("Show the usage of"), "", 0, Ctl::Combo(d.name.clone()), true, 1);
        p.native_row(tr!("Period"), "", 0, Ctl::Combo(PERIODS[period].0.into()), true, 2);
        p.section(&format!("{}: {}", d.name, fmt_size(d.sent + d.received)));
        p.kv(tr!("Received"), &fmt_size(d.received));
        p.kv(tr!("Sent"), &fmt_size(d.sent));
        if d.plan.is_some() {
            p.section(tr!("Data limit"));
            match &d.limit {
                None => p.native_row(tr!("No limit"), tr!("Windows warns you when you get near it"), 0, Ctl::Button(tr!("Set limit").into()), !self.c.busy(), 3),
                Some(l) => {
                    let max = l.mb as u64 * 1024 * 1024;
                    let (y, m, day, ..) = crate::calendar::unix_to_local(d.next);
                    let t = match l.cycle {
                        3.. => tr!("The period was set by something else").to_string(),
                        c => tf!("{0} used of {1}  •  {2}% left  •  starts again on {3}-{4}-{5}", fmt_size(d.used), limit::CYCLES[c].to_lowercase(), max.saturating_sub(d.used) * 100 / max.max(1), y, format!("{:02}", m), format!("{:02}", day)),
                    };
                    p.native_row(&tf!("Limit: {0}", fmt_size(max)), &t, 0, Ctl::Button(tr!("Edit").into()), !self.c.busy(), 3);
                    p.native_row(tr!("Remove the limit"), "", 0, Ctl::Button(tr!("Remove").into()), !self.c.busy(), 4);
                }
            }
        }
        p.nav_row(tr!("Metered connection"), tr!("Windows and some apps use less data on a metered network"), 0, go(if d.wifi { "Network/WifiProfiles" } else { "Network/Ethernet" }));
        p.section(tr!("Usage by app"));
        match &d.apps {
            None => p.para(tr!("Windows doesn't give the usage of each app on this PC."), p.t.dim),
            Some(a) if a.is_empty() => p.para(tr!("No app used this connection."), p.t.dim),
            Some(a) => {
                for (n, b) in a.iter().take(200) {
                    p.native_row(n, "", 0, Ctl::Text(fmt_size(*b)), true, 0);
                }
            }
        }
        p.section(tr!("All connections"));
        for (n, b) in &d.nets {
            p.kv(n, &fmt_size(*b));
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(d) = self.c.data.get().clone() else { return };
        if id == 1 {
            let names: Vec<String> = d.nets.iter().map(|n| n.0.clone()).collect();
            let Some(i) = choose(hwnd, x, y, &names, names.iter().position(|n| *n == d.name)) else { return };
            self.sel.lock().unwrap().0 = names[i].clone();
        } else if id == 3 || id == 4 {
            let Some((g, name)) = d.plan else { return };
            let new = if id == 3 {
                let Some(n) = limit::ask(hwnd, &d.name, d.limit.as_ref()) else { return };
                Some(n)
            } else {
                if !dialogs::confirm(hwnd, tr!("Remove the limit"), &tf!("Do you want to remove the data limit of {0}?", d.name)) {
                    return;
                }
                None
            };
            return self.c.run(tr!("Saving the data limit..."), move || {
                let l = new.map(|(mb, cycle, day)| limit::Limit { mb, cycle, start: limit::period(cycle, day, crate::calendar::now()).0 });
                match limit::write(&g, &name, l.as_ref()) {
                    0 => Ok(()),
                    5 => {
                        let (mb, cycle, day) = new.unwrap_or_default();
                        elev(&["datalimit", &guid_text(&g), &name, &mb.to_string(), &cycle.to_string(), &day.to_string()])
                    }
                    e => Err(error_text(e)),
                }
            });
        } else {
            let cur = self.sel.lock().unwrap().1;
            let Some(i) = choose(hwnd, x, y, &PERIODS.map(|p| p.0.to_string()), Some(cur)) else { return };
            self.sel.lock().unwrap().1 = i;
        }
        self.c.run(tr!("Reading the data usage..."), || Ok(()));
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ network reset
struct Reset {
    c: Ctx<()>,
    done: Arc<Mutex<bool>>,
}
impl Native for Reset {
    fn draw(&self, p: &mut Pen) {
        self.c.head(p);
        p.para(tr!("This will remove and then reinstall all your network adapters, and set other networking components back to their original settings. You might need to install other networking software, such as VPN clients or virtual switches, again. Saved IP and DNS settings are lost."), p.t.text);
        p.para(tr!("The PC must restart to finish."), p.t.dim);
        if *self.done.lock().unwrap() {
            p.native_row(tr!("The network was reset"), tr!("Restart the PC to install the adapters again"), 0, Ctl::Button(tr!("Restart now").into()), true, 2);
        } else {
            p.native_row(tr!("Network reset"), "", 0, Ctl::Button(tr!("Reset now").into()), !self.c.busy(), 1);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        if id == 1 && dialogs::confirm(hwnd, tr!("Network reset"), tr!("Do you want to reset the network of this PC? It will have no network until it restarts, and a remote session will be cut.")) {
            let done = self.done.clone();
            self.c.run(tr!("Resetting the network..."), move || {
                elev(&["reset"])?;
                *done.lock().unwrap() = true;
                Ok(())
            });
        } else if id == 2 && dialogs::confirm(hwnd, tr!("Restart"), tr!("Save your work first. Do you want to restart the PC now?")) {
            self.c.run(tr!("Restarting..."), || tool("shutdown.exe", &["/r", "/t", "0"]));
        }
    }
    fn replaces(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ administrator part
/// Every argument is checked again here. An error is shown by this run itself.
pub fn elevated(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match admin(&a) {
        Ok(()) => 0,
        Err(e) => {
            dialogs::error(0, &e);
            1
        }
    }
}
fn flag(s: &str) -> Result<bool, String> {
    match s {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(tr!("Unknown value.").into()),
    }
}
/// The registry form of an adapter's id, checked.
fn adapter_id(s: &str) -> Result<String, String> {
    parse_guid(s).map(|g| guid_text(&g)).ok_or(tr!("Unknown adapter.").into())
}
fn nic_of(guid: &str) -> Result<Nic, String> {
    let id = adapter_id(guid)?;
    nic_keys().into_iter().find(|n| n.guid.eq_ignore_ascii_case(&id)).ok_or(tr!("The adapter is gone.").into())
}
fn admin(a: &[&str]) -> Done {
    match *a {
        ["category", guid, v] => set_category(&parse_guid(guid).ok_or(tr!("Unknown adapter."))?, flag(v)?),
        ["metered", guid, v] => {
            reg_put_dword(&dusm_key(&adapter_id(guid)?), "UserCost", if flag(v)? { 2 } else { 0 })?;
            // the data usage service reads it when it starts
            let _ = tool("net.exe", &["stop", "DusmSvc", "/y"]);
            let _ = tool("net.exe", &["start", "DusmSvc"]);
            Ok(())
        }
        // 0 MB: no limit
        ["datalimit", guid, name, mb, cycle, day] => {
            let g = parse_guid(guid).ok_or(tr!("Unknown adapter."))?;
            let n = |s: &str| s.parse::<u32>().map_err(|_| tr!("Unknown value.").to_string());
            let (mb, cycle, day) = (n(mb)?, n(cycle)? as usize, n(day)?);
            if cycle > 2 || day > 28 || name.encode_utf16().count() > 255 {
                return Err(tr!("Unknown value.").into());
            }
            let l = limit::Limit { mb, cycle, start: limit::period(cycle, day, crate::calendar::now()).0 };
            code(limit::write(&g, name, (mb != 0).then_some(&l)))
        }
        ["ip4", idx, "auto"] => {
            let i = index(idx)?;
            tool("netsh.exe", &["interface", "ipv4", "set", "address", &format!("name={i}"), "source=dhcp"])
        }
        ["ip4", idx, ip, len, gw] => {
            let i = index(idx)?;
            let (ip, n, g) = check_v4(ip, len, gw)?;
            let gw = g.map_or("none".into(), |g| g.to_string());
            // without DHCP there are no DNS servers either: keep the ones in use
            let id = ip_read().into_iter().find(|d| d.index == i).map(|d| d.a.id).ok_or(tr!("The adapter is gone."))?;
            let keep: Vec<Dns> = if dns_read(&id, false).is_empty() {
                let info = sysdata::net_info();
                let used = info.adapters.iter().find(|a| a.id.eq_ignore_ascii_case(&id)).map(|a| a.dns.clone()).unwrap_or_default();
                used.into_iter().filter(|d| d.parse::<Ipv4Addr>().is_ok()).map(|addr| Dns { addr, ..Default::default() }).collect()
            } else {
                vec![]
            };
            tool("netsh.exe", &["interface", "ipv4", "set", "address", &format!("name={i}"), "source=static", &format!("address={ip}"), &format!("mask={}", mask_text(n)), &format!("gateway={gw}")])?;
            if keep.is_empty() { Ok(()) } else { dns_write(&id, false, &keep) }
        }
        ["ip6", idx, "auto"] => {
            let i = index(idx)?;
            remove_v6(i, None)
        }
        ["ip6", idx, ip, len, gw] => {
            let i = index(idx)?;
            let (ip, n, g) = check_v6(ip, len, gw)?;
            remove_v6(i, Some(&ip.to_string()))?;
            let had = ip_read().iter().any(|d| d.index6 == i && d.v6.iter().any(|x| x.0 == ip.to_string() && x.1 == n));
            if !had {
                let _ = tool("netsh.exe", &["interface", "ipv6", "delete", "address", &format!("interface={i}"), &format!("address={ip}")]);
                tool("netsh.exe", &["interface", "ipv6", "add", "address", &format!("interface={i}"), &format!("address={ip}/{n}")])?;
            }
            match g {
                Some(g) => tool("netsh.exe", &["interface", "ipv6", "add", "route", "prefix=::/0", &format!("interface={i}"), &format!("nexthop={g}")]),
                None => Ok(()),
            }
        }
        ["dns", guid, v6, ref rest @ ..] if rest.len() % 4 == 0 => {
            let v6 = flag(v6)?;
            let mut v = vec![];
            for c in rest.chunks_exact(4) {
                let d = Dns { addr: c[0].into(), doh: c[1].parse().map_err(|_| tr!("Unknown value."))?, fallback: flag(c[2])?, template: c[3].into() };
                check_dns(&d, v6)?;
                v.push(d);
            }
            dns_write(guid, v6, &v)
        }
        ["adapter", guid, v] => dev_enable(&nic_of(guid)?.pnp, flag(v)?),
        ["rename", guid, new] => {
            nic_name_ok(new)?;
            let n = nic_of(guid)?;
            tool("netsh.exe", &["interface", "set", "interface", &format!("name={}", n.name), &format!("newname={new}")])
        }
        ["param", guid, key, v] => {
            let n = nic_of(guid)?;
            let q = nic_params(&n.class).into_iter().find(|q| q.key == key).ok_or(tr!("The driver doesn't have this property."))?;
            param_ok(&q, v)?;
            let d: Vec<u8> = wz(v).iter().flat_map(|c| c.to_le_bytes()).collect();
            reg_put(&format!("{NET_CLASS}\\{}", n.class), key, REG_SZ, &d)?;
            if n.enabled {
                // the driver reads it when the adapter starts
                dev_enable(&n.pnp, false)?;
                dev_enable(&n.pnp, true)?;
            }
            Ok(())
        }
        ["randommac", v] => {
            let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
            reg_put(&random_key(&c.1), "RandomMacState", 3 /*REG_BINARY*/, &(flag(v)? as u32).to_le_bytes())
        }
        ["profile", name, what @ ("auto" | "random" | "cost" | "delete"), v] => code(profile_change(name, what, v)),
        ["wifikey", name] => {
            let c = Wlan::open().ok_or(tr!("There is no Wi-Fi adapter."))?;
            let (x, _) = c.xml(name, true).map_err(error_text)?;
            match tag(&x, "keyMaterial") {
                Some(k) if tag(&x, "protected") != Some("true") => share::show(0, &profile_ssid(&x), Some(&unesc(k)), tag(&x, "nonBroadcast") == Some("true")),
                _ => return Err(tr!("Windows doesn't give the security key of this network.").into()),
            }
            Ok(())
        }
        ["vpncost", name @ ("NoCostedNetwork" | "NoRoamingNetwork"), v] => reg_put_dword(VPN_COST, name, flag(v)? as u32),
        ["firewall", bit, group, v] => {
            let bit = FW_BITS.iter().copied().find(|b| b.to_string() == bit).ok_or(tr!("Unknown profile."))?;
            let on = flag(v)?;
            let discovery = group == "discovery";
            let f = firewall().ok_or(tr!("Windows Firewall isn't running."))?;
            type Enable = unsafe extern "system" fn(*mut c_void, i32, *mut u16, i16) -> HRESULT;
            let hr = unsafe {
                let b = SysAllocString(wz(if discovery { FW_DISCOVERY } else { FW_FILES }).as_ptr());
                let hr = f.f::<Enable>(20)(f.0, bit as i32, b, if on { -1 } else { 0 });
                SysFreeString(b);
                hr
            };
            if hr < 0 {
                return Err(error_text(hr as u32));
            }
            if on && discovery {
                // what makes this PC show up on the network (it may be running already)
                for s in ["fdPHost", "FDResPub", "SSDPSRV"] {
                    let _ = tool("net.exe", &["start", s]);
                }
            }
            Ok(())
        }
        ["ncd", v] => reg_put_dword(NCD, "AutoSetup", flag(v)? as u32),
        ["cipher", v] => {
            let on = flag(v)?;
            for n in ["NtlmMinClientSec", "NtlmMinServerSec"] {
                let old = reg_get_dword(HKEY_LOCAL_MACHINE, MSV, n).unwrap_or(0);
                reg_put_dword(MSV, n, if on { old | NTLM_128 } else { old & !NTLM_128 })?;
            }
            Ok(())
        }
        ["public", v] => share_public(flag(v)?),
        ["password", v] => password_sharing(flag(v)?),
        ["reset"] => {
            // these report an error for a single key they can't change
            let _ = tool("netsh.exe", &["winsock", "reset"]);
            let _ = tool("netsh.exe", &["interface", "ipv4", "reset"]);
            let _ = tool("netsh.exe", &["interface", "ipv6", "reset"]);
            tool("netcfg.exe", &["-d"])
        }
        _ => Err(tr!("Unknown change.").into()),
    }
}
fn index(s: &str) -> Result<u32, String> {
    s.parse().ok().filter(|i| *i > 0).ok_or(tr!("Unknown adapter.").into())
}
/// Remove the IPv6 addresses entered by hand (except one) and their gateways.
fn remove_v6(i: u32, keep: Option<&str>) -> Done {
    let Some(d) = ip_read().into_iter().find(|d| d.index6 == i) else { return Err(tr!("The adapter is gone.").into()) };
    let old: Vec<_> = d.v6.iter().filter(|x| x.2).collect();
    if old.is_empty() {
        return Ok(());
    }
    if let Some(a) = sysdata::net_info().adapters.iter().find(|a| a.id.eq_ignore_ascii_case(&d.a.id)) {
        for g in a.gateways.iter().filter(|g| g.contains(':')) {
            let _ = tool("netsh.exe", &["interface", "ipv6", "delete", "route", "prefix=::/0", &format!("interface={i}"), &format!("nexthop={g}")]);
        }
    }
    for x in old.iter().filter(|x| Some(x.0.as_str()) != keep) {
        tool("netsh.exe", &["interface", "ipv6", "delete", "address", &format!("interface={i}"), &format!("address={}", x.0)])?;
    }
    Ok(())
}
fn dev_enable(pnp: &str, on: bool) -> Done {
    let mut d = 0u32;
    let e = unsafe {
        match CM_Locate_DevNodeW(&mut d, wz(pnp).as_ptr(), 0) {
            0 if on => CM_Enable_DevNode(d, 0),
            0 => CM_Disable_DevNode(d, 0x4 | 0x8 /*no veto dialog, stays after a restart*/),
            e => e,
        }
    };
    if e == 0 { Ok(()) } else { Err(if on { tf!("Windows couldn't enable the adapter (configuration manager error {0}).", e) } else { tf!("Windows couldn't disable the adapter (configuration manager error {0}).", e) }) }
}
/// Make the network of an adapter private or public (Network List Manager).
fn set_category(adapter: &GUID, private: bool) -> Done {
    const CLSID: GUID = iid("dcb00c01-570f-4a9b-8d69-199fdba5723b");
    const IID: GUID = iid("dcb00000-570f-4a9b-8d69-199fdba5723b");
    type GetObj = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
    type Next = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT;
    type GetGuid = unsafe extern "system" fn(*mut c_void, *mut GUID) -> HRESULT;
    type SetCategory = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(&CLSID, std::ptr::null_mut(), CLSCTX_ALL, &IID, &mut p);
        if hr != 0 || p.is_null() {
            return Err(error_text(hr as u32));
        }
        let nlm = Com(p);
        // GetNetworkConnections: each has its network and its adapter
        let mut e: *mut c_void = std::ptr::null_mut();
        if nlm.f::<GetObj>(9)(nlm.0, &mut e) != 0 || e.is_null() {
            return Err(tr!("There is no connected network.").into());
        }
        let e = Com(e);
        loop {
            let (mut c, mut n): (*mut c_void, u32) = (std::ptr::null_mut(), 0);
            if e.f::<Next>(8)(e.0, 1, &mut c, &mut n) != 0 || n == 0 || c.is_null() {
                return Err(tr!("This adapter isn't connected to a network.").into());
            }
            let c = Com(c);
            let mut g = GUID::default();
            if c.f::<GetGuid>(12)(c.0, &mut g) != 0 || g != *adapter {
                continue;
            }
            let mut net: *mut c_void = std::ptr::null_mut();
            if c.f::<GetObj>(7)(c.0, &mut net) != 0 || net.is_null() {
                return Err(tr!("This adapter isn't connected to a network.").into());
            }
            let net = Com(net);
            let hr = net.f::<SetCategory>(19)(net.0, private as u32);
            return if hr == 0 { Ok(()) } else { Err(error_text(hr as u32)) };
        }
    }
}
/// Share the Public folder as "Public" for everyone, or stop.
fn share_public(on: bool) -> Done {
    let dir = expand_env("%PUBLIC%");
    let name = wz("Public");
    if !on {
        let e = unsafe { NetShareDel(std::ptr::null(), name.as_ptr(), 0) };
        let _ = tool("icacls.exe", &[&dir, "/remove:g", "*S-1-1-0"]);
        return if e == 2310 /*not shared*/ { Ok(()) } else { code(e) };
    }
    if !is_dir(&dir) {
        return Err(tr!("This PC has no Public folder.").into());
    }
    unsafe {
        let mut sd: *mut c_void = std::ptr::null_mut();
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(wz("D:(A;;FA;;;WD)").as_ptr(), 1, &mut sd, std::ptr::null_mut()) == 0 {
            return Err(last_error());
        }
        let (path, empty) = (wz(&dir), wz(""));
        let s = ShareInfo502 { name: name.as_ptr(), kind: 0, remark: empty.as_ptr(), permissions: 0, max_uses: u32::MAX, uses: 0, path: path.as_ptr(), password: std::ptr::null(), reserved: 0, sd };
        let e = NetShareAdd(std::ptr::null(), 502, &s, std::ptr::null_mut());
        LocalFree(sd as isize);
        code(e)?;
    }
    // people of the network aren't in the folder's own permissions
    tool("icacls.exe", &[&dir, "/grant", "*S-1-1-0:(OI)(CI)M"])
}
/// Off: the Guest account can sign in from the network. On: it can't, and it is disabled.
fn password_sharing(on: bool) -> Done {
    let (name, flags) = guest().ok_or(tr!("This PC has no Guest account."))?;
    let n = wz(&name);
    unsafe {
        let (mut sid, mut cb, mut dom, mut cd, mut kind) = ([0u8; 256], 256u32, [0u16; 256], 256u32, 0u32);
        // "PC\Guest": a PC can have the name of the account
        let pc = wz(&format!("{}\\{name}", expand_env("%COMPUTERNAME%")));
        if LookupAccountNameW(std::ptr::null(), pc.as_ptr(), sid.as_mut_ptr(), &mut cb, dom.as_mut_ptr(), &mut cd, &mut kind) == 0 {
            return Err(last_error());
        }
        let at = LsaAttrs { len: std::mem::size_of::<LsaAttrs>() as u32, root: 0, name: std::ptr::null(), attrs: 0, sd: std::ptr::null(), qos: std::ptr::null() };
        let mut h = 0isize;
        // POLICY_LOOKUP_NAMES | POLICY_CREATE_ACCOUNT | POLICY_VIEW_LOCAL_INFORMATION
        let st = LsaOpenPolicy(std::ptr::null(), &at, 0x800 | 0x10 | 0x1, &mut h);
        if st < 0 {
            return Err(tf!("The security policy can't be opened ({0}).", format!("{:#x}", st)));
        }
        let r = wz("SeDenyNetworkLogonRight");
        let s = LsaString { len: (r.len() as u16 - 1) * 2, max: r.len() as u16 * 2, buf: r.as_ptr() };
        let st = if on { LsaAddAccountRights(h, sid.as_ptr(), &s, 1) } else { LsaRemoveAccountRights(h, sid.as_ptr(), 0, &s, 1) };
        LsaClose(h);
        // removing a right it doesn't have isn't an error
        if st < 0 && (on || st != 0xC000_0034u32 as i32) {
            return Err(tf!("The security policy can't be changed ({0}).", format!("{:#x}", st)));
        }
        let f = if on { flags | 2 } else { flags & !2 };
        code(NetUserSetInfo(std::ptr::null(), n.as_ptr(), 1008, &f, std::ptr::null_mut()))?;
    }
    reg_put_dword("SYSTEM\\CurrentControlSet\\Control\\Lsa", "everyoneincludesanonymous", !on as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_bands() {
        assert_eq!([2_412_000, 2_472_000, 2_484_000, 5_180_000, 5_955_000, 6_415_000].map(band), [Some(("2.4 GHz", 1)), Some(("2.4 GHz", 13)), Some(("2.4 GHz", 14)), Some(("5 GHz", 36)), Some(("6 GHz", 1)), Some(("6 GHz", 93))]);
        assert_eq!(band(0), None);
    }
    #[test]
    fn wifi_profile_names() {
        let x = wifi_xml("Caf\u{e9} & co", 7, 4, "12345678", true, false).unwrap();
        assert_eq!((profile_ssid(&x).as_str(), tag(&x, "useOneX")), ("Caf\u{e9} & co", Some("false")));
    }
    #[test]
    fn vpn_advanced_settings() {
        let mut e = Raw::new(RASENTRY, 0);
        e.put(E_OPTIONS, O_GATEWAY | O_MSCHAP2 | O_ENCRYPT);
        let a = Adv { encryption: 3, pap: true, dns: vec![Ipv4Addr::new(10, 0, 0, 1)], suffix: "corp.example.com".into(), idle: 600, reconnect: true, ..Default::default() };
        adv_put(&mut e, &a);
        assert_eq!(adv_get(&e), a);
        assert_eq!(e.get(E_OPTIONS), O_GATEWAY | O_PAP | O_DNS);
        // EAP keeps its own way to sign in
        vpn_sign(&mut e, 1, 0);
        adv_put(&mut e, &Adv { mschap: true, encryption: 1, ..a });
        assert_eq!((e.get(E_OPTIONS) & (O_AUTH), e.get(E_EAP)), (O_EAP | O_ENCRYPT, 13));
        assert!(parse_dns4("10.0.0.1, 10.0.0.2").is_ok_and(|v| v.len() == 2) && parse_dns4("x").is_err() && parse_dns4("").is_ok());
    }
}
