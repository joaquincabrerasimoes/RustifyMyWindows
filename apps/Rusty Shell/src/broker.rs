//! Three local COM class objects for an experimental shell session.
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::fmt;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Hr = i32;
type Ptr = *mut c_void;
const S_OK: Hr = 0;
const E_NOINTERFACE: Hr = 0x8000_4002u32 as Hr;
const E_POINTER: Hr = 0x8000_4003u32 as Hr;
const E_NOTIMPL: Hr = 0x8000_4001u32 as Hr;
const E_INVALIDARG: Hr = 0x8007_0057u32 as Hr;
const CLASS_E_NOAGGREGATION: Hr = 0x8004_0110u32 as Hr;
const CLSCTX_LOCAL_SERVER: u32 = 4;
const REGCLS_MULTIPLEUSE_AGILE_SUSPENDED: u32 = 0x05;
const COINIT_MULTITHREADED: u32 = 0;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Guid(u32, u16, u16, [u8; 8]);
impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}-{:04X}-{:04X}-", self.0, self.1, self.2)?;
        for b in &self.3[..2] { write!(f, "{b:02X}")?; }
        write!(f, "-")?;
        for b in &self.3[2..] { write!(f, "{b:02X}")?; }
        Ok(())
    }
}
const IUNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IMARSHAL: Guid = Guid(3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const ICLASSFACTORY: Guid = Guid(1, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IAGILEOBJECT: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const ISERVICEPROVIDER: Guid = Guid(0x6d5140c1, 0x7436, 0x11ce, [0x80, 0x34, 0, 0xaa, 0, 0x60, 0x09, 0xfa]);
const IPROFFERSERVICE: Guid = Guid(0xcb728b20, 0xf786, 0x11ce, [0x92, 0xad, 0, 0xaa, 0, 0xa7, 0x4c, 0xd0]);
const IIMMERSIVESHELLBROKER: Guid = Guid(0x9767060c, 0x9476, 0x42e2, [0x8f, 0x7b, 0x2f, 0x10, 0xfd, 0x13, 0x76, 0x5c]);
const CLSID_SHELL: Guid = Guid(0xc2f03a33, 0x21f5, 0x47fa, [0xb4, 0xbb, 0x15, 0x63, 0x62, 0xa2, 0xf2, 0x39]);
const CLSID_BROKER: Guid = Guid(0x228826af, 0x02e1, 0x4226, [0xa9, 0xe0, 0x99, 0xa8, 0x55, 0xe4, 0x55, 0xa6]);
const CLSID_BROKER_ALIAS: Guid = Guid(0x59614133, 0xbfb4, 0x4906, [0x90, 0xaf, 0xc4, 0x4f, 0x15, 0x16, 0x7f, 0x1a]);

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: Ptr, mode: u32) -> Hr;
    fn CoUninitialize();
    fn CoInitializeSecurity(descriptor: Ptr, services: i32, auth_services: Ptr, reserved: Ptr,
        authentication: u32, impersonation: u32, auth_list: Ptr, capabilities: u32, reserved2: Ptr) -> Hr;
    fn CoCreateFreeThreadedMarshaler(outer: Ptr, result: *mut Ptr) -> Hr;
    fn CoRegisterClassObject(class: *const Guid, factory: Ptr, context: u32, flags: u32, cookie: *mut u32) -> Hr;
    fn CoRevokeClassObject(cookie: u32) -> Hr;
    fn CoResumeClassObjects() -> Hr;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl: *const u16, revision: u32, descriptor: *mut Ptr,
        size: *mut u32) -> i32;
    fn MakeAbsoluteSD(relative: Ptr, absolute: Ptr, absolute_size: *mut u32, dacl: Ptr, dacl_size: *mut u32,
        sacl: Ptr, sacl_size: *mut u32, owner: Ptr, owner_size: *mut u32, group: Ptr, group_size: *mut u32) -> i32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Ptr;
    fn GetWindowThreadProcessId(window: Ptr, process: *mut u32) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn OpenProcess(access: u32, inherit: i32, process: u32) -> Ptr;
    fn QueryFullProcessImageNameW(process: Ptr, flags: u32, name: *mut u16, size: *mut u32) -> i32;
    fn CloseHandle(handle: Ptr) -> i32;
    fn LocalFree(handle: Ptr) -> Ptr;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(key: Ptr, subkey: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: Ptr, size: *mut u32) -> i32;
}

