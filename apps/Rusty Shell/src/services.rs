//! Small Win32-backed services for the experimental COM broker.
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;

type Hr = i32;
type Ptr = *mut c_void;
const S_OK: Hr = 0;
const E_POINTER: Hr = 0x8000_4003u32 as Hr;
const E_NOINTERFACE: Hr = 0x8000_4002u32 as Hr;
const E_NOTIMPL: Hr = 0x8000_4001u32 as Hr;
const E_INVALIDARG: Hr = 0x8007_0057u32 as Hr;
const E_FAIL: Hr = 0x8000_4005u32 as Hr;
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_MARSHAL: Guid = Guid(3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_AGILE: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const SID_MONITORS: Guid = Guid(0x47094e3a, 0x0cf2, 0x430f, [0x80, 0x6f, 0xcf, 0x9e, 0x4f, 0x0f, 0x12, 0xdd]);
const IID_MONITORS: Guid = Guid(0x4d4c1e64, 0xe410, 0x4faa, [0xba, 0xfa, 0x59, 0xca, 0x06, 0x9b, 0xfe, 0xc2]);
const IID_MONITOR: Guid = Guid(0x880b26f8, 0x9197, 0x43d0, [0x80, 0x45, 0x87, 0x02, 0xd0, 0xd7, 0x20, 0x00]);
const SID_LAYOUT: Guid = Guid(0xe2304c77, 0xd2a6, 0x43ae, [0x82, 0x40, 0x08, 0x7e, 0x7e, 0x51, 0x0f, 0xe8]);
const IID_LAYOUT: Guid = Guid(0xd770b2ad, 0x8f5e, 0x4b8e, [0xb3, 0xdf, 0xf0, 0x5a, 0x2a, 0xb5, 0x28, 0x7c]);
const SID_APPLICATION_MANAGER: Guid = Guid(0xbf63999f, 0x7411, 0x40da, [0x86, 0x1c, 0xdf, 0x72, 0xc0, 0xff, 0xee, 0x84]);
const SID_PROCESS_LIFETIME: Guid = Guid(0xfd6bd19e, 0xe84f, 0x455b, [0x9f, 0xc9, 0x1b, 0x00, 0x95, 0x3f, 0xca, 0x50]);
const IID_SERVICE_PROVIDER: Guid = Guid(0x6d5140c1, 0x7436, 0x11ce, [0x80, 0x34, 0x00, 0xaa, 0x00, 0x60, 0x09, 0xfa]);
const CLSID_SHELL_SERVICE_HOST: Guid = Guid(0x6b3b8d23, 0xfa8d, 0x40b9, [0x8d, 0xbd, 0xb9, 0x50, 0x33, 0x3e, 0x2c, 0x52]);
const IID_LIFETIME_CONTROL: Guid = Guid(0x69c083b1, 0x7f6f, 0x490d, [0x9d, 0x77, 0xc0, 0x21, 0x9a, 0x95, 0xb2, 0x5d]);
const IID_LIFETIME_STATUS: Guid = Guid(0x2f3eca0f, 0xa0a7, 0x445b, [0x8f, 0x88, 0xf6, 0x26, 0x0a, 0x7d, 0xac, 0x04]);
const SID_LAUNCHER: Guid = Guid(0x6f86e01c, 0xc649, 0x4d61, [0xbe, 0x23, 0xf1, 0x32, 0x2d, 0xde, 0xca, 0x9d]);
const IID_LAUNCHER: Guid = Guid(0xd8d60399, 0xa0f1, 0xf987, [0x55, 0x51, 0x32, 0x1f, 0xd1, 0xb4, 0x98, 0x64]);
const IID_LAUNCHER_CORTANA: Guid = Guid(0x5ef7890f, 0x319b, 0x4259, [0x8d, 0x0f, 0x36, 0xe5, 0xff, 0x09, 0x16, 0xce]);

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct MonitorInfo { size: u32, monitor: Rect, work: Rect, flags: u32 }

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn EnumDisplayMonitors(dc: Ptr, clip: *const Rect, callback: unsafe extern "system" fn(Ptr, Ptr, *const Rect, isize) -> i32,
        data: isize) -> i32;
    fn GetMonitorInfoW(monitor: Ptr, info: *mut MonitorInfo) -> i32;
    fn MonitorFromWindow(window: Ptr, flags: u32) -> Ptr;
    fn MonitorFromPoint(point: Point, flags: u32) -> Ptr;
    fn GetShellWindow() -> Ptr;
    fn GetWindowThreadProcessId(window: Ptr, process: *mut u32) -> u32;
    fn SetForegroundWindow(window: Ptr) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" { fn GetCurrentProcessId() -> u32; }
#[link(name = "shcore", kind = "raw-dylib")]
extern "system" { fn GetDpiForMonitor(monitor: Ptr, kind: u32, x: *mut u32, y: *mut u32) -> Hr; }
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" { fn CoCreateFreeThreadedMarshaler(outer: Ptr, result: *mut Ptr) -> Hr; }
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoCreateInstance(clsid: *const Guid, outer: Ptr, context: u32, iid: *const Guid, result: *mut Ptr) -> Hr;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" { fn RtlGetVersion(version: *mut OsVersion) -> Hr; }
#[repr(C)]
struct OsVersion { size: u32, major: u32, minor: u32, build: u32, platform: u32, csd: [u16; 128] }
fn known_build() -> bool {
    unsafe {
        let mut version = OsVersion { size: std::mem::size_of::<OsVersion>() as u32, major: 0, minor: 0,
            build: 0, platform: 0, csd: [0; 128] };
        RtlGetVersion(&mut version) == 0 && crate::known_build(version.build)
    }
}

#[repr(C)]
struct ManagerVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    count: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    connected_count: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    at: unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> Hr,
    from_handle: unsafe extern "system" fn(Ptr, Ptr, *mut Ptr) -> Hr,
    from_identity: unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> Hr,
    proxy: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    service: unsafe extern "system" fn(Ptr, Ptr, *const Guid, *const Guid, *mut Ptr) -> Hr,
    service_by_identity: unsafe extern "system" fn(Ptr, u32, *const Guid, *const Guid, *mut Ptr) -> Hr,
    service_from_window: unsafe extern "system" fn(Ptr, Ptr, *const Guid, *const Guid, *mut Ptr) -> Hr,
    service_from_point: unsafe extern "system" fn(Ptr, *const c_void, *const Guid, *const Guid, *mut Ptr) -> Hr,
    next: unsafe extern "system" fn(Ptr, u32, Ptr, *mut Ptr) -> Hr,
    array: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    filter: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
}
#[repr(C)]
struct MonitorVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    identity: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    unknown_4: unsafe extern "system" fn(Ptr, Ptr, *mut i32) -> Hr,
    handle: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    connected: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    primary: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    display_type: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    rect: unsafe extern "system" fn(Ptr, *mut Rect) -> Hr,
    orientation: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    work: unsafe extern "system" fn(Ptr, *mut Rect) -> Hr,
    equal: unsafe extern "system" fn(Ptr, Ptr, *mut i32) -> Hr,
    unknown_13: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    dpi: unsafe extern "system" fn(Ptr, *mut u32, *mut u32) -> Hr,
    flags: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
}
#[repr(C)]
struct LayoutVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    register_client: unsafe extern "system" fn(Ptr, u32, Ptr, *mut u32) -> Hr,
    unregister_client: unsafe extern "system" fn(Ptr, u32) -> Hr,
    register_changes: unsafe extern "system" fn(Ptr, u32, Ptr, *mut u32) -> Hr,
    unregister_changes: unsafe extern "system" fn(Ptr, u32) -> Hr,
    outer: unsafe extern "system" fn(Ptr, u32, *mut Rect) -> Hr,
    inner: unsafe extern "system" fn(Ptr, u32, *mut Rect) -> Hr,
    shell_work: unsafe extern "system" fn(Ptr, *mut Rect) -> Hr,
    invalidate: unsafe extern "system" fn(Ptr, u32) -> Hr,
    band_count: unsafe extern "system" fn(Ptr) -> u32,
    band_at: unsafe extern "system" fn(Ptr, usize, *mut Ptr) -> Hr,
}
#[repr(C)]
struct Manager { vt: *const ManagerVt, refs: AtomicU32, marshal: Ptr }
#[repr(C)]
struct Monitor { vt: *const MonitorVt, refs: AtomicU32, marshal: Ptr, handle: Ptr }
#[repr(C)]
struct Layout { vt: *const LayoutVt, refs: AtomicU32, marshal: Ptr, handle: Ptr }
#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct ServiceProviderVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    query_service: unsafe extern "system" fn(Ptr, *const Guid, *const Guid, *mut Ptr) -> Hr,
}
// The local class belongs to sihost, so its QueryService cannot call this class object recursively.
static LIFETIME_PROVIDER: Mutex<usize> = Mutex::new(0);

