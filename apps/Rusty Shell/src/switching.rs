//! Apps opened by their id through the shell (`shell:AppsFolder\<id>` in `ShellExecuteEx`, so Start, pins, the Run box
//! and other programs): Windows' launcher hands the id to the shell, which goes to the app's window or starts it. The
//! activation manager of Windows does both, so this only passes the request on.
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};

type Hr = i32;
type Ptr = *mut c_void;
const S_OK: Hr = 0;
const E_NOTIMPL: Hr = 0x8000_4001u32 as Hr;
const E_NOINTERFACE: Hr = 0x8000_4002u32 as Hr;
const E_POINTER: Hr = 0x8000_4003u32 as Hr;
const NO_ERRORS: u32 = 2;
const NO_SPLASH: u32 = 4;
/// "Run as administrator" of a packaged desktop app: Windows asks the user, as always.
const ELEVATE: u32 = 1 << 29;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_MARSHAL: Guid = Guid(3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_AGILE: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const SID_SWITCH: Guid = Guid(0x9c33c4ab, 0xbc91, 0x4a79, [0xbf, 0x47, 0x7c, 0x90, 0xce, 0xbc, 0x3a, 0xa3]);
const IID_SWITCH: Guid = Guid(0x53b23e1b, 0x25e2, 0x4886, [0x9f, 0xb6, 0x74, 0x4b, 0x8f, 0x15, 0x57, 0x1c]);
const CLSID_ACTIVATION: Guid = Guid(0x45ba127d, 0x10a8, 0x46ea, [0x8a, 0xb7, 0x56, 0xea, 0x90, 0x78, 0x94, 0x3c]);
const IID_ACTIVATION: Guid = Guid(0x2e941141, 0x7f97, 0x4756, [0xba, 0x1d, 0x9d, 0xec, 0xde, 0x89, 0x4a, 0x3d]);

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoCreateFreeThreadedMarshaler(outer: Ptr, result: *mut Ptr) -> Hr;
    fn CoCreateInstance(class: *const Guid, outer: Ptr, context: u32, iid: *const Guid, out: *mut Ptr) -> Hr;
    fn CoAllowSetForegroundWindow(object: Ptr, reserved: Ptr) -> Hr;
}

#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct ActivationVt {
    base: UnknownVt,
    activate: unsafe extern "system" fn(Ptr, *const u16, *const u16, u32, *mut u32) -> Hr,
}
/// What the launcher says about the switch (only the start of it is used).
#[repr(C)]
struct Options {
    monitor: Ptr,
    preference: u32,
    activation: u32,
}
#[repr(C)]
struct SwitchVt {
    base: UnknownVt,
    by_id: unsafe extern "system" fn(Ptr, *const u16, *const u16, *const u16, *const Options) -> Hr,
    to_app: unsafe extern "system" fn(Ptr, Ptr, *const Options) -> Hr,
    initial_rect: unsafe extern "system" fn(Ptr, Ptr, *const u16, u32, *mut [i32; 4]) -> Hr,
    delayed: unsafe extern "system" fn(Ptr, Ptr, Ptr, Ptr) -> Hr,
    relaunch: unsafe extern "system" fn(Ptr, Ptr, Ptr) -> Hr,
}
#[repr(C)]
struct Switch {
    vt: *const SwitchVt,
    refs: AtomicU32,
    marshal: Ptr,
}

unsafe extern "system" fn query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let object = &*(this as *mut Switch);
    if *iid == IID_MARSHAL {
        let vt = *(object.marshal as *mut *const UnknownVt);
        return ((*vt).query)(object.marshal, iid, out);
    }
    if *iid != IID_UNKNOWN && *iid != IID_AGILE && *iid != IID_SWITCH { return E_NOINTERFACE; }
    add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn add(this: Ptr) -> u32 { (*(this as *mut Switch)).refs.fetch_add(1, Ordering::Relaxed) + 1 }
unsafe extern "system" fn release(this: Ptr) -> u32 {
    let object = this as *mut Switch;
    let remaining = (*object).refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let marshal = (*object).marshal;
        if !marshal.is_null() {
            let vt = *(marshal as *mut *const UnknownVt);
            ((*vt).release)(marshal);
        }
        drop(Box::from_raw(object));
    }
    remaining
}
unsafe extern "system" fn by_id(_: Ptr, app: *const u16, arguments: *const u16, _tile: *const u16, options: *const Options) -> Hr {
    if app.is_null() { return E_POINTER; }
    let flags = if options.is_null() { 0 } else { (*options).activation & (NO_ERRORS | NO_SPLASH | ELEVATE) };
    let mut manager: Ptr = null_mut();
    let hr = CoCreateInstance(&CLSID_ACTIVATION, null_mut(), 0x17, &IID_ACTIVATION, &mut manager);
    if hr < 0 { eprintln!("switch: activation manager: {hr:#010x}"); return hr; }
    CoAllowSetForegroundWindow(manager, null_mut());
    let vt = *(manager as *mut *const ActivationVt);
    let mut pid = 0;
    let hr = ((*vt).activate)(manager, app, arguments, flags, &mut pid);
    ((*vt).base.release)(manager);
    if hr < 0 { eprintln!("switch: activation: {hr:#010x}"); }
    hr
}
unsafe extern "system" fn to_app(_: Ptr, _: Ptr, _: *const Options) -> Hr { E_NOTIMPL }
unsafe extern "system" fn initial_rect(_: Ptr, _: Ptr, _: *const u16, _: u32, out: *mut [i32; 4]) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = [0; 4];
    E_NOTIMPL
}
unsafe extern "system" fn delayed(_: Ptr, _: Ptr, _: Ptr, _: Ptr) -> Hr { E_NOTIMPL }
unsafe extern "system" fn relaunch(_: Ptr, _: Ptr, _: Ptr) -> Hr { E_NOTIMPL }
static VT: SwitchVt = SwitchVt { base: UnknownVt { query, add, release }, by_id, to_app, initial_rect, delayed, relaunch };

pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut *mut c_void) -> Option<Hr> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    if *(sid as *const Guid) != SID_SWITCH { return None; }
    *out = null_mut();
    if !crate::input::os_build().is_some_and(crate::known_build) { return Some(E_NOTIMPL); }
    let object = Box::into_raw(Box::new(Switch { vt: &VT, refs: AtomicU32::new(1), marshal: null_mut() }));
    let mut hr = CoCreateFreeThreadedMarshaler(object.cast(), &mut (*object).marshal);
    if hr >= 0 { hr = query(object.cast(), iid.cast(), out); }
    release(object.cast());
    Some(hr)
}