#[repr(C)]
struct UnknownVt {
    query_interface: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add_ref: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct FactoryVt {
    base: UnknownVt,
    create_instance: unsafe extern "system" fn(Ptr, Ptr, *const Guid, *mut Ptr) -> Hr,
    lock_server: unsafe extern "system" fn(Ptr, i32) -> Hr,
}
#[repr(C)]
struct ProviderVt {
    base: UnknownVt,
    query_service: unsafe extern "system" fn(Ptr, *const Guid, *const Guid, *mut Ptr) -> Hr,
}
#[repr(C)]
struct ProfferVt {
    base: UnknownVt,
    proffer_service: unsafe extern "system" fn(Ptr, *const Guid, Ptr, *mut u32) -> Hr,
    revoke_service: unsafe extern "system" fn(Ptr, u32) -> Hr,
}
#[repr(C)]
struct BrokerVt {
    base: UnknownVt,
    get_light_dismiss: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_input_host: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_application_view: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_suspend: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_settings: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_share: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_devices: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_search: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    create_data_package: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    get_broker: unsafe extern "system" fn(Ptr, *const Guid, *const Guid, *mut Ptr) -> Hr,
    get_broker_ids: unsafe extern "system" fn(Ptr, *mut u32, *mut *mut Guid) -> Hr,
}
#[repr(C)]
struct Face<T> {
    vt: *const T,
    owner: *mut Object,
}
#[repr(C)]
struct Object {
    provider: Face<ProviderVt>,
    broker: Face<BrokerVt>,
    proffer: Face<ProfferVt>,
    refs: AtomicU32,
    marshal: Ptr,
    kind: Kind,
}
struct ServiceEntry { sid: Guid, cookie: u32, provider: usize }
#[repr(u8)]
#[derive(Clone, Copy)]
enum Kind { Shell, Broker }
#[repr(C)]
struct Factory {
    vt: *const FactoryVt,
    refs: AtomicU32,
    kind: Kind,
}

static CLASS_REQUESTS: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
static SERVICE_REQUESTS: AtomicU64 = AtomicU64::new(0);
static BROKER_REQUESTS: AtomicU64 = AtomicU64::new(0);
static LOCKS: AtomicU32 = AtomicU32::new(0);
static REGISTERED_SERVICES: Mutex<Vec<ServiceEntry>> = Mutex::new(Vec::new());
static NEXT_COOKIE: AtomicU32 = AtomicU32::new(1);
static UNANSWERED_SERVICES: Mutex<BTreeMap<(Guid, Guid), u64>> = Mutex::new(BTreeMap::new());
static UNANSWERED_BROKERS: Mutex<BTreeMap<(Guid, Guid), u64>> = Mutex::new(BTreeMap::new());
static UNANSWERED_FIXED: [AtomicU64; 9] = [const { AtomicU64::new(0) }; 9];
fn count_unanswered(map: &Mutex<BTreeMap<(Guid, Guid), u64>>, id: Guid, iid: Guid) {
    let mut counts = map.lock().unwrap_or_else(|e| e.into_inner());
    *counts.entry((id, iid)).or_default() += 1;
}
unsafe fn object(this: Ptr) -> *mut Object { (*(this as *mut Face<ProviderVt>)).owner }
unsafe fn answer_ours(sid: *const Guid, iid: *const Guid, out: *mut Ptr) -> Option<Hr> {
    for answer in [crate::services::answer_service, crate::dialogs::answer_service,
        crate::input::answer_service, crate::winman::answer_service,
        crate::modal::answer_service, crate::minor::answer_service, crate::switching::answer_service] {
        if let Some(hr) = answer(sid.cast(), iid.cast(), out) { return Some(hr); }
    }
    None
}
unsafe extern "system" fn obj_qi(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if out.is_null() || iid.is_null() { return E_POINTER; }
    *out = null_mut();
    let o = object(this);
    let target = if *iid == IUNKNOWN || *iid == IAGILEOBJECT || (*o).kind as u8 == Kind::Shell as u8 && *iid == ISERVICEPROVIDER {
        &mut (*o).provider as *mut _ as Ptr
    } else if (*o).kind as u8 == Kind::Shell as u8 && *iid == IPROFFERSERVICE {
        &mut (*o).proffer as *mut _ as Ptr
    } else if (*o).kind as u8 == Kind::Broker as u8 && *iid == IIMMERSIVESHELLBROKER {
        &mut (*o).broker as *mut _ as Ptr
    } else if *iid == IMARSHAL {
        let marshal = (*o).marshal;
        let vt = *(marshal as *mut *const UnknownVt);
        return ((*vt).query_interface)(marshal, iid, out);
    } else { return E_NOINTERFACE; };
    (*o).refs.fetch_add(1, Ordering::Relaxed);
    *out = target;
    S_OK
}
unsafe extern "system" fn obj_add(this: Ptr) -> u32 {
    (*object(this)).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn obj_release(this: Ptr) -> u32 {
    let o = object(this);
    let remaining = (*o).refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let marshal = (*o).marshal;
        let vt = *(marshal as *mut *const UnknownVt);
        ((*vt).release)(marshal);
        drop(Box::from_raw(o));
    }
    remaining
}
unsafe extern "system" fn query_service(this: Ptr, sid: *const Guid, iid: *const Guid, out: *mut Ptr) -> Hr {
    if sid.is_null() || iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    SERVICE_REQUESTS.fetch_add(1, Ordering::Relaxed);
    if *sid == IPROFFERSERVICE {
        let hr = obj_qi(this, iid, out);
        if hr == E_NOINTERFACE { count_unanswered(&UNANSWERED_SERVICES, *sid, *iid); }
        return hr;
    }
    if let Some(hr) = answer_ours(sid, iid, out) {
        if hr == E_NOTIMPL || hr == E_NOINTERFACE { count_unanswered(&UNANSWERED_SERVICES, *sid, *iid); }
        return hr;
    }
    let found = {
        let list = REGISTERED_SERVICES.lock().unwrap_or_else(|e| e.into_inner());
        let provider = list.iter().find(|e| e.sid == *sid).map(|e| e.provider as Ptr);
        if let Some(provider) = provider {
            let vt = *(provider as *mut *const ProviderVt);
            ((*vt).base.add_ref)(provider);
        }
        provider
    };
    let Some(provider) = found else {
        count_unanswered(&UNANSWERED_SERVICES, *sid, *iid);
        return E_NOTIMPL;
    };
    let vt = *(provider as *mut *const ProviderVt);
    let hr = ((*vt).query_service)(provider, sid, iid, out);
    ((*vt).base.release)(provider);
    if hr == E_NOTIMPL || hr == E_NOINTERFACE { count_unanswered(&UNANSWERED_SERVICES, *sid, *iid); }
    hr
}
unsafe extern "system" fn proffer_service(_this: Ptr, sid: *const Guid, provider: Ptr, cookie: *mut u32) -> Hr {
    if sid.is_null() || provider.is_null() || cookie.is_null() { return E_POINTER; }
    *cookie = 0;
    let vt = *(provider as *mut *const ProviderVt);
    let mut agile: Ptr = null_mut();
    let hr = ((*vt).base.query_interface)(provider, &IAGILEOBJECT, &mut agile);
    if hr < 0 { return hr; }
    let agile_vt = *(agile as *mut *const UnknownVt);
    ((*agile_vt).release)(agile);
    let mut list = REGISTERED_SERVICES.lock().unwrap_or_else(|e| e.into_inner());
    let id = NEXT_COOKIE.fetch_add(1, Ordering::Relaxed);
    if id == 0 { return E_INVALIDARG; }
    ((*vt).base.add_ref)(provider);
    list.push(ServiceEntry { sid: *sid, cookie: id, provider: provider as usize });
    *cookie = id;
    S_OK
}
unsafe extern "system" fn revoke_service(_this: Ptr, cookie: u32) -> Hr {
    let entry = {
        let mut list = REGISTERED_SERVICES.lock().unwrap_or_else(|e| e.into_inner());
        list.iter().position(|e| e.cookie == cookie).map(|i| list.remove(i))
    };
    let Some(entry) = entry else { return E_INVALIDARG };
    let provider = entry.provider as Ptr;
    let vt = *(provider as *mut *const ProviderVt);
    ((*vt).base.release)(provider);
    S_OK
}
unsafe fn no_fixed(slot: usize, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    BROKER_REQUESTS.fetch_add(1, Ordering::Relaxed);
    UNANSWERED_FIXED[slot - 3].fetch_add(1, Ordering::Relaxed);
    E_NOTIMPL
}
macro_rules! fixed_slot {
    ($name:ident, $slot:expr) => {
        unsafe extern "system" fn $name(_this: Ptr, out: *mut Ptr) -> Hr { no_fixed($slot, out) }
    };
}
fixed_slot!(fixed_3, 3);
fixed_slot!(fixed_4, 4);
fixed_slot!(fixed_5, 5);
fixed_slot!(fixed_6, 6);
fixed_slot!(fixed_7, 7);
fixed_slot!(fixed_8, 8);
fixed_slot!(fixed_9, 9);
fixed_slot!(fixed_10, 10);
fixed_slot!(fixed_11, 11);
unsafe extern "system" fn get_broker(_this: Ptr, sid: *const Guid, iid: *const Guid, out: *mut Ptr) -> Hr {
    if sid.is_null() || iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    BROKER_REQUESTS.fetch_add(1, Ordering::Relaxed);
    let id_bytes = &*(sid as *const [u8; 16]);
    let iid_bytes = &*(iid as *const [u8; 16]);
    if let Some(hr) = crate::appmodel::answer_broker(id_bytes, iid_bytes, out) {
        if hr == E_NOTIMPL || hr == E_NOINTERFACE { count_unanswered(&UNANSWERED_BROKERS, *sid, *iid); }
        return hr;
    }
    if let Some(hr) = crate::minor::answer_broker(sid.cast(), iid.cast(), out) {
        if hr == E_NOTIMPL || hr == E_NOINTERFACE { count_unanswered(&UNANSWERED_BROKERS, *sid, *iid); }
        return hr;
    }
    if let Some(hr) = answer_ours(sid, iid, out) {
        if hr == E_NOTIMPL || hr == E_NOINTERFACE { count_unanswered(&UNANSWERED_BROKERS, *sid, *iid); }
        return hr;
    }
    count_unanswered(&UNANSWERED_BROKERS, *sid, *iid);
    E_NOTIMPL
}
unsafe extern "system" fn broker_ids(_this: Ptr, count: *mut u32, ids: *mut *mut Guid) -> Hr {
    if count.is_null() || ids.is_null() { return E_POINTER; }
    *count = 0;
    *ids = null_mut();
    S_OK
}
static PROVIDER_VT: ProviderVt = ProviderVt {
    base: UnknownVt { query_interface: obj_qi, add_ref: obj_add, release: obj_release }, query_service,
};
static PROFFER_VT: ProfferVt = ProfferVt {
    base: UnknownVt { query_interface: obj_qi, add_ref: obj_add, release: obj_release },
    proffer_service, revoke_service,
};
static BROKER_VT: BrokerVt = BrokerVt {
    base: UnknownVt { query_interface: obj_qi, add_ref: obj_add, release: obj_release },
    get_light_dismiss: fixed_3, get_input_host: fixed_4, get_application_view: fixed_5,
    get_suspend: fixed_6, get_settings: fixed_7, get_share: fixed_8, get_devices: fixed_9,
    get_search: fixed_10, create_data_package: fixed_11, get_broker, get_broker_ids: broker_ids,
};
unsafe fn make_object(kind: Kind) -> Result<Ptr, Hr> {
    let mut b = Box::new(Object {
        provider: Face { vt: &PROVIDER_VT, owner: null_mut() },
        broker: Face { vt: &BROKER_VT, owner: null_mut() },
        proffer: Face { vt: &PROFFER_VT, owner: null_mut() },
        refs: AtomicU32::new(1), marshal: null_mut(), kind,
    });
    let p: *mut Object = &mut *b;
    b.provider.owner = p;
    b.broker.owner = p;
    b.proffer.owner = p;
    let controlling = &mut b.provider as *mut _ as Ptr;
    let hr = CoCreateFreeThreadedMarshaler(controlling, &mut b.marshal);
    if hr < 0 { return Err(hr); }
    let _ = Box::into_raw(b);
    Ok(controlling)
}
unsafe extern "system" fn factory_qi(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IUNKNOWN && *iid != ICLASSFACTORY && *iid != IAGILEOBJECT { return E_NOINTERFACE; }
    factory_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn factory_add(this: Ptr) -> u32 {
    (*(this as *mut Factory)).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn factory_release(this: Ptr) -> u32 {
    let f = this as *mut Factory;
    let remaining = (*f).refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(f));
    }
    remaining
}
unsafe extern "system" fn create_instance(this: Ptr, outer: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if !outer.is_null() { return CLASS_E_NOAGGREGATION; }
    let f = &*(this as *mut Factory);
    let kind = f.kind;
    CLASS_REQUESTS[kind as usize].fetch_add(1, Ordering::Relaxed);
    let instance = match make_object(kind) { Ok(p) => p, Err(hr) => return hr };
    let vt = *(instance as *mut *const UnknownVt);
    let hr = ((*vt).query_interface)(instance, iid, out);
    ((*vt).release)(instance);
    hr
}
unsafe extern "system" fn lock_server(_this: Ptr, lock: i32) -> Hr {
    if lock != 0 { LOCKS.fetch_add(1, Ordering::Relaxed); }
    else { let _ = LOCKS.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)); }
    S_OK
}
static FACTORY_VT: FactoryVt = FactoryVt {
    base: UnknownVt { query_interface: factory_qi, add_ref: factory_add, release: factory_release },
    create_instance, lock_server,
};
fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
fn supported_build() -> bool {
    let path = wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let mut build = [0u16; 24];
    let mut build_size = (build.len() * 2) as u32;
    let root = 0x8000_0002usize as Ptr;
    let a = unsafe {
        RegGetValueW(root, path.as_ptr(), wide("CurrentBuildNumber").as_ptr(), 2,
            null_mut(), build.as_mut_ptr() as Ptr, &mut build_size)
    };
    let version = String::from_utf16_lossy(&build[..(build_size as usize / 2).min(build.len())]);
    a == 0 && version.trim_end_matches('\0').parse().is_ok_and(crate::known_build)
}
fn reg_value(path: &str, value: &str) -> Option<String> {
    let mut data = [0u16; 512];
    let mut size = (data.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            0x8000_0000usize as Ptr, wide(path).as_ptr(), wide(value).as_ptr(), 0x06,
            null_mut(), data.as_mut_ptr() as Ptr, &mut size,
        )
    };
    if r != 0 { return None; }
    Some(String::from_utf16_lossy(&data[..(size as usize / 2).min(data.len())]).trim_end_matches('\0').to_string())
}
fn shell_owner() -> Option<(u32, String)> {
    unsafe {
        let window = GetShellWindow();
        if window.is_null() { return None; }
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0 { return None; }
        let process = OpenProcess(0x1000, 0, pid);
        if process.is_null() { return Some((pid, "process path unavailable".into())); }
        let mut name = [0u16; 1024];
        let mut size = name.len() as u32;
        let path = if QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut size) != 0 {
            String::from_utf16_lossy(&name[..size as usize])
        } else { "process path unavailable".into() };
        CloseHandle(process);
        Some((pid, path))
    }
}
fn describe_class(name: &str, clsid: &str) {
    let root = format!(r"CLSID\{clsid}");
    println!("{name}: LocalServer32={:?}, AppID={:?}", reg_value(&format!(r"{root}\LocalServer32"), ""), reg_value(&root, "AppID"));
    if let Some(appid) = reg_value(&root, "AppID") {
        println!("{name}: RunAs={:?}", reg_value(&format!(r"AppID\{appid}"), "RunAs"));
    }
}
pub fn com_security() -> Result<(), String> {
    // COM needs an absolute descriptor and local access for app containers.
    let sddl = wide("O:BAG:BAD:(A;;0x3;;;PS)(A;;0x3;;;AC)(A;;0x3;;;SY)(A;;0x3;;;BA)");
    let mut relative: Ptr = null_mut();
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), 1, &mut relative, null_mut()) } == 0 {
        return Err("ConvertStringSecurityDescriptorToSecurityDescriptorW failed".into());
    }
    let result = unsafe {
        let mut sizes = [0u32; 5];
        MakeAbsoluteSD(relative, null_mut(), sizes.as_mut_ptr().add(0), null_mut(), sizes.as_mut_ptr().add(1),
            null_mut(), sizes.as_mut_ptr().add(2), null_mut(), sizes.as_mut_ptr().add(3), null_mut(), sizes.as_mut_ptr().add(4));
        let mut parts: [Vec<usize>; 5] = std::array::from_fn(|i| {
            vec![0; (sizes[i] as usize + std::mem::size_of::<usize>() - 1) / std::mem::size_of::<usize>()]
        });
        let mut pointer = |i: usize| if sizes[i] == 0 { null_mut() } else { parts[i].as_mut_ptr().cast() };
        let [absolute, dacl, sacl, owner, group]: [Ptr; 5] = [pointer(0), pointer(1), pointer(2), pointer(3), pointer(4)];
        if absolute.is_null() || MakeAbsoluteSD(relative, absolute, sizes.as_mut_ptr().add(0), dacl, sizes.as_mut_ptr().add(1),
            sacl, sizes.as_mut_ptr().add(2), owner, sizes.as_mut_ptr().add(3), group, sizes.as_mut_ptr().add(4)) == 0 {
            Err("MakeAbsoluteSD failed".to_string())
        } else {
            let hr = CoInitializeSecurity(absolute, -1, null_mut(), null_mut(), 0, 2, null_mut(), 0, null_mut());
            if hr < 0 { Err(format!("CoInitializeSecurity: 0x{:08X}", hr as u32)) } else { Ok(()) }
        }
    };
    unsafe { LocalFree(relative); }
    result
}
struct Apartment;
impl Apartment {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
        if hr < 0 { Err(format!("CoInitializeEx: 0x{:08X}", hr as u32)) } else { Ok(Self) }
    }
}
impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize() } } }
struct Registration { cookie: u32, factory: Ptr }
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            CoRevokeClassObject(self.cookie);
            factory_release(self.factory);
        }
    }
}
fn clear_services() {
    let old = {
        let mut list = REGISTERED_SERVICES.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *list)
    };
    for entry in old {
        unsafe {
            let provider = entry.provider as Ptr;
            let vt = *(provider as *mut *const ProviderVt);
            ((*vt).base.release)(provider);
        }
    }
}
struct ClearServices;
impl Drop for ClearServices { fn drop(&mut self) { clear_services(); } }
fn register(class: &Guid, kind: Kind) -> Result<Registration, String> {
    let factory = Box::into_raw(Box::new(Factory { vt: &FACTORY_VT, refs: AtomicU32::new(1), kind })) as Ptr;
    let mut cookie = 0;
    let hr = unsafe { CoRegisterClassObject(class, factory, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE_AGILE_SUSPENDED, &mut cookie) };
    if hr < 0 {
        unsafe { factory_release(factory); }
        return Err(format!("CoRegisterClassObject: 0x{:08X}", hr as u32));
    }
    Ok(Registration { cookie, factory })
}
/// Answers what apps ask of the shell, until `serve` ends; COM's security was set there.
pub fn host() -> Result<(), String> {
    let _apartment = Apartment::new()?;
    let _clear_services = ClearServices;
    let _shell = register(&CLSID_SHELL, Kind::Shell)?;
    let _broker = register(&CLSID_BROKER, Kind::Broker)?;
    let _broker_alias = register(&CLSID_BROKER_ALIAS, Kind::Broker)?;
    let hr = unsafe { CoResumeClassObjects() };
    if hr < 0 { return Err(format!("CoResumeClassObjects: 0x{:08X}", hr as u32)); }
    while !crate::serve::stopping() { std::thread::sleep(Duration::from_millis(500)); }
    Ok(())
}
pub fn run(args: &[String]) -> Result<(), String> {
    println!("known build 26200: {}", supported_build());
    println!("desktop shell HWND owner: {:?}", shell_owner());
    describe_class("immersive shell", "{C2F03A33-21F5-47FA-B4BB-156362A2F239}");
    describe_class("immersive broker", "{228826AF-02E1-4226-A9E0-99A855E455A6}");
    describe_class("immersive broker alias", "{59614133-BFB4-4906-90AF-C44F15167F1A}");
    if args.is_empty() { return Ok(()); }
    if args.len() != 3 || args[0] != "serve" || args[1] != "--seconds" { return Err("broker serve --seconds 1..300".into()); }
    let seconds: u64 = args[2].parse().map_err(|_| "seconds must be an integer")?;
    if !(1..=300).contains(&seconds) { return Err("seconds must be 1..300".into()); }
    if !supported_build() { return Err("unknown Windows build; refusing private COM registration".into()); }
    if let Some((pid, _)) = shell_owner() {
        if pid != unsafe { GetCurrentProcessId() } { return Err("another process owns the shell window".into()); }
    }
    let _apartment = Apartment::new()?;
    com_security()?;
    let _clear_services = ClearServices;
    let _shell = register(&CLSID_SHELL, Kind::Shell)?;
    let _broker = register(&CLSID_BROKER, Kind::Broker)?;
    let _broker_alias = register(&CLSID_BROKER_ALIAS, Kind::Broker)?;
    let hr = unsafe { CoResumeClassObjects() };
    if hr < 0 { return Err(format!("CoResumeClassObjects: 0x{:08X}", hr as u32)); }
    let until = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < until { std::thread::sleep(Duration::from_millis(100)); }
    println!("class requests: shell={} broker={}; service queries={}; broker queries={}; locks={}",
        CLASS_REQUESTS[0].load(Ordering::Relaxed), CLASS_REQUESTS[1].load(Ordering::Relaxed),
        SERVICE_REQUESTS.load(Ordering::Relaxed), BROKER_REQUESTS.load(Ordering::Relaxed), LOCKS.load(Ordering::Relaxed));
    for ((sid, iid), count) in UNANSWERED_SERVICES.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        println!("unanswered service {sid} / {iid}: {count}");
    }
    for ((sid, iid), count) in UNANSWERED_BROKERS.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        println!("unanswered broker ID {sid} / {iid}: {count}");
    }
    for (index, count) in UNANSWERED_FIXED.iter().enumerate() {
        println!("unanswered broker slot {}: {}", index + 3, count.load(Ordering::Relaxed));
    }
    Ok(())
}