unsafe fn forward_process_lifetime(iid: *const Guid, out: *mut Ptr) -> Hr {
    *out = null_mut();
    if *iid != IID_LIFETIME_CONTROL && *iid != IID_LIFETIME_STATUS { return E_NOINTERFACE; }
    let mut cached = LIFETIME_PROVIDER.lock().unwrap_or_else(|e| e.into_inner());
    for attempt in 0..2 {
        if *cached == 0 {
            let mut provider: Ptr = null_mut();
            let hr = CoCreateInstance(&CLSID_SHELL_SERVICE_HOST, null_mut(), 4, &IID_SERVICE_PROVIDER, &mut provider);
            if hr < 0 { return hr; }
            *cached = provider as usize; // The cache owns this COM reference.
        }
        let provider = *cached as Ptr;
        let vt = *(provider as *mut *const ServiceProviderVt);
        let hr = ((*vt).query_service)(provider, &SID_PROCESS_LIFETIME, iid, out);
        if hr != 0x8001_0108u32 as Hr && hr != 0x8007_06bau32 as Hr { return hr; }
        if !(*out).is_null() {
            let result_vt = *(*out as *mut *const UnknownVt);
            ((*result_vt).release)(*out);
            *out = null_mut();
        }
        ((*vt).release)(provider);
        *cached = 0;
        if attempt == 1 { return hr; }
    }
    E_FAIL
}

