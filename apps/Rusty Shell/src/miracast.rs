//! Wireless-display discovery and a bounded WFDSConMgr transport trial.
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Handle = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid { a: u32, b: u16, c: u16, d: [u8; 8] }

#[repr(C)]
struct Version {
    size: u32, major: u32, minor: u32, build: u32, platform: u32, csd: [u16; 128],
    sp_major: u16, sp_minor: u16, suite: u16, product: u8, reserved: u8,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct SourceInfo { adapter: [u32; 2], id: u32, mode: u32, status: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct TargetInfo {
    adapter: [u32; 2], id: u32, mode: u32, technology: u32, rotation: u32, scaling: u32,
    refresh_numerator: u32, refresh_denominator: u32, scanline: u32, available: i32, status: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct DisplayPath { source: SourceInfo, target: TargetInfo, flags: u32 }
#[repr(C)]
struct DisplayMode { words: [u64; 8] }
const _: [(); 72] = [(); size_of::<DisplayPath>()];
const _: [(); 64] = [(); size_of::<DisplayMode>()];

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct PropertyKey { guid: Guid, id: u32 }
#[repr(C)]
struct CompoundKey { key: PropertyKey, store: u32, locale: *const u16 }
#[repr(C)]
struct Property { key: CompoundKey, kind: u32, bytes: u32, data: *const u8 }
#[repr(C)]
struct Device { kind: u32, id: *const u16, count: u32, properties: *const Property }

const DEVICE_NAME: PropertyKey = PropertyKey {
    guid: Guid { a: 0xb725f130, b: 0x47ef, c: 0x101a, d: [0xa5, 0xf1, 0x02, 0x60, 0x8c, 0x9e, 0xeb, 0xac] }, id: 10,
};
const WFD_SERVICES: PropertyKey = PropertyKey {
    guid: Guid { a: 0x1506935d, b: 0xe3e7, c: 0x450f, d: [0x86, 0x37, 0x82, 0x23, 0x3e, 0xbe, 0x5f, 0x6e] }, id: 10,
};
const IID_DEVICE_INFO_STATICS: Guid = Guid {
    a: 0xc17f100e, b: 0x3a46, c: 0x4a78, d: [0x80, 0x13, 0x76, 0x9d, 0xc9, 0xb9, 0x73, 0x90],
};
const IID_UNKNOWN: Guid = Guid { a: 0, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_AGILE: Guid = Guid {
    a: 0x94ea2b94, b: 0xe9cc, c: 0x49e0, d: [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90],
};
const IID_ADDED_HANDLER: Guid = Guid {
    a: 0x03c5a07b, b: 0x990c, c: 0x5d09, d: [0xb0, 0xb8, 0x57, 0x34, 0xea, 0xa3, 0x82, 0x22],
};
const IID_UPDATE_HANDLER: Guid = Guid {
    a: 0x906f1254, b: 0x79ad, c: 0x54fc, d: [0x93, 0xc4, 0xcd, 0xb9, 0x9b, 0x43, 0x78, 0x99],
};
const IID_COMPLETED_HANDLER: Guid = Guid {
    a: 0x9234630f, b: 0x1ff4, c: 0x54f6, d: [0x9e, 0x3f, 0xac, 0x20, 0x36, 0x9b, 0x77, 0x25],
};
const IID_INFO_STATICS2: Guid = Guid {
    a: 0x493b4f34, b: 0xa84f, c: 0x45fd, d: [0x91, 0x67, 0x15, 0xd1, 0xcb, 0x1b, 0xd1, 0xf9],
};
const IID_INFO2: Guid = Guid {
    a: 0xf156a638, b: 0x7997, c: 0x48d9, d: [0xa1, 0x0c, 0x26, 0x9d, 0x46, 0x53, 0x3f, 0x48],
};
const IID_PAIRING2: Guid = Guid {
    a: 0xf68612fd, b: 0x0aee, c: 0x4328, d: [0x85, 0xcc, 0x1c, 0x74, 0x2b, 0xb1, 0x79, 0x0d],
};
const IID_PAIR_HANDLER: Guid = Guid {
    a: 0xfa65231f, b: 0x4178, c: 0x5de1, d: [0xb2, 0xcc, 0x03, 0xe2, 0x2d, 0x77, 0x02, 0xb4],
};
const IID_ASYNC_INFO: Guid = Guid { a: 0x00000036, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const IID_INSPECTABLE: Guid = Guid {
    a: 0xaf86e2e0, b: 0xb12d, c: 0x4c6a, d: [0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90],
};
const IID_ITERABLE_STRING: Guid = Guid {
    a: 0xe2fcc7c1, b: 0x3bfc, c: 0x5a0b, d: [0xb2, 0xb0, 0x72, 0xe7, 0x69, 0xd1, 0xcb, 0x7e],
};
const IID_ITERATOR_STRING: Guid = Guid {
    a: 0x8c304ebb, b: 0x6615, c: 0x50a4, d: [0x88, 0x29, 0x87, 0x9e, 0xcd, 0x44, 0x32, 0x36],
};

#[repr(C)]
struct EmptyRef { vt: *const c_void, refs: AtomicU32 }
#[repr(C)]
struct EmptyBaseVtable {
    query: unsafe extern "system" fn(*mut EmptyRef, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut EmptyRef) -> u32,
    release: unsafe extern "system" fn(*mut EmptyRef) -> u32,
    get_iids: unsafe extern "system" fn(*mut EmptyRef, *mut u32, *mut *mut Guid) -> i32,
    get_name: unsafe extern "system" fn(*mut EmptyRef, *mut Handle) -> i32,
    get_trust: unsafe extern "system" fn(*mut EmptyRef, *mut i32) -> i32,
}
#[repr(C)]
struct EmptyIterableVtable {
    base: EmptyBaseVtable,
    first: unsafe extern "system" fn(*mut EmptyRef, *mut *mut EmptyRef) -> i32,
}
#[repr(C)]
struct EmptyIteratorVtable {
    base: EmptyBaseVtable,
    current: unsafe extern "system" fn(*mut EmptyRef, *mut Handle) -> i32,
    has_current: unsafe extern "system" fn(*mut EmptyRef, *mut u8) -> i32,
    move_next: unsafe extern "system" fn(*mut EmptyRef, *mut u8) -> i32,
    get_many: unsafe extern "system" fn(*mut EmptyRef, u32, *mut Handle, *mut u32) -> i32,
}
unsafe extern "system" fn empty_query(this: *mut EmptyRef, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if this.is_null() || iid.is_null() || out.is_null() { return 0x80070057u32 as i32; }
    *out = null_mut();
    let typed = if (*this).vt == (&EMPTY_ITERABLE_VTABLE as *const EmptyIterableVtable).cast() {
        IID_ITERABLE_STRING
    } else { IID_ITERATOR_STRING };
    if *iid == IID_UNKNOWN || *iid == IID_INSPECTABLE || *iid == IID_AGILE || *iid == typed {
        *out = this.cast(); empty_add_ref(this); 0
    } else { 0x80004002u32 as i32 }
}
unsafe extern "system" fn empty_add_ref(this: *mut EmptyRef) -> u32 {
    (*this).refs.fetch_add(1, Ordering::AcqRel) + 1
}
unsafe extern "system" fn empty_release(this: *mut EmptyRef) -> u32 {
    let left = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 { drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn empty_iids(_this: *mut EmptyRef, count: *mut u32, ids: *mut *mut Guid) -> i32 {
    if count.is_null() || ids.is_null() { return 0x80070057u32 as i32; }
    *count = 0; *ids = null_mut();
    let memory = CoTaskMemAlloc(size_of::<Guid>()).cast::<Guid>();
    if memory.is_null() { return 0x8007000eu32 as i32; }
    *memory = if (*_this).vt == (&EMPTY_ITERABLE_VTABLE as *const EmptyIterableVtable).cast() {
        IID_ITERABLE_STRING
    } else { IID_ITERATOR_STRING };
    *ids = memory; *count = 1; 0
}
unsafe extern "system" fn empty_name(_this: *mut EmptyRef, name: *mut Handle) -> i32 {
    if name.is_null() { return 0x80070057u32 as i32; }
    *name = null_mut(); 0
}
unsafe extern "system" fn empty_trust(_this: *mut EmptyRef, trust: *mut i32) -> i32 {
    if trust.is_null() { return 0x80070057u32 as i32; }
    *trust = 0; 0
}
unsafe extern "system" fn empty_first(_this: *mut EmptyRef, out: *mut *mut EmptyRef) -> i32 {
    if out.is_null() { return 0x80070057u32 as i32; }
    *out = Box::into_raw(Box::new(EmptyRef { vt: (&EMPTY_ITERATOR_VTABLE as *const EmptyIteratorVtable).cast(),
        refs: AtomicU32::new(1) }));
    0
}
unsafe extern "system" fn empty_current(_this: *mut EmptyRef, out: *mut Handle) -> i32 {
    if !out.is_null() { *out = null_mut(); }
    0x8000000bu32 as i32
}
unsafe extern "system" fn empty_has_current(_this: *mut EmptyRef, out: *mut u8) -> i32 {
    if out.is_null() { return 0x80070057u32 as i32; }
    *out = 0; 0
}
unsafe extern "system" fn empty_many(_this: *mut EmptyRef, _capacity: u32, _items: *mut Handle, count: *mut u32) -> i32 {
    if count.is_null() { return 0x80070057u32 as i32; }
    *count = 0; 0
}
static EMPTY_ITERABLE_VTABLE: EmptyIterableVtable = EmptyIterableVtable {
    base: EmptyBaseVtable { query: empty_query, add_ref: empty_add_ref, release: empty_release,
        get_iids: empty_iids, get_name: empty_name, get_trust: empty_trust }, first: empty_first,
};
static EMPTY_ITERATOR_VTABLE: EmptyIteratorVtable = EmptyIteratorVtable {
    base: EmptyBaseVtable { query: empty_query, add_ref: empty_add_ref, release: empty_release,
        get_iids: empty_iids, get_name: empty_name, get_trust: empty_trust },
    current: empty_current, has_current: empty_has_current, move_next: empty_has_current, get_many: empty_many,
};

#[repr(C)]
struct InspectableVtable {
    query_interface: unsafe extern "system" fn(*mut ComObject, *const Guid, *mut *mut ComObject) -> i32,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut ComObject) -> u32,
    get_iids: usize,
    get_class_name: usize,
    get_trust_level: usize,
}
#[repr(C)]
struct ComObject { vt: *const InspectableVtable }
#[repr(C)]
struct DeviceInfoStaticsVtable {
    base: InspectableVtable,
    earlier: [usize; 8],
    create_watcher_aqs: unsafe extern "system" fn(*mut ComObject, Handle, *mut *mut ComObject) -> i32,
}
#[repr(C)]
struct DeviceInfoStatics2Vtable {
    base: InspectableVtable,
    get_aqs: usize,
    create_from_id: unsafe extern "system" fn(*mut ComObject, Handle, *mut ComObject, u32, *mut *mut ComObject) -> i32,
}
#[repr(C)]
struct AsyncInfoVtable {
    base: InspectableVtable, get_id: usize,
    get_status: unsafe extern "system" fn(*mut ComObject, *mut u32) -> i32,
    get_error: unsafe extern "system" fn(*mut ComObject, *mut i32) -> i32,
    cancel: usize, close: usize,
}
#[repr(C)]
struct AsyncOperationVtable {
    base: InspectableVtable, put_completed: usize, get_completed: usize,
    get_results: unsafe extern "system" fn(*mut ComObject, *mut *mut ComObject) -> i32,
}
#[repr(C)]
struct DeviceInfo2Vtable {
    base: InspectableVtable, get_kind: usize,
    get_pairing: unsafe extern "system" fn(*mut ComObject, *mut *mut ComObject) -> i32,
}
#[repr(C)]
struct PairingVtable {
    base: InspectableVtable,
    is_paired: unsafe extern "system" fn(*mut ComObject, *mut u8) -> i32,
    can_pair: unsafe extern "system" fn(*mut ComObject, *mut u8) -> i32,
}
#[repr(C)]
struct Pairing2Vtable {
    base: InspectableVtable, get_protection: usize,
    get_custom: unsafe extern "system" fn(*mut ComObject, *mut *mut ComObject) -> i32,
    pair_with_settings: usize,
    unpair_async: unsafe extern "system" fn(*mut ComObject, *mut *mut ComObject) -> i32,
}
#[repr(C)]
struct CustomPairingVtable {
    base: InspectableVtable,
    pair_async: unsafe extern "system" fn(*mut ComObject, u32, *mut *mut ComObject) -> i32,
    pair_with_level: usize, pair_with_settings: usize,
    add_requested: unsafe extern "system" fn(*mut ComObject, *mut PairHandler, *mut i64) -> i32,
    remove_requested: unsafe extern "system" fn(*mut ComObject, i64) -> i32,
}
#[repr(C)]
struct PairArgsVtable {
    base: InspectableVtable, get_device: usize,
    get_kind: unsafe extern "system" fn(*mut ComObject, *mut u32) -> i32,
    get_pin: unsafe extern "system" fn(*mut ComObject, *mut Handle) -> i32,
    accept: unsafe extern "system" fn(*mut ComObject) -> i32,
    accept_pin: unsafe extern "system" fn(*mut ComObject, Handle) -> i32,
}
#[repr(C)]
struct PairResultVtable {
    base: InspectableVtable,
    get_status: unsafe extern "system" fn(*mut ComObject, *mut u32) -> i32,
}
#[repr(C)]
struct PairHandlerVtable {
    query: unsafe extern "system" fn(*mut PairHandler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut PairHandler) -> u32,
    release: unsafe extern "system" fn(*mut PairHandler) -> u32,
    invoke: unsafe extern "system" fn(*mut PairHandler, *mut ComObject, *mut ComObject) -> i32,
}
#[repr(C)]
struct PairHandler { vt: &'static PairHandlerVtable, refs: AtomicU32, progress: Option<Sender<PanelUpdate>> }
enum PanelUpdate { NeedsPin, Connected, Done(Result<(), String>) }
fn with_cleanup(result: Result<(), String>, cleanup: Result<(), String>) -> Result<(), String> {
    match (result, cleanup) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) | (Ok(()), Err(error)) => Err(error),
        (Err(error), Err(cleanup)) => Err(format!("{error}; cleanup: {cleanup}")),
    }
}
static PAIR_HANDLER_VTABLE: PairHandlerVtable = PairHandlerVtable {
    query: pair_query, add_ref: pair_add_ref, release: pair_release, invoke: pair_invoke,
};

unsafe extern "system" fn pair_query(this: *mut PairHandler, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return 0x80070057u32 as i32; }
    *out = null_mut();
    if *iid == IID_UNKNOWN || *iid == IID_AGILE || *iid == IID_PAIR_HANDLER {
        *out = this.cast();
        pair_add_ref(this);
        0
    } else { 0x80004002u32 as i32 }
}
unsafe extern "system" fn pair_add_ref(this: *mut PairHandler) -> u32 {
    (*this).refs.fetch_add(1, Ordering::AcqRel) + 1
}
unsafe extern "system" fn pair_release(this: *mut PairHandler) -> u32 {
    let left = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 { drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn pair_invoke(_this: *mut PairHandler, _sender: *mut ComObject, args: *mut ComObject) -> i32 {
    if args.is_null() { return 0x80070057u32 as i32; }
    let vt = (*args).vt as *const PairArgsVtable;
    let mut kind = 0u32;
    let hr = ((*vt).get_kind)(args, &mut kind);
    if hr < 0 { return hr; }
    let handler = &*_this;
    if let Some(progress) = &handler.progress { let _ = progress.send(PanelUpdate::NeedsPin); }
    let mut pin = null_mut();
    if matches!(kind, 2 | 8) {
        let hr = ((*vt).get_pin)(args, &mut pin);
        if hr < 0 { return hr; }
    }
    let title = if pin.is_null() { "Confirm wireless display pairing".to_string() } else {
        let mut length = 0u32;
        let raw = WindowsGetStringRawBuffer(pin, &mut length);
        if raw.is_null() || length > 64 { WindowsDeleteString(pin); return 0x80070057u32 as i32; }
        let digits = String::from_utf16_lossy(std::slice::from_raw_parts(raw, length as usize));
        format!("Confirm wireless display PIN {digits}")
    };
    if !pin.is_null() { WindowsDeleteString(pin); }
    let response = crate::prompts::pairing_prompt(&title, kind == 4);
    match response {
        Ok(Some(mut answer)) if kind == 4 => {
            let mut hpin = null_mut();
            let hr = WindowsCreateString(answer.as_ptr(), answer.len() as u32, &mut hpin);
            for digit in &mut answer { std::ptr::write_volatile(digit, 0); }
            if hr < 0 { return hr; }
            let hr = ((*vt).accept_pin)(args, hpin);
            WindowsDeleteString(hpin);
            hr
        }
        Ok(Some(_)) => ((*vt).accept)(args),
        Ok(None) => 0,
        Err(_) => 0x80004005u32 as i32,
    }
}
#[repr(C)]
struct DeviceWatcherVtable {
    base: InspectableVtable,
    add_added: unsafe extern "system" fn(*mut ComObject, *mut Handler, *mut i64) -> i32,
    remove_added: unsafe extern "system" fn(*mut ComObject, i64) -> i32,
    add_updated: unsafe extern "system" fn(*mut ComObject, *mut Handler, *mut i64) -> i32,
    remove_updated: unsafe extern "system" fn(*mut ComObject, i64) -> i32,
    add_removed: unsafe extern "system" fn(*mut ComObject, *mut Handler, *mut i64) -> i32,
    remove_removed: unsafe extern "system" fn(*mut ComObject, i64) -> i32,
    add_completed: unsafe extern "system" fn(*mut ComObject, *mut Handler, *mut i64) -> i32,
    remove_completed: unsafe extern "system" fn(*mut ComObject, i64) -> i32,
    add_stopped: usize,
    remove_stopped: usize,
    get_status: unsafe extern "system" fn(*mut ComObject, *mut i32) -> i32,
    start: unsafe extern "system" fn(*mut ComObject) -> i32,
    stop: unsafe extern "system" fn(*mut ComObject) -> i32,
}
#[repr(C)]
struct DeviceInfoVtable {
    base: InspectableVtable,
    get_id: unsafe extern "system" fn(*mut ComObject, *mut Handle) -> i32,
}
#[repr(C)]
struct HandlerVtable {
    query_interface: unsafe extern "system" fn(*mut Handler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut Handler) -> u32,
    release: unsafe extern "system" fn(*mut Handler) -> u32,
    invoke: unsafe extern "system" fn(*mut Handler, *mut ComObject, *mut ComObject) -> i32,
}
#[repr(C)]
struct Handler {
    vt: &'static HandlerVtable,
    refs: AtomicU32,
    kind: u32,
    sender: Sender<WatchEvent>,
}
enum WatchEvent { Added(String), Updated(String), Removed(String), Completed }
static HANDLER_VTABLE: HandlerVtable = HandlerVtable {
    query_interface: handler_query, add_ref: handler_add_ref, release: handler_release, invoke: handler_invoke,
};

#[link(name = "cfgmgr32", kind = "raw-dylib")]
extern "system" {
    fn DevGetObjects(kind: u32, flags: u32, requested: u32, keys: *const CompoundKey, filters: u32,
        filter: *const c_void, count: *mut u32, objects: *mut *const Device) -> i32;
    fn DevFreeObjects(count: u32, objects: *const Device);
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn FreeLibrary(module: Handle) -> i32;
    fn GetProcAddress(module: Handle, name: *const i8) -> *const c_void;
    fn Sleep(milliseconds: u32);
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" { fn RtlGetVersion(version: *mut Version) -> i32; }
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(flags: u32, paths: *mut u32, path_data: *mut DisplayPath,
        modes: *mut u32, mode_data: *mut DisplayMode, topology: *mut u32) -> i32;
    fn SetDisplayConfig(paths: u32, path_data: *const DisplayPath, modes: u32, mode_data: *const DisplayMode, flags: u32) -> i32;
    fn RegisterClassW(class: *const PanelClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32,
        x: i32, y: i32, width: i32, height: i32, parent: Handle, menu: Handle, instance: Handle, param: *mut c_void) -> Handle;
    fn DefWindowProcW(window: Handle, code: u32, wparam: usize, lparam: isize) -> isize;
    fn DestroyWindow(window: Handle) -> i32;
    fn IsWindow(window: Handle) -> i32;
    fn GetWindowLongPtrW(window: Handle, index: i32) -> isize;
    fn SetWindowLongPtrW(window: Handle, index: i32, value: isize) -> isize;
    fn SendMessageW(window: Handle, code: u32, wparam: usize, lparam: isize) -> isize;
    fn SetTimer(window: Handle, id: usize, milliseconds: u32, callback: *const c_void) -> usize;
    fn KillTimer(window: Handle, id: usize) -> i32;
    fn ShowWindow(window: Handle, command: i32) -> i32;
    fn UpdateWindow(window: Handle) -> i32;
    fn GetMessageW(message: *mut PanelMessage, window: Handle, first: u32, last: u32) -> i32;
    fn TranslateMessage(message: *const PanelMessage) -> i32;
    fn DispatchMessageW(message: *const PanelMessage) -> isize;
    fn PostQuitMessage(code: i32);
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" { fn GetModuleHandleW(name: *const u16) -> Handle; }

#[repr(C)]
struct PanelClass {
    style: u32, proc: unsafe extern "system" fn(Handle, u32, usize, isize) -> isize,
    class_extra: i32, window_extra: i32, instance: Handle, icon: Handle, cursor: Handle,
    brush: Handle, menu: *const u16, name: *const u16,
}
#[repr(C)]
struct PanelCreate {
    params: *mut c_void, instance: Handle, menu: Handle, parent: Handle, cy: i32, cx: i32,
    y: i32, x: i32, style: i32, name: *const u16, class: *const u16, extended: u32,
}
#[repr(C)]
struct PanelMessage {
    window: Handle, code: u32, wparam: usize, lparam: isize, time: u32,
    point_x: i32, point_y: i32, private: u32,
}
struct PanelState {
    list: Handle,
    items: Vec<(String, String, String)>,
    selected: usize,
    active_index: Option<usize>,
    sender: Sender<PanelUpdate>,
    receiver: Receiver<PanelUpdate>,
    cancel: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    watch_receiver: Receiver<WatchEvent>,
    watch_cancel: Arc<AtomicBool>,
    watch_worker: Option<JoinHandle<()>>,
}

unsafe fn panel_refresh(state: &PanelState) {
    if state.list.is_null() { return; }
    SendMessageW(state.list, 0x184, 0, 0);
    for (id, name, status) in &state.items {
        let label = wide(&format!("{} — {} ({})", if name.is_empty() { id } else { name }, status, id));
        SendMessageW(state.list, 0x180, 0, label.as_ptr() as isize);
    }
    if state.selected < state.items.len() { SendMessageW(state.list, 0x186, state.selected, 0); }
}

unsafe extern "system" fn panel_proc(window: Handle, code: u32, wparam: usize, lparam: isize) -> isize {
    if code == 1 {
        let create = &*(lparam as *const PanelCreate);
        SetWindowLongPtrW(window, -21, create.params as isize);
        return 0;
    }
    let pointer = GetWindowLongPtrW(window, -21) as *mut PanelState;
    if !pointer.is_null() {
        let state = &mut *pointer;
        if code == 0x113 {
            while let Ok(event) = state.watch_receiver.try_recv() {
                let (id, status) = match event {
                    WatchEvent::Added(id) | WatchEvent::Updated(id) => (id, "found"),
                    WatchEvent::Removed(id) => (id, "removed"),
                    WatchEvent::Completed => continue,
                };
                if let Some(index) = state.items.iter().position(|item| item.0 == id) {
                    if state.active_index != Some(index) { state.items[index].2 = status.into(); }
                } else if status == "found" { state.items.push((id, String::new(), status.into())); }
                panel_refresh(state);
            }
            while let Ok(update) = state.receiver.try_recv() {
                let Some(index) = state.active_index else { continue; };
                if index >= state.items.len() { continue; }
                let status = match update {
                    PanelUpdate::NeedsPin => "needs a PIN".to_string(),
                    PanelUpdate::Connected => "connected".to_string(),
                    PanelUpdate::Done(Ok(())) => "found".to_string(),
                    PanelUpdate::Done(Err(error)) => format!("failed: {error}"),
                };
                state.items[index].2 = status;
                panel_refresh(state);
            }
            if state.worker.as_ref().map_or(false, |worker| worker.is_finished()) {
                if let Some(worker) = state.worker.take() { let _ = worker.join(); }
            }
            return 0;
        }
        if code == 0x111 {
            let selection = SendMessageW(state.list, 0x188, 0, 0);
            if selection >= 0 && (selection as usize) < state.items.len() { state.selected = selection as usize; }
            let command = wparam & 0xffff;
            if matches!(command, 1 | 2) && state.selected < state.items.len() && state.worker.is_none() {
                if !known_build() {
                    state.items[state.selected].2 = "failed: private transport requires build 26200 x64".into();
                    panel_refresh(state);
                    return 0;
                }
                let id = state.items[state.selected].0.clone();
                let disconnect = command == 2;
                state.items[state.selected].2 = if disconnect { "disconnecting" } else { "connecting" }.into();
                state.active_index = Some(state.selected);
                panel_refresh(state);
                state.cancel = Arc::new(AtomicBool::new(false));
                let cancel = state.cancel.clone();
                let sender = state.sender.clone();
                state.worker = Some(std::thread::spawn(move || {
                    let result = if disconnect { transport(&id, 0, true, None, Some(&cancel), None) }
                    else { pair_device(&id, Some(sender.clone())).and_then(|created| {
                        let connected = if cancel.load(Ordering::Acquire) { Ok(()) } else {
                            transport(&id, 120, false, Some(4), Some(&cancel), Some(sender.clone()))
                        };
                        let cleanup = if created { unpair_device(&id) } else { Ok(()) };
                        with_cleanup(connected, cleanup)
                    }) };
                    let _ = sender.send(PanelUpdate::Done(result));
                }));
            } else if command == 2 && state.worker.is_some() {
                state.cancel.store(true, Ordering::Release);
                if let Some(index) = state.active_index {
                    state.items[index].2 = "disconnecting".into();
                    panel_refresh(state);
                }
            }
            return 0;
        }
        if code == 0x10 {
            state.cancel.store(true, Ordering::Release);
            state.watch_cancel.store(true, Ordering::Release);
            DestroyWindow(window);
            return 0;
        }
        if code == 2 { KillTimer(window, 1); return 0; }
    }
    DefWindowProcW(window, code, wparam, lparam)
}

pub fn show() -> Result<(), String> {
    let found = devices()?;
    let sessions = if known_build() { open_sessions(&Library::open()?)? } else { Vec::new() };
    let (sender, receiver) = mpsc::channel();
    let (watch_sender, watch_receiver) = mpsc::channel();
    let watch_cancel = Arc::new(AtomicBool::new(false));
    let watch_flag = watch_cancel.clone();
    let watch_worker = std::thread::spawn(move || {
        if let Err(error) = scan(3600, Some(watch_sender), Some(&watch_flag)) { eprintln!("device watcher: {error}"); }
    });
    let mut state = Box::new(PanelState {
        list: null_mut(), items: found.into_iter().map(|(id, name)| {
            let status = if sessions.iter().any(|(active, _)| active == &id) { "connected" } else { "found" };
            (id, name, status.into())
        }).collect(), selected: 0, active_index: None, sender, receiver,
        cancel: Arc::new(AtomicBool::new(false)), worker: None,
        watch_receiver, watch_cancel, watch_worker: Some(watch_worker),
    });
    let class_name = wide("RustyShellMiracastPanel");
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = PanelClass { style: 0, proc: panel_proc, class_extra: 0, window_extra: 0, instance,
        icon: null_mut(), cursor: null_mut(), brush: 6usize as Handle, menu: null(), name: class_name.as_ptr() };
    unsafe { RegisterClassW(&class); }
    let title = wide("Wireless displays");
    let window = unsafe { CreateWindowExW(0, class_name.as_ptr(), title.as_ptr(), 0x10ca0000,
        180, 180, 620, 390, null_mut(), null_mut(), instance, (&mut *state as *mut PanelState).cast()) };
    if window.is_null() {
        state.watch_cancel.store(true, Ordering::Release);
        if let Some(worker) = state.watch_worker.take() { let _ = worker.join(); }
        return Err("could not create wireless display panel".into());
    }
    let list_class = wide("LISTBOX");
    let button_class = wide("BUTTON");
    state.list = unsafe { CreateWindowExW(0x200, list_class.as_ptr(), null(), 0x50a10001,
        15, 15, 575, 285, window, 3usize as Handle, instance, null_mut()) };
    let connect = wide("Connect (extend)");
    let disconnect = wide("Disconnect");
    unsafe {
        CreateWindowExW(0, button_class.as_ptr(), connect.as_ptr(), 0x50010000,
            300, 310, 140, 30, window, 1usize as Handle, instance, null_mut());
        CreateWindowExW(0, button_class.as_ptr(), disconnect.as_ptr(), 0x50010000,
            450, 310, 140, 30, window, 2usize as Handle, instance, null_mut());
        panel_refresh(&state);
        SetTimer(window, 1, 100, null());
        ShowWindow(window, 5);
        UpdateWindow(window);
    }
    let mut message: PanelMessage = unsafe { zeroed() };
    while unsafe { IsWindow(window) } != 0 {
        let received = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if received <= 0 {
            unsafe {
                DestroyWindow(window);
                if received == 0 { PostQuitMessage(message.wparam as i32); }
            }
            break;
        }
        unsafe { TranslateMessage(&message); DispatchMessageW(&message); }
    }
    state.cancel.store(true, Ordering::Release);
    state.watch_cancel.store(true, Ordering::Release);
    if let Some(worker) = state.worker.take() { let _ = worker.join(); }
    if let Some(worker) = state.watch_worker.take() { let _ = worker.join(); }
    Ok(())
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(class: Handle, iid: *const Guid, out: *mut *mut ComObject) -> i32;
    fn WindowsCreateString(source: *const u16, length: u32, out: *mut Handle) -> i32;
    fn WindowsDeleteString(value: Handle) -> i32;
    fn WindowsGetStringRawBuffer(value: Handle, length: *mut u32) -> *const u16;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" { fn CoTaskMemAlloc(bytes: usize) -> *mut c_void; }

unsafe extern "system" fn handler_query(this: *mut Handler, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return 0x80070057u32 as i32; }
    *out = null_mut();
    let expected = match (*this).kind {
        0 => IID_ADDED_HANDLER,
        1 | 2 => IID_UPDATE_HANDLER,
        _ => IID_COMPLETED_HANDLER,
    };
    if *iid == IID_UNKNOWN || *iid == IID_AGILE || *iid == expected {
        *out = this.cast();
        handler_add_ref(this);
        0
    } else { 0x80004002u32 as i32 }
}
unsafe extern "system" fn handler_add_ref(this: *mut Handler) -> u32 {
    (*this).refs.fetch_add(1, Ordering::AcqRel) + 1
}
unsafe extern "system" fn handler_release(this: *mut Handler) -> u32 {
    let left = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 { drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn handler_invoke(this: *mut Handler, _watcher: *mut ComObject, info: *mut ComObject) -> i32 {
    let handler = &*this;
    if handler.kind == 3 {
        let _ = handler.sender.send(WatchEvent::Completed);
        return 0;
    }
    if info.is_null() { return 0x80070057u32 as i32; }
    let vt = (*info).vt as *const DeviceInfoVtable;
    let mut id = null_mut();
    let hr = ((*vt).get_id)(info, &mut id);
    if hr < 0 { return hr; }
    let mut length = 0;
    let raw = WindowsGetStringRawBuffer(id, &mut length);
    let name = if raw.is_null() || length > 32768 { String::new() }
        else { String::from_utf16_lossy(std::slice::from_raw_parts(raw, length as usize)) };
    WindowsDeleteString(id);
    if !name.is_empty() {
        let event = match handler.kind {
            0 => WatchEvent::Added(name),
            1 => WatchEvent::Updated(name),
            _ => WatchEvent::Removed(name),
        };
        let _ = handler.sender.send(event);
    }
    0
}

fn wide(value: &str) -> Vec<u16> { value.encode_utf16().chain([0]).collect() }

fn hstring(value: &str) -> Result<Handle, String> {
    let text: Vec<u16> = value.encode_utf16().collect();
    let mut result = null_mut();
    let hr = unsafe { WindowsCreateString(text.as_ptr(), text.len() as u32, &mut result) };
    if hr < 0 { Err(format!("WindowsCreateString failed: {hr:#x}")) } else { Ok(result) }
}

unsafe fn release(object: *mut ComObject) {
    if !object.is_null() {
        let vt = (*object).vt;
        ((*vt).release)(object);
    }
}

unsafe fn query_interface(object: *mut ComObject, iid: &Guid) -> Result<*mut ComObject, String> {
    let mut result = null_mut();
    let vt = (*object).vt;
    let hr = ((*vt).query_interface)(object, iid, &mut result);
    if hr < 0 || result.is_null() { Err(format!("QueryInterface failed: {hr:#x}")) } else { Ok(result) }
}

unsafe fn await_operation(operation: *mut ComObject, seconds: u32) -> Result<*mut ComObject, String> {
    let info = query_interface(operation, &IID_ASYNC_INFO)?;
    let vt = (*info).vt as *const AsyncInfoVtable;
    let deadline = Instant::now() + Duration::from_secs(seconds as u64);
    let status = loop {
        let mut status = 0;
        let hr = ((*vt).get_status)(info, &mut status);
        if hr < 0 { release(info); return Err(format!("async status failed: {hr:#x}")); }
        if status != 0 || Instant::now() >= deadline { break status; }
        Sleep(50);
    };
    if status != 1 {
        let mut error = 0;
        let _ = ((*vt).get_error)(info, &mut error);
        release(info);
        return Err(format!("async operation status {status}, error {error:#x}"));
    }
    release(info);
    let vt = (*operation).vt as *const AsyncOperationVtable;
    let mut result = null_mut();
    let hr = ((*vt).get_results)(operation, &mut result);
    if hr < 0 || result.is_null() { Err(format!("async result failed: {hr:#x}")) } else { Ok(result) }
}

unsafe fn get_pairing(id: &str) -> Result<*mut ComObject, String> {
        let class = hstring("Windows.Devices.Enumeration.DeviceInformation")?;
        let mut factory = null_mut();
        let hr = RoGetActivationFactory(class, &IID_INFO_STATICS2, &mut factory);
        WindowsDeleteString(class);
        if hr < 0 || factory.is_null() { return Err(format!("DeviceInformation factory failed: {hr:#x}")); }
        let id_string = match hstring(id) { Ok(value) => value, Err(error) => { release(factory); return Err(error); } };
        let mut operation = null_mut();
        let properties = Box::into_raw(Box::new(EmptyRef {
            vt: (&EMPTY_ITERABLE_VTABLE as *const EmptyIterableVtable).cast(), refs: AtomicU32::new(1),
        }));
        let vt = (*factory).vt as *const DeviceInfoStatics2Vtable;
        let hr = ((*vt).create_from_id)(factory, id_string, properties.cast(), 5, &mut operation);
        empty_release(properties);
        WindowsDeleteString(id_string);
        release(factory);
        if hr < 0 || operation.is_null() { return Err(format!("CreateFromIdAsync failed: {hr:#x}")); }
        let info = await_operation(operation, 30);
        release(operation);
        let info = info?;
        let info2 = query_interface(info, &IID_INFO2);
        release(info);
        let info2 = info2?;
        let mut pairing = null_mut();
        let vt = (*info2).vt as *const DeviceInfo2Vtable;
        let hr = ((*vt).get_pairing)(info2, &mut pairing);
        release(info2);
        if hr < 0 || pairing.is_null() { return Err(format!("get_Pairing failed: {hr:#x}")); }
        Ok(pairing)
}

fn pair_device(id: &str, progress: Option<Sender<PanelUpdate>>) -> Result<bool, String> {
    let hr = unsafe { RoInitialize(1) };
    if hr < 0 { return Err(format!("RoInitialize failed: {hr:#x}")); }
    let result = (|| unsafe {
        let pairing = get_pairing(id)?;
        let vt = (*pairing).vt as *const PairingVtable;
        let mut paired = 0u8;
        let mut can_pair = 0u8;
        let pair_state = ((*vt).is_paired)(pairing, &mut paired);
        let pair_ability = ((*vt).can_pair)(pairing, &mut can_pair);
        if pair_state < 0 || pair_ability < 0 { release(pairing); return Err("pairing state unavailable".into()); }
        if paired != 0 { release(pairing); return Ok(false); }
        if can_pair == 0 { release(pairing); return Err("receiver does not permit pairing".into()); }
        let pairing2 = query_interface(pairing, &IID_PAIRING2);
        release(pairing);
        let pairing2 = pairing2?;
        let mut custom = null_mut();
        let vt = (*pairing2).vt as *const Pairing2Vtable;
        let hr = ((*vt).get_custom)(pairing2, &mut custom);
        release(pairing2);
        if hr < 0 || custom.is_null() { return Err(format!("get_Custom failed: {hr:#x}")); }
        let vt = (*custom).vt as *const CustomPairingVtable;
        let handler = Box::into_raw(Box::new(PairHandler { vt: &PAIR_HANDLER_VTABLE, refs: AtomicU32::new(1), progress }));
        let mut token = 0i64;
        let hr = ((*vt).add_requested)(custom, handler, &mut token);
        if hr < 0 { pair_release(handler); release(custom); return Err(format!("PairingRequested registration failed: {hr:#x}")); }
        let mut operation = null_mut();
        let hr = ((*vt).pair_async)(custom, 15, &mut operation);
        let result = if hr < 0 || operation.is_null() { Err(format!("PairAsync failed: {hr:#x}")) } else {
            let response = await_operation(operation, 90);
            release(operation);
            match response {
                Err(error) => Err(error),
                Ok(response) => {
                    let result_vt = (*response).vt as *const PairResultVtable;
                    let mut status = 0u32;
                    let hr = ((*result_vt).get_status)(response, &mut status);
                    release(response);
                    if hr < 0 { Err(format!("pairing result failed: {hr:#x}")) }
                    else if status != 0 && status != 3 { Err(format!("pairing was refused, status {status}")) }
                    else { Ok(status == 0) }
                }
            }
        };
        let removed = ((*vt).remove_requested)(custom, token);
        pair_release(handler);
        release(custom);
        if removed < 0 { eprintln!("PairingRequested removal failed: {removed:#x}"); }
        result
    })();
    unsafe { RoUninitialize(); }
    result
}

fn unpair_device(id: &str) -> Result<(), String> {
    let hr = unsafe { RoInitialize(1) };
    if hr < 0 { return Err(format!("RoInitialize failed: {hr:#x}")); }
    let result = (|| unsafe {
        let pairing = get_pairing(id)?;
        let pairing2 = query_interface(pairing, &IID_PAIRING2);
        release(pairing);
        let pairing2 = pairing2?;
        let vt = (*pairing2).vt as *const Pairing2Vtable;
        let mut operation = null_mut();
        let hr = ((*vt).unpair_async)(pairing2, &mut operation);
        release(pairing2);
        if hr < 0 || operation.is_null() { return Err(format!("UnpairAsync failed: {hr:#x}")); }
        let response = await_operation(operation, 30);
        release(operation);
        let response = response?;
        let vt = (*response).vt as *const PairResultVtable;
        let mut status = 0;
        let hr = ((*vt).get_status)(response, &mut status);
        release(response);
        if hr < 0 || status > 1 { Err(format!("unpair failed: {hr:#x}, status {status}")) } else { Ok(()) }
    })();
    unsafe { RoUninitialize(); }
    result
}

fn scan(seconds: u32, relay: Option<Sender<WatchEvent>>, cancel: Option<&AtomicBool>) -> Result<(), String> {
    const SELECTOR: &str = concat!(
        "(System.Devices.DevObjectType:=5 AND System.Devices.Aep.ProtocolId:=\"{0407D24E-53DE-4C9A-9BA1-9CED54641188}\"",
        " AND System.Devices.Aep.IsPresent:=System.StructuredQueryType.Boolean#True",
        " AND System.Devices.WiFiDirect.Services:~=\"Miracast\")",
    );
    let hr = unsafe { RoInitialize(1) };
    if hr < 0 { return Err(format!("RoInitialize failed: {hr:#x}")); }
    let result = (|| {
        let class = hstring("Windows.Devices.Enumeration.DeviceInformation")?;
        let mut factory: *mut ComObject = null_mut();
        let hr = unsafe { RoGetActivationFactory(class, &IID_DEVICE_INFO_STATICS, &mut factory) };
        unsafe { WindowsDeleteString(class); }
        if hr < 0 || factory.is_null() { return Err(format!("DeviceInformation activation failed: {hr:#x}")); }
        let selector = match hstring(SELECTOR) {
            Ok(value) => value,
            Err(error) => { unsafe { release(factory); } return Err(error); }
        };
        let mut watcher: *mut ComObject = null_mut();
        let vt = unsafe { (*factory).vt as *const DeviceInfoStaticsVtable };
        let hr = unsafe { ((*vt).create_watcher_aqs)(factory, selector, &mut watcher) };
        unsafe { WindowsDeleteString(selector); release(factory); }
        if hr < 0 || watcher.is_null() {
            unsafe { release(watcher); }
            return Err(format!("CreateWatcher failed: {hr:#x}"));
        }
        let vt = unsafe { (*watcher).vt as *const DeviceWatcherVtable };
        let (sender, receiver) = mpsc::channel();
        let adds = unsafe { [(*vt).add_added, (*vt).add_updated, (*vt).add_removed, (*vt).add_completed] };
        let removes = unsafe { [(*vt).remove_added, (*vt).remove_updated, (*vt).remove_removed, (*vt).remove_completed] };
        let mut handlers = Vec::new();
        let mut tokens = Vec::new();
        for (kind, add) in adds.iter().enumerate() {
            let handler = Box::into_raw(Box::new(Handler {
                vt: &HANDLER_VTABLE, refs: AtomicU32::new(1), kind: kind as u32, sender: sender.clone(),
            }));
            let mut token = 0i64;
            let hr = unsafe { add(watcher, handler, &mut token) };
            handlers.push(handler);
            if hr < 0 {
                for (index, token) in tokens.iter().enumerate() { unsafe { removes[index](watcher, *token); } }
                for handler in handlers { unsafe { handler_release(handler); } }
                unsafe { release(watcher); }
                return Err(format!("DeviceWatcher event registration failed: {hr:#x}"));
            }
            tokens.push(token);
        }
        drop(sender);
        let hr = unsafe { ((*vt).start)(watcher) };
        if hr >= 0 {
            let deadline = Instant::now() + Duration::from_secs(seconds as u64);
            while Instant::now() < deadline && !cancel.map_or(false, |flag| flag.load(Ordering::Acquire)) {
                match receiver.recv_timeout(Duration::from_millis(200)) {
                    Ok(event) => {
                        if let Some(sender) = &relay { let _ = sender.send(event); }
                        else { match event {
                            WatchEvent::Added(id) => println!("wireless display added: {id}"),
                            WatchEvent::Updated(id) => println!("wireless display updated: {id}"),
                            WatchEvent::Removed(id) => println!("wireless display removed: {id}"),
                            WatchEvent::Completed => println!("wireless display enumeration completed"),
                        } }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        }
        let stopped = if hr >= 0 { unsafe { ((*vt).stop)(watcher) } } else { 0 };
        let mut finished = hr < 0 || stopped < 0;
        if stopped >= 0 && hr >= 0 {
            for _ in 0..20 {
                let mut state = 0i32;
                let result = unsafe { ((*vt).get_status)(watcher, &mut state) };
                if result < 0 || matches!(state, 4 | 5) { finished = result >= 0; break; }
                unsafe { Sleep(100); }
            }
        }
        let mut removal_error = 0;
        for (index, token) in tokens.iter().enumerate() {
            let result = unsafe { removes[index](watcher, *token) };
            if result < 0 { removal_error = result; }
        }
        for handler in handlers { unsafe { handler_release(handler); } }
        unsafe { release(watcher); }
        if hr < 0 { Err(format!("DeviceWatcher.Start failed: {hr:#x}")) }
        else if stopped < 0 { Err(format!("DeviceWatcher.Stop failed: {stopped:#x}")) }
        else if removal_error < 0 { Err(format!("DeviceWatcher event removal failed: {removal_error:#x}")) }
        else if !finished { Err("DeviceWatcher did not stop within two seconds".into()) }
        else { Ok(()) }
    })();
    unsafe { RoUninitialize(); }
    result
}

unsafe fn utf16(pointer: *const u16, limit: usize) -> String {
    if pointer.is_null() { return String::new(); }
    let mut n = 0;
    while n < limit && *pointer.add(n) != 0 { n += 1; }
    String::from_utf16_lossy(std::slice::from_raw_parts(pointer, n))
}

unsafe fn property_string(p: &Property) -> Option<String> {
    if p.kind != 0x12 || p.data.is_null() || p.bytes < 2 || p.bytes > 65536 || p.bytes % 2 != 0 { return None; }
    let count = (p.bytes / 2) as usize;
    let text = std::slice::from_raw_parts(p.data as *const u16, count);
    Some(String::from_utf16_lossy(&text[..text.iter().position(|&c| c == 0).unwrap_or(count)]))
}

unsafe fn has_miracast(p: &Property) -> bool {
    if p.kind != 0x2012 || p.data.is_null() || p.bytes < 4 || p.bytes > 65536 || p.bytes % 2 != 0 { return false; }
    let words = std::slice::from_raw_parts(p.data as *const u16, (p.bytes / 2) as usize);
    let mut start = 0;
    while start < words.len() {
        let end = start + words[start..].iter().position(|&v| v == 0).unwrap_or(words.len() - start);
        if end == start { break; }
        if String::from_utf16_lossy(&words[start..end]).eq_ignore_ascii_case("Miracast") { return true; }
        start = end + 1;
    }
    false
}

fn devices() -> Result<Vec<(String, String)>, String> {
    let keys = [CompoundKey { key: DEVICE_NAME, store: 0, locale: null() },
        CompoundKey { key: WFD_SERVICES, store: 0, locale: null() }];
    let mut count = 0u32;
    let mut objects: *const Device = null();
    let hr = unsafe { DevGetObjects(5, 0, keys.len() as u32, keys.as_ptr(), 0, null(), &mut count, &mut objects) };
    if hr < 0 { return Err(format!("AEP enumeration failed: {hr:#x}")); }
    let mut found = Vec::new();
    if count <= 10000 && !objects.is_null() {
        unsafe {
            let entries = std::slice::from_raw_parts(objects, count as usize);
            for entry in entries {
                if entry.count > 256 || entry.properties.is_null() { continue; }
                let props = std::slice::from_raw_parts(entry.properties, entry.count as usize);
                if !props.iter().any(|p| p.key.key == WFD_SERVICES && has_miracast(p)) { continue; }
                let name = props.iter().find(|p| p.key.key == DEVICE_NAME).and_then(|p| property_string(p)).unwrap_or_default();
                let id = utf16(entry.id, 32768);
                if !id.is_empty() { found.push((id, name)); }
            }
        }
    }
    unsafe { if !objects.is_null() { DevFreeObjects(count, objects); } }
    if count > 10000 { return Err("AEP enumeration exceeded limit".into()); }
    Ok(found)
}

fn known_build() -> bool {
    let mut version: Version = unsafe { zeroed() };
    version.size = size_of::<Version>() as u32;
    if unsafe { RtlGetVersion(&mut version) } < 0 { return false; }
    crate::known_build(version.build) && size_of::<usize>() == 8
}

fn display_config(flags: u32) -> Result<(Vec<DisplayPath>, Vec<DisplayMode>), String> {
    for _ in 0..3 {
        let mut path_count = 0;
        let mut mode_count = 0;
        let error = unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
        if error != 0 { return Err(format!("GetDisplayConfigBufferSizes failed: {error}")); }
        if path_count > 256 || mode_count > 1024 { return Err("display configuration exceeded limit".into()); }
        let mut paths = vec![DisplayPath {
            source: SourceInfo { adapter: [0; 2], id: 0, mode: 0, status: 0 },
            target: TargetInfo { adapter: [0; 2], id: 0, mode: 0, technology: 0, rotation: 0, scaling: 0,
                refresh_numerator: 0, refresh_denominator: 0, scanline: 0, available: 0, status: 0 },
            flags: 0,
        }; path_count as usize];
        let mut modes = (0..mode_count).map(|_| DisplayMode { words: [0; 8] }).collect::<Vec<_>>();
        let error = unsafe { QueryDisplayConfig(flags, &mut path_count, paths.as_mut_ptr(), &mut mode_count,
            modes.as_mut_ptr(), null_mut()) };
        if error == 122 { continue; }
        if error != 0 { return Err(format!("QueryDisplayConfig failed: {error}")); }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        return Ok((paths, modes));
    }
    Err("display configuration changed during query".into())
}

fn available_targets() -> Result<Vec<(i64, u32, u32)>, String> {
    Ok(display_config(1)?.0.iter().filter(|p| p.target.available != 0)
        .map(|p| (i64::from(p.target.adapter[1] as i32) << 32 | i64::from(p.target.adapter[0]), p.target.id, p.target.technology)).collect())
}

type Open = unsafe extern "system" fn(*const u16, *const SessionParameters, *mut Handle) -> u32;
type Connect = unsafe extern "system" fn(Handle, *const ConnectionParameters) -> u32;
type Disconnect = unsafe extern "system" fn(Handle) -> u32;
type Close = unsafe extern "system" fn(Handle) -> u32;
type QueryStatus = unsafe extern "system" fn(Handle, *mut u32, *mut *mut c_void) -> u32;
type FreeMemory = unsafe extern "system" fn(*mut c_void);
type GetOpenSessionList = unsafe extern "system" fn(*mut *mut u8) -> u32;

fn open_sessions(library: &Library) -> Result<Vec<(String, u32)>, String> {
    let get: GetOpenSessionList = unsafe { library.proc(b"WFDSConMgrGetOpenSessionList\0")? };
    let free: FreeMemory = unsafe { library.proc(b"WFDSConMgrFreeMemory\0")? };
    let mut blob: *mut u8 = null_mut();
    let status = unsafe { get(&mut blob) };
    if status != 0 { return Err(format!("GetOpenSessionList failed: {status:#x}")); }
    if blob.is_null() { return Err("GetOpenSessionList returned no record".into()); }
    let result = (|| {
        let total = unsafe { std::ptr::read_unaligned(blob.add(4) as *const u32) } as usize;
        let count = unsafe { std::ptr::read_unaligned(blob.add(8) as *const u32) } as usize;
        if total < 12 || total > 1024 * 1024 || count > 256 || 12 + count * 28 > total {
            return Err("invalid wireless session list size".into());
        }
        let mut sessions = Vec::new();
        for index in 0..count {
            let entry = 12 + index * 28;
            let offset = unsafe { std::ptr::read_unaligned(blob.add(entry) as *const u32) } as usize;
            let length = unsafe { std::ptr::read_unaligned(blob.add(entry + 4) as *const u32) } as usize;
            let state = unsafe { std::ptr::read_unaligned(blob.add(entry + 8) as *const u32) };
            if length == 0 || length % 2 != 0 || offset % 2 != 0 || offset < 12
                || offset.checked_add(length).map_or(true, |end| end > total) { continue; }
            let words = unsafe { std::slice::from_raw_parts(blob.add(offset) as *const u16, length / 2) };
            let id = String::from_utf16_lossy(words).trim_end_matches('\0').to_string();
            if !id.is_empty() { sessions.push((id, state)); }
        }
        Ok(sessions)
    })();
    unsafe { free(blob.cast()); }
    result
}

#[repr(C)]
struct SessionParameters {
    options: u8,
    reserved: [u8; 7],
    callback: unsafe extern "system" fn(*const SessionEvent, *mut c_void),
    context: *mut c_void,
    flags: u8,
    origin: u8,
    tail: [u8; 6],
}
#[repr(C)]
struct ConnectionParameters { enable: u8, reserved: [u8; 3], preference: u32, mode: u32, correlation: Guid }
#[repr(C)]
struct SessionEvent { reserved: u32, kind: u32, detail: u32, reason: u32 }
struct SessionSignal { kind: AtomicU32, detail: AtomicU32, reason: AtomicU32 }
const _: [(); 32] = [(); size_of::<SessionParameters>()];
const _: [(); 28] = [(); size_of::<ConnectionParameters>()];

unsafe extern "system" fn on_session(event: *const SessionEvent, context: *mut c_void) {
    if event.is_null() || context.is_null() { return; }
    let state = &*(context as *const SessionSignal);
    let kind = (*event).kind;
    if matches!(kind, 0 | 4 | 6 | 8 | 11) {
        state.detail.store((*event).detail, Ordering::Release);
        state.reason.store((*event).reason, Ordering::Release);
        state.kind.store(kind, Ordering::Release);
    }
}

struct Library(Handle);
impl Library {
    fn open() -> Result<Self, String> {
        let module = unsafe { LoadLibraryW(wide("WFDSConMgr.dll").as_ptr()) };
        if module.is_null() { Err("WFDSConMgr.dll unavailable".into()) } else { Ok(Self(module)) }
    }
    unsafe fn proc<T: Copy>(&self, name: &'static [u8]) -> Result<T, String> {
        let pointer = GetProcAddress(self.0, name.as_ptr().cast());
        if pointer.is_null() { return Err(format!("missing export: {}", String::from_utf8_lossy(name))); }
        Ok(std::mem::transmute_copy(&pointer))
    }
}
impl Drop for Library { fn drop(&mut self) { unsafe { FreeLibrary(self.0); } } }

fn transport(id: &str, seconds: u32, disconnect_only: bool, topology: Option<u32>,
    cancel: Option<&AtomicBool>, progress: Option<Sender<PanelUpdate>>) -> Result<(), String> {
    if !known_build() { return Err("private transport requires Windows build 26200 x64".into()); }
    let library = Library::open()?;
    let saved = if topology.is_some() { Some(display_config(2)?) } else { None };
    let before = if topology.is_some() { available_targets()? } else { Vec::new() };
    if disconnect_only && !open_sessions(&library)?.iter().any(|(existing, _)| existing == id) {
        return Err("this AEP has no open wireless-display session".into());
    }
    let open: Open = unsafe { library.proc(b"WFDSConMgrOpenSessionContext\0")? };
    let connect: Connect = unsafe { library.proc(b"WFDSConMgrConnect\0")? };
    let disconnect: Disconnect = unsafe { library.proc(b"WFDSConMgrDisconnect\0")? };
    let close: Close = unsafe { library.proc(b"WFDSConMgrCloseSessionContext\0")? };
    let query: QueryStatus = unsafe { library.proc(b"WFDSConMgrQueryStatus\0")? };
    let free: FreeMemory = unsafe { library.proc(b"WFDSConMgrFreeMemory\0")? };
    let state = SessionSignal {
        kind: AtomicU32::new(u32::MAX), detail: AtomicU32::new(0), reason: AtomicU32::new(0),
    };
    let params = SessionParameters { options: 1, reserved: [0; 7], callback: on_session,
        context: (&state as *const SessionSignal).cast_mut().cast(), flags: 1, origin: 1, tail: [0; 6] };
    let mut session: Handle = null_mut();
    let status = unsafe { open(wide(id).as_ptr(), &params, &mut session) };
    if status != 0 || session.is_null() { return Err(format!("open wireless session failed: {status:#x}")); }
    let result = if disconnect_only {
        let status = unsafe { disconnect(session) };
        if status != 0 { Err(format!("disconnect failed: {status:#x}")) } else { Ok(()) }
    } else {
        let request = ConnectionParameters { enable: 1, reserved: [0; 3], preference: 255, mode: 0,
            correlation: Guid { a: 0, b: 0, c: 0, d: [0; 8] } };
        let status = unsafe { connect(session, &request) };
        if status != 0 {
            let cleanup = unsafe { disconnect(session) };
            if cleanup != 0 { Err(format!("connect failed: {status:#x}; disconnect failed: {cleanup:#x}")) }
            else { Err(format!("connect failed: {status:#x}")) }
        } else {
            let deadline = Instant::now() + Duration::from_secs(seconds as u64);
            while Instant::now() < deadline && !cancel.map_or(false, |flag| flag.load(Ordering::Acquire)) {
                let observed = state.kind.load(Ordering::Acquire);
                if matches!(observed, 0 | 4 | 6 | 8 | 11) { break; }
                unsafe { Sleep(100); }
            }
            let final_state = state.kind.load(Ordering::Acquire);
            println!("wireless session state: {}", if final_state == 11 { "connected" }
                else if final_state == 0 { "pairing required" }
                else if final_state == 6 { "failed" } else if matches!(final_state, 4 | 8) { "disconnected" } else { "timed out" });
            if final_state == 6 {
                println!("wireless failure: status {:#x}, reason {:#x}",
                    state.detail.load(Ordering::Acquire), state.reason.load(Ordering::Acquire));
            }
            let mut count = 0u32;
            let mut statuses: *mut c_void = null_mut();
            let query_result = unsafe { query(session, &mut count, &mut statuses) };
            let connected = if query_result == 0 && count > 0 && !statuses.is_null() {
                let value = unsafe { std::ptr::read_unaligned((statuses as *const u8).add(4) as *const u32) };
                println!("wireless status: {value}");
                value == 4
            } else { false };
            if !statuses.is_null() { unsafe { free(statuses); } }
            if final_state == 11 && connected {
                if let Some(sender) = &progress { let _ = sender.send(PanelUpdate::Connected); }
            }
            let mut applied = false;
            let mut layout_error = None;
            if final_state == 11 && connected {
                if let Some(choice) = topology {
                    let target_deadline = Instant::now() + Duration::from_secs(20);
                    let mut appeared = false;
                    while Instant::now() < target_deadline {
                        match available_targets() {
                            Ok(now) => {
                                if now.iter().any(|target| !before.contains(target)) {
                                    appeared = true;
                                    break;
                                }
                            }
                            Err(error) => { layout_error = Some(error); break; }
                        }
                        unsafe { Sleep(250); }
                    }
                    if !appeared && layout_error.is_none() {
                        layout_error = Some("connected receiver did not appear as a new active display".into());
                    }
                    if appeared {
                        let error = unsafe { SetDisplayConfig(0, null(), 0, null(), choice | 0x80) };
                        if error != 0 { layout_error = Some(format!("SetDisplayConfig failed: {error}")); }
                        else { applied = true; }
                    }
                }
                println!("wireless display connected; keeping session until the requested duration ends");
                while Instant::now() < deadline && state.kind.load(Ordering::Acquire) == 11
                    && !cancel.map_or(false, |flag| flag.load(Ordering::Acquire)) { unsafe { Sleep(100); } }
            }
            let stop = unsafe { disconnect(session) };
            let restore = if applied {
                let (paths, modes) = saved.as_ref().expect("snapshot exists when topology changed");
                let first = unsafe { SetDisplayConfig(paths.len() as u32, paths.as_ptr(), modes.len() as u32,
                    modes.as_ptr(), 0x20 | 0x80) };
                if first == 0 { 0 } else { unsafe { SetDisplayConfig(paths.len() as u32, paths.as_ptr(), modes.len() as u32,
                    modes.as_ptr(), 0x20 | 0x80 | 0x400) } }
            } else { 0 };
            if stop != 0 { Err(format!("cleanup disconnect failed: {stop:#x}")) }
            else if restore != 0 { Err(format!("display topology restore failed: {restore}")) }
            else if let Some(error) = layout_error { Err(error) }
            else if final_state != 11 || !connected {
                Err(format!("wireless session did not connect (event {final_state}, query {query_result:#x})"))
            }
            else { Ok(()) }
        }
    };
    let closed = unsafe { close(session) };
    with_cleanup(result, if closed == 0 { Ok(()) }
        else { Err(format!("close wireless session failed: {closed:#x}")) })
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args == ["show"] { return show(); }
    if args.is_empty() || (args.len() == 1 && args[0] == "list") {
        let found = devices()?;
        for (id, name) in &found { println!("{}: {}", if name.is_empty() { "Wireless display" } else { name }, id); }
        if found.is_empty() { println!("wireless displays: none discovered"); }
        if known_build() {
            let library = Library::open()?;
            for (id, state) in open_sessions(&library)? { println!("open wireless session: {id}, state {state}"); }
        }
        return Ok(());
    }
    if let [command, flag, seconds] = args {
        if command == "scan" && flag == "--seconds" {
            let n: u32 = seconds.parse().map_err(|_| "seconds must be an integer")?;
            if !(1..=30).contains(&n) { return Err("seconds must be in 1..30".into()); }
            scan(n, None, None)?;
            let found = devices()?;
            for (id, name) in &found { println!("{}: {}", if name.is_empty() { "Wireless display" } else { name }, id); }
            if found.is_empty() { println!("wireless displays: none discovered"); }
            return Ok(());
        }
    }
    let found = devices()?;
    match args {
        [command, id, flag, seconds] if command == "connect" && flag == "--seconds" => {
            let n: u32 = seconds.parse().map_err(|_| "seconds must be an integer")?;
            if !(1..=120).contains(&n) { return Err("seconds must be in 1..120".into()); }
            if !known_build() { return Err("private transport requires Windows build 26200 x64".into()); }
            if !found.iter().any(|(candidate, _)| candidate == id) { return Err("AEP ID is not in the current Miracast list".into()); }
            let created = pair_device(id, None)?;
            let connected = transport(id, n, false, None, None, None);
            let cleanup = if created { unpair_device(id) } else { Ok(()) };
            with_cleanup(connected, cleanup)
        }
        [command, id, flag, seconds, choice]
            if command == "connect" && flag == "--seconds" && matches!(choice.as_str(), "--extend" | "--clone") => {
            let n: u32 = seconds.parse().map_err(|_| "seconds must be an integer")?;
            if !(1..=120).contains(&n) { return Err("seconds must be in 1..120".into()); }
            if !known_build() { return Err("private transport requires Windows build 26200 x64".into()); }
            if !found.iter().any(|(candidate, _)| candidate == id) { return Err("AEP ID is not in the current Miracast list".into()); }
            let created = pair_device(id, None)?;
            let connected = transport(id, n, false, Some(if choice == "--extend" { 4 } else { 2 }), None, None);
            let cleanup = if created { unpair_device(id) } else { Ok(()) };
            with_cleanup(connected, cleanup)
        }
        [command, id] if command == "disconnect" => transport(id, 0, true, None, None, None),
        _ => Err(concat!("usage: miracast [list | show | scan --seconds 1..30 | ",
            "connect <AEP-ID> --seconds 1..120 [--extend|--clone] | disconnect <AEP-ID>]").into()),
    }
}
