//! Data-sink subscription to the per-user notification service on Windows 26200.9974.

use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::sync::atomic::{fence, AtomicU32, Ordering};
use std::time::Duration;

type Hr = i32;
const E_NOINTERFACE: Hr = 0x8000_4002u32 as i32;
const E_POINTER: Hr = 0x8000_4003u32 as i32;
const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const CLSID_CONTROLLER: Guid = Guid(0x1ffe_4ffd, 0x25b1, 0x40b1, [0xa1, 0xea, 0xef, 0x63, 0x33, 0x53, 0xbb, 0x4e]);
const IID_CONTROLLER: Guid = Guid(0x2537_d644, 0x8c2f, 0x4449, [0xb8, 0xb6, 0x10, 0x92, 0x88, 0x22, 0x63, 0x0c]);
const IID_DATA_SINK: Guid = Guid(0x13c6_456c, 0xc8eb, 0x4f83, [0x91, 0xb8, 0x9d, 0x42, 0x5f, 0x54, 0x62, 0x10]);
const IID_FILTER_SINK: Guid = Guid(0x2ecb_a535, 0xb4bf, 0x42ed, [0x86, 0xee, 0x93, 0xac, 0x48, 0x80, 0x2d, 0xa9]);

#[repr(C)]
struct Controller {
    vtbl: *const ControllerVtable,
}
#[repr(C)]
struct Unknown {
    vtbl: *const UnknownVtable,
}
#[repr(C)]
struct UnknownVtable {
    query_interface: unsafe extern "system" fn(*mut Unknown, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut Unknown) -> u32,
    release: unsafe extern "system" fn(*mut Unknown) -> u32,
}
#[repr(C)]
struct ControllerVtable {
    query_interface: unsafe extern "system" fn(*mut Controller, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut Controller) -> u32,
    release: unsafe extern "system" fn(*mut Controller) -> u32,
    save_draft: usize,
    register_data_sink: unsafe extern "system" fn(*mut Controller, *mut DataSink, *mut u32, u32) -> Hr,
    register_toast_sink: usize,
    register_filter_sink: unsafe extern "system" fn(*mut Controller, *mut FilterSink, *mut u32) -> Hr,
    register_badge_sink: usize,
    unregister_sink: unsafe extern "system" fn(*mut Controller, u32) -> Hr,
}
#[repr(C)]
struct DataSink {
    vtbl: *const DataSinkVtable,
    references: AtomicU32,
    added: AtomicU32,
    updated: AtomicU32,
    removed: AtomicU32,
}
#[repr(C)]
struct DataSinkVtable {
    query_interface: unsafe extern "system" fn(*mut DataSink, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut DataSink) -> u32,
    release: unsafe extern "system" fn(*mut DataSink) -> u32,
    notifications_added: unsafe extern "system" fn(*mut DataSink, u32, *const c_void, u32) -> Hr,
    notifications_updated: unsafe extern "system" fn(*mut DataSink, u32, *const c_void, u32) -> Hr,
    notifications_deleted: unsafe extern "system" fn(*mut DataSink, u32, *const c_void, u32) -> Hr,
}
#[repr(C)]
struct FilterSink {
    vtbl: *const FilterSinkVtable,
    references: AtomicU32,
}
#[repr(C)]
struct FilterSinkVtable {
    query_interface: unsafe extern "system" fn(*mut FilterSink, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut FilterSink) -> u32,
    release: unsafe extern "system" fn(*mut FilterSink) -> u32,
    should_show: unsafe extern "system" fn(*mut FilterSink, u32, *const c_void, *mut i32) -> Hr,
}
#[repr(C)]
struct Version {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
    sp_major: u16,
    sp_minor: u16,
    suite: u16,
    product: u8,
    reserved: u8,
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> Hr;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, object: *mut *mut c_void) -> Hr;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetVersion(version: *mut Version) -> Hr;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(
        key: isize,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
}