unsafe fn add_ref<T>(this: Ptr) -> u32 {
    let b = &*(this as *mut T as *mut Manager);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe fn release_ref<T>(this: Ptr) -> u32 {
    let b = &*(this as *mut T as *mut Manager);
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let marshal = b.marshal;
        if !marshal.is_null() {
            let vt = *(marshal as *mut *const UnknownVt);
            ((*vt).release)(marshal);
        }
        drop(Box::from_raw(this as *mut T));
    }
    left
}
unsafe extern "system" fn manager_add(this: Ptr) -> u32 { add_ref::<Manager>(this) }
unsafe extern "system" fn manager_release(this: Ptr) -> u32 { release_ref::<Manager>(this) }
unsafe extern "system" fn monitor_add(this: Ptr) -> u32 { add_ref::<Monitor>(this) }
unsafe extern "system" fn monitor_release(this: Ptr) -> u32 { release_ref::<Monitor>(this) }
unsafe extern "system" fn layout_add(this: Ptr) -> u32 { add_ref::<Layout>(this) }
unsafe extern "system" fn layout_release(this: Ptr) -> u32 { release_ref::<Layout>(this) }
unsafe extern "system" fn manager_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid == IID_MARSHAL {
        let b = &*(this as *mut Manager);
        let vt = *(b.marshal as *mut *const UnknownVt);
        return ((*vt).query)(b.marshal, iid, out);
    }
    if *iid != IID_UNKNOWN && *iid != IID_MONITORS && *iid != IID_AGILE { return E_NOINTERFACE; }
    manager_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn monitor_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid == IID_MARSHAL {
        let b = &*(this as *mut Monitor);
        let vt = *(b.marshal as *mut *const UnknownVt);
        return ((*vt).query)(b.marshal, iid, out);
    }
    if *iid != IID_UNKNOWN && *iid != IID_MONITOR && *iid != IID_AGILE { return E_NOINTERFACE; }
    monitor_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn layout_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*(this as *mut Layout);
    if *iid == IID_MARSHAL {
        let vt = *(b.marshal as *mut *const UnknownVt);
        return ((*vt).query)(b.marshal, iid, out);
    }
    if *iid != IID_UNKNOWN && *iid != IID_LAYOUT && *iid != IID_AGILE { return E_NOINTERFACE; }
    layout_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn collect(monitor: Ptr, _: Ptr, _: *const Rect, data: isize) -> i32 {
    let list = &mut *(data as *mut Vec<Ptr>);
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| list.push(monitor))).is_ok() { 1 } else { 0 }
}
fn monitors() -> Result<Vec<Ptr>, Hr> {
    let mut list = Vec::new();
    if unsafe { EnumDisplayMonitors(null_mut(), std::ptr::null(), collect, &mut list as *mut _ as isize) } == 0 {
        Err(E_NOTIMPL)
    } else { Ok(list) }
}
unsafe fn make_monitor(handle: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    if !monitors().unwrap_or_default().contains(&handle) { return E_INVALIDARG; }
    let mut object = Box::new(Monitor { vt: &MONITOR_VT, refs: AtomicU32::new(1), marshal: null_mut(), handle });
    let outer = (&mut *object as *mut Monitor).cast();
    let hr = CoCreateFreeThreadedMarshaler(outer, &mut object.marshal);
    if hr < 0 { return hr; }
    *out = Box::into_raw(object).cast();
    S_OK
}
unsafe fn make_layout(handle: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    let mut object = Box::new(Layout { vt: &LAYOUT_VT, refs: AtomicU32::new(1), marshal: null_mut(), handle });
    let outer = (&mut *object as *mut Layout).cast();
    let hr = CoCreateFreeThreadedMarshaler(outer, &mut object.marshal);
    if hr < 0 { return hr; }
    *out = Box::into_raw(object).cast();
    S_OK
}
unsafe extern "system" fn count(_: Ptr, out: *mut u32) -> Hr {
    if out.is_null() { return E_POINTER; }
    match monitors() { Ok(list) => { *out = list.len() as u32; S_OK }, Err(hr) => hr }
}
unsafe extern "system" fn at(_: Ptr, index: u32, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    match monitors() { Ok(list) => list.get(index as usize).map_or(E_INVALIDARG, |&m| make_monitor(m, out)), Err(hr) => hr }
}
unsafe extern "system" fn from_handle(_: Ptr, monitor: Ptr, out: *mut Ptr) -> Hr { make_monitor(monitor, out) }
unsafe extern "system" fn from_identity(_: Ptr, _: u32, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn empty(out: *mut Ptr) -> Hr { if out.is_null() { E_POINTER } else { *out = null_mut(); E_NOTIMPL } }
unsafe extern "system" fn proxy(_: Ptr, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn service(_: Ptr, monitor: Ptr, sid: *const Guid, iid: *const Guid, out: *mut Ptr) -> Hr {
    if out.is_null() || sid.is_null() || iid.is_null() { return E_POINTER; }
    *out = null_mut();
    let layout = *sid == SID_LAYOUT && *iid == IID_LAYOUT;
    if !layout && (*sid != IID_MONITOR || *iid != IID_MONITOR) { return E_NOINTERFACE; }
    let selected = if monitor.is_null() {
        let Ok(list) = monitors() else { return E_NOTIMPL };
        list.into_iter().find(|&m| {
            let mut mi = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32,
                monitor: Rect::default(), work: Rect::default(), flags: 0 };
            GetMonitorInfoW(m, &mut mi) != 0 && mi.flags & 1 != 0
        }).unwrap_or(null_mut())
    } else { monitor };
    if selected.is_null() { E_NOTIMPL } else if layout { make_layout(selected, out) } else { make_monitor(selected, out) }
}
unsafe extern "system" fn service_by_identity(_: Ptr, _: u32, _: *const Guid, _: *const Guid, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn service_from_window(this: Ptr, window: Ptr, sid: *const Guid, iid: *const Guid, out: *mut Ptr) -> Hr {
    service(this, MonitorFromWindow(window, 2), sid, iid, out)
}
unsafe extern "system" fn service_from_point(this: Ptr, point: *const c_void, sid: *const Guid,
    iid: *const Guid, out: *mut Ptr) -> Hr {
    if point.is_null() { return E_POINTER; }
    service(this, MonitorFromPoint(*(point as *const Point), 2), sid, iid, out)
}
unsafe extern "system" fn next(_: Ptr, _: u32, _: Ptr, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn array(_: Ptr, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn filter(_: Ptr, _: Ptr) -> Hr { E_NOTIMPL }
unsafe fn info(this: Ptr) -> Result<MonitorInfo, Hr> {
    let b = &*(this as *mut Monitor);
    let mut info = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32, monitor: Rect::default(),
        work: Rect::default(), flags: 0 };
    if GetMonitorInfoW(b.handle, &mut info) == 0 { Err(E_INVALIDARG) } else { Ok(info) }
}
unsafe extern "system" fn identity(_: Ptr, out: *mut u32) -> Hr {
    if out.is_null() { E_POINTER } else { *out = 0; E_NOTIMPL }
}
unsafe extern "system" fn unknown_4(_: Ptr, _: Ptr, out: *mut i32) -> Hr {
    if out.is_null() { E_POINTER } else { *out = 0; E_NOTIMPL }
}
unsafe extern "system" fn handle(this: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    let b = &*(this as *mut Monitor);
    *out = b.handle;
    S_OK
}
unsafe extern "system" fn connected(this: Ptr, out: *mut i32) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = i32::from(info(this).is_ok());
    S_OK
}
unsafe extern "system" fn primary(this: Ptr, out: *mut i32) -> Hr {
    if out.is_null() { return E_POINTER; }
    match info(this) { Ok(mi) => { *out = i32::from(mi.flags & 1 != 0); S_OK }, Err(hr) => hr }
}
unsafe extern "system" fn display_type(_: Ptr, out: *mut u32) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = 1;
    S_OK
}
unsafe extern "system" fn rect(this: Ptr, out: *mut Rect) -> Hr {
    if out.is_null() { return E_POINTER; }
    match info(this) { Ok(mi) => { *out = mi.monitor; S_OK }, Err(hr) => hr }
}
unsafe extern "system" fn orientation(_: Ptr, out: *mut u32) -> Hr {
    if out.is_null() { E_POINTER } else { *out = 0; E_NOTIMPL }
}
unsafe extern "system" fn work(this: Ptr, out: *mut Rect) -> Hr {
    if out.is_null() { return E_POINTER; }
    match info(this) { Ok(mi) => { *out = mi.work; S_OK }, Err(hr) => hr }
}
unsafe extern "system" fn equal(this: Ptr, other: Ptr, out: *mut i32) -> Hr {
    if other.is_null() || out.is_null() { return E_POINTER; }
    let a = &*(this as *mut Monitor);
    let vt = *(other as *mut *const MonitorVt);
    let mut handle = null_mut();
    let hr = ((*vt).handle)(other, &mut handle);
    if hr < 0 { return hr; }
    *out = i32::from(a.handle == handle);
    S_OK
}
unsafe extern "system" fn unknown_13(_: Ptr, _: Ptr) -> Hr { E_NOTIMPL }
unsafe extern "system" fn dpi(this: Ptr, x: *mut u32, y: *mut u32) -> Hr {
    if x.is_null() || y.is_null() { return E_POINTER; }
    let b = &*(this as *mut Monitor);
    GetDpiForMonitor(b.handle, 0, x, y)
}
unsafe extern "system" fn flags(_: Ptr, out: *mut u32) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = 0;
    S_OK
}
unsafe extern "system" fn register_client(_: Ptr, _: u32, _: Ptr, cookie: *mut u32) -> Hr {
    if !cookie.is_null() { *cookie = 0; }
    E_NOTIMPL
}
unsafe extern "system" fn unregister_client(_: Ptr, _: u32) -> Hr { E_NOTIMPL }
unsafe extern "system" fn register_changes(_: Ptr, _: u32, _: Ptr, cookie: *mut u32) -> Hr {
    if !cookie.is_null() { *cookie = 0; }
    E_NOTIMPL
}
unsafe extern "system" fn unregister_changes(_: Ptr, _: u32) -> Hr { E_NOTIMPL }
unsafe fn layout_rect(this: Ptr, out: *mut Rect, work: bool) -> Hr {
    if out.is_null() { return E_POINTER; }
    let b = &*(this as *mut Layout);
    let mut mi = MonitorInfo { size: std::mem::size_of::<MonitorInfo>() as u32,
        monitor: Rect::default(), work: Rect::default(), flags: 0 };
    if GetMonitorInfoW(b.handle, &mut mi) == 0 { return E_INVALIDARG; }
    *out = if work { mi.work } else { mi.monitor };
    S_OK
}
unsafe extern "system" fn outer(this: Ptr, _: u32, out: *mut Rect) -> Hr { layout_rect(this, out, false) }
unsafe extern "system" fn inner(this: Ptr, _: u32, out: *mut Rect) -> Hr { layout_rect(this, out, true) }
unsafe extern "system" fn shell_work(this: Ptr, out: *mut Rect) -> Hr { layout_rect(this, out, true) }
unsafe extern "system" fn invalidate(_: Ptr, _: u32) -> Hr { E_NOTIMPL }
unsafe extern "system" fn band_count(_: Ptr) -> u32 { 0 }
unsafe extern "system" fn band_at(_: Ptr, _: usize, out: *mut Ptr) -> Hr { empty(out) }
static MANAGER_VT: ManagerVt = ManagerVt { query: manager_query, add: manager_add, release: manager_release, count,
    connected_count: count, at, from_handle, from_identity, proxy, service, service_by_identity, service_from_window,
    service_from_point, next, array, filter };
static MONITOR_VT: MonitorVt = MonitorVt { query: monitor_query, add: monitor_add, release: monitor_release,
    identity, unknown_4, handle, connected, primary, display_type, rect, orientation, work, equal, unknown_13, dpi, flags };
static LAYOUT_VT: LayoutVt = LayoutVt { query: layout_query, add: layout_add, release: layout_release,
    register_client, unregister_client, register_changes, unregister_changes, outer, inner, shell_work,
    invalidate, band_count, band_at };

// Only the desktop switch used by outside clients is offered here. Other slots preserve the 26200 vtable shape.
#[repr(C)]
struct ApplicationManagerVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    switch_shell: unsafe extern "system" fn(Ptr) -> Hr,
    foreground: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    forget: unsafe extern "system" fn(Ptr, *const u16) -> Hr,
    forget_host: unsafe extern "system" fn(Ptr, *const u16, u64) -> Hr,
    set_pos: unsafe extern "system" fn(Ptr, Ptr, Ptr, u32, *mut Ptr) -> Hr,
    activate: unsafe extern "system" fn(Ptr, Ptr, u32) -> Hr,
    forget_package: unsafe extern "system" fn(Ptr, *const u16) -> Hr,
    set_window: unsafe extern "system" fn(Ptr, Ptr, u32) -> Hr,
    refresh: unsafe extern "system" fn(Ptr) -> Hr,
    switch_desktop: unsafe extern "system" fn(Ptr, *const Point, u32) -> Hr,
    switch_monitor: unsafe extern "system" fn(Ptr, Ptr, u32) -> Hr,
    new_process: unsafe extern "system" fn(Ptr, *const u16, Ptr) -> Hr,
    restricted: unsafe extern "system" fn(Ptr) -> Hr,
    delayed: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    clear_foreground: unsafe extern "system" fn(Ptr) -> Hr,
}
#[repr(C)]
struct ApplicationManager { vt: *const ApplicationManagerVt, refs: AtomicU32, marshal: Ptr }
unsafe extern "system" fn app_add(this: Ptr) -> u32 { add_ref::<ApplicationManager>(this) }
unsafe extern "system" fn app_release(this: Ptr) -> u32 { release_ref::<ApplicationManager>(this) }
unsafe extern "system" fn app_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*(this as *mut ApplicationManager);
    if *iid == IID_MARSHAL {
        let vt = *(b.marshal as *mut *const UnknownVt);
        return ((*vt).query)(b.marshal, iid, out);
    }
    if *iid != IID_UNKNOWN && *iid != IID_AGILE && *iid != SID_APPLICATION_MANAGER { return E_NOINTERFACE; }
    app_add(this);
    *out = this;
    S_OK
}
unsafe fn own_shell_window() -> Result<Ptr, Hr> {
    let window = GetShellWindow();
    if window.is_null() { return Err(E_FAIL); }
    let mut owner = 0;
    if GetWindowThreadProcessId(window, &mut owner) == 0 || owner != GetCurrentProcessId() { return Err(E_FAIL); }
    Ok(window)
}
unsafe extern "system" fn app_switch_shell(_: Ptr) -> Hr {
    match own_shell_window() { Ok(window) if SetForegroundWindow(window) != 0 => S_OK, _ => E_FAIL }
}
unsafe extern "system" fn app_foreground(_: Ptr, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn app_forget(_: Ptr, _: *const u16) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_forget_host(_: Ptr, _: *const u16, _: u64) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_set_pos(_: Ptr, _: Ptr, _: Ptr, _: u32, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn app_activate(_: Ptr, _: Ptr, _: u32) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_forget_package(_: Ptr, _: *const u16) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_set_window(_: Ptr, _: Ptr, _: u32) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_refresh(_: Ptr) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_switch_desktop(_: Ptr, _: *const Point, option: u32) -> Hr {
    // Options 1, 5 and 0x20 are used by outside desktop clients on build 26200.
    if option != 1 && option != 5 && option != 0x20 { return E_INVALIDARG; }
    app_switch_shell(null_mut())
}
unsafe extern "system" fn app_switch_monitor(_: Ptr, monitor: Ptr, option: u32) -> Hr {
    if monitor.is_null() { return E_POINTER; }
    if option != 1 && option != 5 && option != 0x20 { return E_INVALIDARG; }
    app_switch_shell(null_mut())
}
unsafe extern "system" fn app_new_process(_: Ptr, _: *const u16, _: Ptr) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_restricted(_: Ptr) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_delayed(_: Ptr, _: Ptr) -> Hr { E_NOTIMPL }
unsafe extern "system" fn app_clear_foreground(_: Ptr) -> Hr { E_NOTIMPL }
static APPLICATION_MANAGER_VT: ApplicationManagerVt = ApplicationManagerVt {
    query: app_query, add: app_add, release: app_release, switch_shell: app_switch_shell, foreground: app_foreground,
    forget: app_forget, forget_host: app_forget_host, set_pos: app_set_pos, activate: app_activate,
    forget_package: app_forget_package, set_window: app_set_window, refresh: app_refresh, switch_desktop: app_switch_desktop,
    switch_monitor: app_switch_monitor, new_process: app_new_process, restricted: app_restricted, delayed: app_delayed,
    clear_foreground: app_clear_foreground,
};

pub enum LauncherRequest {
    Show { method: u32, flags: u32 },
    Dismiss { method: u32 },
    Press { show: u32, dismiss: u32 },
    Foreground,
}
static LAUNCHER_HANDLER: Mutex<Option<fn(LauncherRequest) -> Hr>> = Mutex::new(None);
static LAUNCHER_VISIBLE: AtomicBool = AtomicBool::new(false);

pub fn set_launcher_handler(handler: fn(LauncherRequest) -> Hr) {
    *LAUNCHER_HANDLER.lock().unwrap_or_else(|e| e.into_inner()) = Some(handler);
}
pub fn set_launcher_visible(visible: bool) { LAUNCHER_VISIBLE.store(visible, Ordering::Release); }

fn launcher_dispatch(request: LauncherRequest) -> Hr {
    let handler = *LAUNCHER_HANDLER.lock().unwrap_or_else(|e| e.into_inner());
    match handler {
        Some(handler) => std::panic::catch_unwind(|| handler(request)).unwrap_or(E_FAIL),
        None => E_FAIL,
    }
}

#[repr(C)]
struct LauncherVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    show: unsafe extern "system" fn(Ptr, u32, u32) -> Hr,
    dismiss: unsafe extern "system" fn(Ptr, u32) -> Hr,
    dismiss_alt: unsafe extern "system" fn(Ptr, u32) -> Hr,
    dismiss_sync: unsafe extern "system" fn(Ptr) -> Hr,
    visible: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    press: unsafe extern "system" fn(Ptr, u32, u32) -> Hr,
    foreground: unsafe extern "system" fn(Ptr) -> Hr,
    connect_monitor: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    get_monitor: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    first_sign_done: unsafe extern "system" fn(Ptr) -> Hr,
    prelaunch: unsafe extern "system" fn(Ptr) -> Hr,
}
#[repr(C)]
struct LauncherCortanaVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
    anchor: unsafe extern "system" fn(Ptr, Rect, Rect) -> Hr,
    show: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    hide: unsafe extern "system" fn(Ptr) -> Hr,
    toggle: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    visible: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    monitor: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    reset: unsafe extern "system" fn(Ptr) -> Hr,
}
#[repr(C)]
struct Launcher { vt: *const LauncherVt, cortana_vt: *const LauncherCortanaVt, refs: AtomicU32 }
unsafe fn launcher_base(this: Ptr) -> *mut Launcher {
    let direct = *(this as *mut *const LauncherVt) == &LAUNCHER_VT;
    if direct { this.cast() } else { (this as *mut u8).sub(std::mem::size_of::<*const LauncherVt>()).cast() }
}
unsafe extern "system" fn launcher_add(this: Ptr) -> u32 {
    let b = &*launcher_base(this);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn launcher_release(this: Ptr) -> u32 {
    let base = launcher_base(this);
    let b = &*base;
    let remaining = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(base)); }
    remaining
}
unsafe extern "system" fn launcher_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let base = launcher_base(this);
    if *iid == IID_LAUNCHER_CORTANA {
        *out = (&mut (*base).cortana_vt as *mut *const LauncherCortanaVt).cast();
    } else if *iid == IID_LAUNCHER || *iid == IID_UNKNOWN {
        *out = base.cast();
    } else { return E_NOINTERFACE; }
    launcher_add(base.cast());
    S_OK
}
unsafe extern "system" fn launcher_show(_: Ptr, method: u32, flags: u32) -> Hr {
    launcher_dispatch(LauncherRequest::Show { method, flags })
}
unsafe extern "system" fn launcher_dismiss(_: Ptr, method: u32) -> Hr {
    launcher_dispatch(LauncherRequest::Dismiss { method })
}
unsafe extern "system" fn launcher_dismiss_sync(_: Ptr) -> Hr {
    launcher_dispatch(LauncherRequest::Dismiss { method: 0 })
}
unsafe extern "system" fn launcher_visible(_: Ptr, out: *mut i32) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = i32::from(LAUNCHER_VISIBLE.load(Ordering::Acquire));
    S_OK
}
unsafe extern "system" fn launcher_press(_: Ptr, show: u32, dismiss: u32) -> Hr {
    launcher_dispatch(LauncherRequest::Press { show, dismiss })
}
unsafe extern "system" fn launcher_foreground(_: Ptr) -> Hr { launcher_dispatch(LauncherRequest::Foreground) }
unsafe extern "system" fn launcher_connect_monitor(_: Ptr, monitor: Ptr) -> Hr {
    if monitor.is_null() { E_POINTER } else { S_OK }
}
unsafe extern "system" fn launcher_get_monitor(_: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    let Ok(window) = own_shell_window() else { *out = null_mut(); return E_FAIL; };
    make_monitor(MonitorFromWindow(window, 2), out)
}
unsafe extern "system" fn launcher_noop(_: Ptr) -> Hr { S_OK }
unsafe extern "system" fn launcher_anchor(_: Ptr, _: Rect, _: Rect) -> Hr { S_OK }
unsafe extern "system" fn launcher_cortana_show(_: Ptr, _: Ptr) -> Hr { E_FAIL }
unsafe extern "system" fn launcher_cortana_hide(_: Ptr) -> Hr { S_OK }
unsafe extern "system" fn launcher_cortana_toggle(_: Ptr, _: Ptr) -> Hr { E_FAIL }
unsafe extern "system" fn launcher_cortana_monitor(_: Ptr, out: *mut Ptr) -> Hr { empty(out) }
unsafe extern "system" fn launcher_cortana_reset(_: Ptr) -> Hr { S_OK }
static LAUNCHER_VT: LauncherVt = LauncherVt { query: launcher_query, add: launcher_add, release: launcher_release,
    show: launcher_show, dismiss: launcher_dismiss, dismiss_alt: launcher_dismiss, dismiss_sync: launcher_dismiss_sync,
    visible: launcher_visible, press: launcher_press, foreground: launcher_foreground,
    connect_monitor: launcher_connect_monitor, get_monitor: launcher_get_monitor,
    first_sign_done: launcher_noop, prelaunch: launcher_noop };