unsafe extern "system" fn query_interface(this: *mut DataSink, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_DATA_SINK {
        return E_NOINTERFACE;
    }
    *out = this.cast();
    add_ref(this);
    0
}
unsafe extern "system" fn add_ref(this: *mut DataSink) -> u32 {
    (*this).references.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(this: *mut DataSink) -> u32 {
    let left = (*this).references.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        fence(Ordering::Acquire);
        drop(Box::from_raw(this));
    }
    left
}
unsafe extern "system" fn added(this: *mut DataSink, _: u32, _: *const c_void, count: u32) -> Hr {
    (*this).added.fetch_add(count, Ordering::Relaxed);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        println!("a toast arrived ({} item(s), {} record bytes)", count, u64::from(count) * 0x180)
    }));
    0
}
unsafe extern "system" fn updated(this: *mut DataSink, _: u32, _: *const c_void, count: u32) -> Hr {
    (*this).updated.fetch_add(count, Ordering::Relaxed);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        println!("toast update ({} item(s), {} record bytes)", count, u64::from(count) * 0x190)
    }));
    0
}
unsafe extern "system" fn deleted(this: *mut DataSink, _: u32, _: *const c_void, count: u32) -> Hr {
    (*this).removed.fetch_add(count, Ordering::Relaxed);
    let _ = catch_unwind(AssertUnwindSafe(|| {
        println!("toast removal ({} item(s), {} record bytes)", count, u64::from(count) * 0x28)
    }));
    0
}
static DATA_SINK_VTABLE: DataSinkVtable = DataSinkVtable {
    query_interface,
    add_ref,
    release,
    notifications_added: added,
    notifications_updated: updated,
    notifications_deleted: deleted,
};
unsafe extern "system" fn filter_query(this: *mut FilterSink, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_FILTER_SINK {
        return E_NOINTERFACE;
    }
    *out = this.cast();
    filter_add_ref(this);
    0
}
unsafe extern "system" fn filter_add_ref(this: *mut FilterSink) -> u32 {
    (*this).references.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn filter_release(this: *mut FilterSink) -> u32 {
    let left = (*this).references.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        fence(Ordering::Acquire);
        drop(Box::from_raw(this));
    }
    left
}
unsafe extern "system" fn filter_should_show(_: *mut FilterSink, _: u32, _: *const c_void, out: *mut i32) -> Hr {
    if out.is_null() {
        return E_POINTER;
    }
    *out = 0;
    0
}
static FILTER_SINK_VTABLE: FilterSinkVtable = FilterSinkVtable {
    query_interface: filter_query,
    add_ref: filter_add_ref,
    release: filter_release,
    should_show: filter_should_show,
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn version() -> Result<(u32, u32), String> {
    let mut v: Version = unsafe { std::mem::zeroed() };
    v.size = std::mem::size_of::<Version>() as u32;
    if unsafe { RtlGetVersion(&mut v) } < 0 {
        return Err("RtlGetVersion failed".into());
    }
    let mut ubr = 0u32;
    let mut size = 4u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion").as_ptr(),
            wide("UBR").as_ptr(),
            0x18,
            null_mut(),
            (&mut ubr as *mut u32).cast(),
            &mut size,
        )
    };
    if result != 0 || size != 4 {
        return Err("cannot read Windows UBR".into());
    }
    Ok((v.build, ubr))
}
struct ComApartment;
impl ComApartment {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), 0) };
        if hr < 0 {
            Err(format!("CoInitializeEx failed: {hr:#x}"))
        } else {
            Ok(Self)
        }
    }
}
impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn serve(seconds: u64, suppress: bool) -> Result<(), String> {
    if !crate::known_build(version()?.0) {
        return Err("notification COM layout unverified on this build".into());
    }
    let _apartment = ComApartment::new()?;
    let mut object = null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_CONTROLLER, null_mut(), 4, &IID_IUNKNOWN, &mut object) };
    if hr < 0 || object.is_null() {
        return Err(format!("notification controller unavailable: {hr:#x}"));
    }
    let unknown = object.cast::<Unknown>();
    let mut queried = null_mut();
    let hr = unsafe { ((*(*unknown).vtbl).query_interface)(unknown, &IID_CONTROLLER, &mut queried) };
    unsafe {
        ((*(*unknown).vtbl).release)(unknown);
    }
    if hr < 0 || queried.is_null() {
        return Err(format!("INotificationController unavailable: {hr:#x}"));
    }
    let controller = queried.cast::<Controller>();
    let sink = Box::into_raw(Box::new(DataSink {
        vtbl: &DATA_SINK_VTABLE,
        references: AtomicU32::new(1),
        added: AtomicU32::new(0),
        updated: AtomicU32::new(0),
        removed: AtomicU32::new(0),
    }));
    let mut cookie = 0u32;
    // Mode zero subscribes to subsequent changes without replaying saved items.
    let hr = unsafe { ((*(*controller).vtbl).register_data_sink)(controller, sink, &mut cookie, 0) };
    if hr < 0 {
        unsafe {
            release(sink);
            ((*(*controller).vtbl).release)(controller);
        }
        return Err(format!("data sink registration failed: {hr:#x}"));
    }
    let mut filter: *mut FilterSink = null_mut();
    let mut filter_cookie = 0u32;
    if suppress {
        filter = Box::into_raw(Box::new(FilterSink {
            vtbl: &FILTER_SINK_VTABLE,
            references: AtomicU32::new(1),
        }));
        let hr = unsafe { ((*(*controller).vtbl).register_filter_sink)(controller, filter, &mut filter_cookie) };
        if hr < 0 {
            unsafe {
                filter_release(filter);
                ((*(*controller).vtbl).unregister_sink)(controller, cookie);
                release(sink);
                ((*(*controller).vtbl).release)(controller);
            }
            return Err(format!("toast filter registration failed: {hr:#x}"));
        }
    }
    println!("listening for {seconds} second(s)");
    std::thread::sleep(Duration::from_secs(seconds));
    let filter_result = if suppress {
        let hr = unsafe { ((*(*controller).vtbl).unregister_sink)(controller, filter_cookie) };
        unsafe {
            filter_release(filter);
        }
        hr
    } else {
        0
    };
    let data_result = unsafe { ((*(*controller).vtbl).unregister_sink)(controller, cookie) };
    let totals = unsafe {
        (
            (*sink).added.load(Ordering::Relaxed),
            (*sink).updated.load(Ordering::Relaxed),
            (*sink).removed.load(Ordering::Relaxed),
        )
    };
    unsafe {
        release(sink);
        ((*(*controller).vtbl).release)(controller);
    }
    println!("counts: {} new, {} updated, {} removed", totals.0, totals.1, totals.2);
    if filter_result < 0 || data_result < 0 {
        Err(format!("UnregisterSink failed: filter={filter_result:#x}, data={data_result:#x}"))
    } else {
        Ok(())
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => {
            let (build, ubr) = version()?;
            println!(
                "Windows {build}.{ubr}; controller subscription: {}",
                if crate::known_build(build) {
                    "available for VM trial"
                } else {
                    "unverified"
                }
            );
            Ok(())
        }
        [serve_arg, seconds_arg, value] | [serve_arg, seconds_arg, value, _] if serve_arg == "serve" && seconds_arg == "--seconds" => {
            let seconds = value.parse::<u64>().map_err(|_| "seconds must be an integer".to_string())?;
            if seconds == 0 || seconds > 3600 {
                return Err("seconds must be from 1 to 3600".into());
            }
            let suppress = args.len() == 4;
            if suppress && args[3] != "--suppress" {
                return Err("expected --suppress after seconds".into());
            }
            serve(seconds, suppress)
        }
        _ => Err("usage: rusty-shell notify [serve --seconds <1..3600> [--suppress]]".into()),
    }
}