static LAUNCHER_CORTANA_VT: LauncherCortanaVt = LauncherCortanaVt { query: launcher_query, add: launcher_add,
    release: launcher_release, anchor: launcher_anchor, show: launcher_cortana_show, hide: launcher_cortana_hide,
    toggle: launcher_cortana_toggle, visible: launcher_visible, monitor: launcher_cortana_monitor,
    reset: launcher_cortana_reset };

pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut *mut c_void) -> Option<Hr> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    let service = &*(sid as *const Guid);
    if *service != SID_MONITORS && *service != SID_LAYOUT && *service != SID_APPLICATION_MANAGER
        && *service != SID_PROCESS_LIFETIME && *service != SID_LAUNCHER { return None; }
    *out = null_mut();
    if !known_build() { return Some(E_NOTIMPL); }
    let requested = &*(iid as *const Guid);
    if *service == SID_PROCESS_LIFETIME { return Some(forward_process_lifetime(requested, out)); }
    if *service == SID_LAUNCHER {
        if *requested != IID_LAUNCHER && *requested != IID_LAUNCHER_CORTANA && *requested != IID_UNKNOWN {
            return Some(E_NOINTERFACE);
        }
        let object = Box::into_raw(Box::new(Launcher { vt: &LAUNCHER_VT, cortana_vt: &LAUNCHER_CORTANA_VT,
            refs: AtomicU32::new(1) }));
        let hr = launcher_query(object.cast(), iid as *const Guid, out);
        launcher_release(object.cast());
        return Some(hr);
    }
    if *service == SID_APPLICATION_MANAGER {
        if *requested != SID_APPLICATION_MANAGER && *requested != IID_UNKNOWN && *requested != IID_AGILE {
            return Some(E_NOINTERFACE);
        }
        let mut object = Box::new(ApplicationManager { vt: &APPLICATION_MANAGER_VT, refs: AtomicU32::new(1), marshal: null_mut() });
        let outer = (&mut *object as *mut ApplicationManager).cast();
        let init = CoCreateFreeThreadedMarshaler(outer, &mut object.marshal);
        if init < 0 { return Some(init); }
        let object = Box::into_raw(object);
        let hr = app_query(object.cast(), iid as *const Guid, out);
        app_release(object.cast());
        return Some(hr);
    }
    if *service == SID_LAYOUT { return Some(self::service(null_mut(), null_mut(), service, requested, out)); }
    if *requested != IID_MONITORS && *requested != IID_UNKNOWN && *requested != IID_AGILE { return Some(E_NOINTERFACE); }
    let mut object = Box::new(Manager { vt: &MANAGER_VT, refs: AtomicU32::new(1), marshal: null_mut() });
    let outer = (&mut *object as *mut Manager).cast();
    let init = CoCreateFreeThreadedMarshaler(outer, &mut object.marshal);
    if init < 0 { return Some(init); }
    let object = Box::into_raw(object);
    let hr = manager_query(object.cast(), iid as *const Guid, out);
    manager_release(object.cast());
    Some(hr)
}
