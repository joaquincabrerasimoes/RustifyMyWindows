//! Packaged activation observation and timed lifecycle experiments for build 26200.
use std::ffi::c_void;
use std::marker::PhantomData;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

type Hstring = *mut c_void;
type Hwnd = isize;
type Handle = isize;
const S_OK: i32 = 0;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const APPMODEL_ERROR_NO_APPLICATION: i32 = 15703;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IAGILE_OBJECT: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const IID_IDEFERRAL: Guid = Guid(0xd6269732, 0x3b7f, 0x46a7, [0xb4, 0x0b, 0x4f, 0xdc, 0xa2, 0xa2, 0xc6, 0x93]);
const IID_ACTIVATING_HANDLER: Guid = Guid(0xfb5ecc74, 0x784b, 0x53f4, [0x9c, 0x25, 0x9e, 0x62, 0x4f, 0x30, 0x60, 0x80]);
const IID_COMPLETED_HANDLER: Guid = Guid(0x7316c50c, 0xbf3c, 0x56c6, [0xa5, 0xd1, 0x31, 0x00, 0x3e, 0x3c, 0x3f, 0x56]);
const IID_WATCHER_STATICS: Guid = Guid(0xe4aec9a6, 0x9a66, 0x4746, [0xb3, 0x3d, 0x03, 0xaf, 0x1c, 0xbb, 0xd3, 0x48]);
const IID_WATCHER: Guid = Guid(0xd412c9f3, 0x201a, 0x40d5, [0xac, 0x50, 0x1e, 0x2d, 0x71, 0x00, 0x50, 0xc4]);
const IID_ACTIVATING_ARGS: Guid = Guid(0xffbd4254, 0x8ffc, 0x4e94, [0xa3, 0x59, 0x8f, 0x77, 0xd1, 0x5c, 0x89, 0x6b]);
const IID_COMPLETED_ARGS: Guid = Guid(0x540b7bfb, 0xd1f5, 0x49f7, [0x8a, 0x7a, 0xf7, 0x6f, 0xa3, 0xc3, 0xd2, 0xf7]);
const IID_WINDOW_STATICS: Guid = Guid(0x5e75aba7, 0xc424, 0x4076, [0x9d, 0x47, 0x40, 0x9a, 0x1e, 0xda, 0x08, 0x7f]);
const IID_WINDOW_WATCHER: Guid = Guid(0xc5230dad, 0x4d49, 0x4c07, [0xaa, 0xfa, 0x7b, 0xaf, 0xbb, 0xff, 0x72, 0xb0]);
const IID_WINDOW_HANDLER: Guid = Guid(0x07897eb6, 0xef65, 0x59dc, [0xb8, 0xb5, 0xd9, 0x1c, 0xfe, 0xd1, 0xf0, 0xc7]);
const IID_WINDOW_CHANGED_ARGS: Guid = Guid(0x317be656, 0xa8be, 0x48a0, [0x95, 0xc9, 0xcd, 0x02, 0x91, 0x5b, 0xc9, 0xde]);
const IID_WINDOW: Guid = Guid(0x4f6719dc, 0x762f, 0x41da, [0xb4, 0xe8, 0xd3, 0xa0, 0x37, 0xbc, 0xa5, 0x83]);
const IID_UNIVERSAL_WATCHER: Guid = Guid(0x05794c5e, 0xe0da, 0x40a2, [0xb4, 0x2f, 0xc6, 0xb1, 0x09, 0xda, 0x71, 0xc2]);
const IID_REQUESTED_HANDLER: Guid = Guid(0x68158efb, 0xaf2e, 0x5d41, [0x9d, 0xfc, 0xae, 0x7e, 0xc6, 0x90, 0x93, 0x45]);
const IID_APP_MODEL_REQUEST: Guid = Guid(0x30240936, 0x5df4, 0x51d0, [0xb3, 0x5f, 0xc8, 0x6b, 0x5b, 0x7a, 0xaf, 0x22]);
const IID_APP_MODEL_EVENT: Guid = Guid(0x754cf58a, 0x00db, 0x5c0c, [0x9a, 0x7b, 0x35, 0x3c, 0x82, 0xb5, 0x97, 0x7c]);
const IID_MAP_STRING_OBJECT: Guid = Guid(0x1b0d3570, 0x0877, 0x5ec2, [0x8a, 0x2c, 0x3b, 0x95, 0x39, 0x50, 0x6a, 0xca]);
const IID_PROPERTY_VALUE: Guid = Guid(0x4bd682dd, 0x7554, 0x40e9, [0x9a, 0x9b, 0x82, 0x65, 0x4e, 0xde, 0x7e, 0x62]);
const IID_PROPERTY_STATICS: Guid = Guid(0x629bdbc8, 0xd932, 0x4ff4, [0x96, 0xb9, 0x8d, 0x96, 0xc5, 0xc1, 0xe8, 0x58]);
const IID_IASYNC_INFO: Guid = Guid(0x00000036, 0x0000, 0x0000, [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46]);
const IID_LIFECYCLE_STATICS: Guid = Guid(0x6c691047, 0x8db8, 0x5d6e, [0xa3, 0x82, 0xae, 0x35, 0xac, 0xda, 0x1d, 0xd5]);
const IID_LIFECYCLE_MANAGER: Guid = Guid(0x767b935e, 0x5f5c, 0x512c, [0x87, 0x4e, 0x19, 0x62, 0x6d, 0x2a, 0x46, 0xfd]);
const IID_LIFECYCLE_WATCHER: Guid = Guid(0x6312d482, 0x13f2, 0x593b, [0xac, 0x52, 0x46, 0xa1, 0x8d, 0xc1, 0x2f, 0xdc]);
const IID_LIFECYCLE_CONTEXT: Guid = Guid(0xfc760dc3, 0x9c96, 0x583d, [0xac, 0x66, 0x31, 0x03, 0xa9, 0xe1, 0xc1, 0xc0]);
const IID_LIFECYCLE_ACTIVATING_ARGS: Guid = Guid(0x85f29958, 0x409d, 0x5462, [0x90, 0xbd, 0x8d, 0x4d, 0x5f, 0xe1, 0x21, 0x0b]);
const IID_LIFECYCLE_REQUESTED_ARGS: Guid = Guid(0x8f8adce4, 0x1ac7, 0x559f, [0xa9, 0x04, 0x6d, 0x87, 0x3a, 0x22, 0x6d, 0xd6]);
const IID_LIFECYCLE_ACTIVATING_HANDLER: Guid = Guid(0xbba2341e, 0x5f6a, 0x5471, [0x98, 0x88, 0x11, 0x83, 0xb5, 0x2b, 0x8f, 0xd6]);
const IID_LIFECYCLE_REQUESTED_HANDLER: Guid = Guid(0x1b592477, 0x7baa, 0x51d9, [0xa2, 0xd0, 0x04, 0x9a, 0x51, 0x25, 0x3b, 0xfe]);

#[repr(C)]
struct InspectableVtable {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_iids: usize,
    get_runtime_class_name: usize,
    get_trust_level: usize,
}
#[repr(C)]
struct StaticsVtable {
    base: InspectableVtable,
    create_watcher: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct WindowStaticsVtable {
    base: InspectableVtable,
    create_watcher: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    destroy_window: usize,
    find_all: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct AsyncInfoVtable {
    base: InspectableVtable,
    get_id: usize,
    get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
}
#[repr(C)]
struct AsyncOperationVtable {
    base: InspectableVtable,
    put_completed: usize, get_completed: usize,
    get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct WindowVectorVtable {
    base: InspectableVtable,
    get_at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    size: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}
#[repr(C)]
struct WindowWatcherVtable {
    base: InspectableVtable,
    add_enumeration: usize, remove_enumeration: usize,
    add_stopped: usize, remove_stopped: usize,
    add_added: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_added: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    add_removed: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_removed: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    add_occlusion: usize, remove_occlusion: usize,
    add_order: usize, remove_order: usize,
    add_visibility: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_visibility: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    get_status: usize,
    start: unsafe extern "system" fn(*mut c_void) -> i32,
    stop: unsafe extern "system" fn(*mut c_void) -> i32,
}
#[repr(C)]
struct UniversalWatcherVtable {
    base: InspectableVtable,
    add_requested: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_requested: unsafe extern "system" fn(*mut c_void, i64) -> i32,
}
#[repr(C)]
struct AppModelEventVtable {
    base: InspectableVtable,
    window_id: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}
#[repr(C)]
struct AppModelRequestVtable {
    base: InspectableVtable,
    get_handled: usize, put_handled: usize,
    get_request_id: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32,
    get_deferral: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct DeferralVtable {
    base: InspectableVtable,
    complete: unsafe extern "system" fn(*mut c_void) -> i32,
}
#[repr(C)]
struct WindowChangedVtable {
    base: InspectableVtable,
    get_window: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct WindowVtable {
    base: InspectableVtable,
    get_app_model: usize, get_display_id: usize, get_display_regions: usize, get_experience_id: usize,
    get_id: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_kind: usize, get_occlusion: usize, get_order_region: usize,
    get_pid: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_propagatable: usize,
    get_properties: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    get_visibility: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
}
#[repr(C)]
struct WatcherVtable {
    base: InspectableVtable,
    add_activating: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_activating: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    add_component: usize,
    remove_component: usize,
    add_completed: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_completed: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    add_enumeration: usize,
    remove_enumeration: usize,
    add_stopped: usize,
    remove_stopped: usize,
    get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
    start: unsafe extern "system" fn(*mut c_void) -> i32,
    stop: unsafe extern "system" fn(*mut c_void) -> i32,
}
#[repr(C)]
struct ActivatingArgsVtable {
    base: InspectableVtable,
    activation_id: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32,
    app_id: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> i32,
    capacity: usize,
    caller_window_id: usize,
    component: unsafe extern "system" fn(*mut c_void, *mut Guid) -> i32,
    context_buffer: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    contract_id: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> i32,
    host_id: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32,
    options: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    activate_as_user: usize,
    run_as_user: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32,
    auxiliary: usize,
    put_error: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    put_handled: unsafe extern "system" fn(*mut c_void, u8) -> i32,
}
struct ActivationCompletion {
    args: *mut c_void,
    vtable: *const ActivatingArgsVtable,
    done: bool,
}
impl ActivationCompletion {
    fn finish(&mut self, status: i32) {
        if self.done { return; }
        self.done = true;
        unsafe {
            let vt = &*self.vtable;
            let _ = (vt.put_error)(self.args, status);
            let _ = (vt.put_handled)(self.args, 1);
        }
    }
}
impl Drop for ActivationCompletion {
    fn drop(&mut self) { self.finish(E_FAIL); }
}
#[repr(C)]
struct MapVtable {
    base: InspectableVtable,
    lookup: unsafe extern "system" fn(*mut c_void, Hstring, *mut *mut c_void) -> i32,
    size: usize,
    has_key: unsafe extern "system" fn(*mut c_void, Hstring, *mut u8) -> i32,
    get_view: usize,
    insert: unsafe extern "system" fn(*mut c_void, Hstring, *mut c_void, *mut u8) -> i32,
    remove: unsafe extern "system" fn(*mut c_void, Hstring) -> i32,
}
struct MarshaledWindow(usize);
unsafe impl Send for MarshaledWindow {}
impl Drop for MarshaledWindow {
    fn drop(&mut self) {
        if self.0 != 0 {
            let mut raw = null_mut();
            unsafe { CoGetInterfaceAndReleaseStream(self.0 as *mut c_void, &IID_WINDOW, &mut raw); }
            drop(Com(raw));
            self.0 = 0;
        }
    }
}
static ATTACHED_WINDOWS: Mutex<Vec<(u32, MarshaledWindow)>> = Mutex::new(Vec::new());
#[repr(C)]
struct PropertyStaticsVtable {
    base: InspectableVtable,
    before_uint32: [usize; 5],
    create_uint32: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    before_guid: [usize; 8],
    create_guid: unsafe extern "system" fn(*mut c_void, Guid, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct PropertyValueVtable {
    base: InspectableVtable,
    before_uint32: [usize; 6],
    get_uint32: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    before_boolean: [usize; 5],
    get_boolean: unsafe extern "system" fn(*mut c_void, *mut u8) -> i32,
    get_string: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> i32,
}
#[repr(C)]
struct CompletedArgsVtable {
    base: InspectableVtable,
    activation_id: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32,
}
#[repr(C)]
struct HandlerVtable {
    query: unsafe extern "system" fn(*mut Handler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut Handler) -> u32,
    release: unsafe extern "system" fn(*mut Handler) -> u32,
    invoke: unsafe extern "system" fn(*mut Handler, *mut c_void, *mut c_void) -> i32,
}
#[repr(C)]
struct Handler {
    vtable: *const HandlerVtable,
    refs: AtomicU32,
    kind: u8,
    owned: bool,
}
unsafe extern "system" fn handler_query(this: *mut Handler, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if this.is_null() || iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*this;
    let requested = &*iid;
    let handler_iid = match b.kind {
        0 => IID_ACTIVATING_HANDLER, 1 => IID_COMPLETED_HANDLER, 5 => IID_REQUESTED_HANDLER, _ => IID_WINDOW_HANDLER,
    };
    if *requested != IID_IUNKNOWN && *requested != IID_IAGILE_OBJECT && *requested != handler_iid {
        return E_NOINTERFACE;
    }
    handler_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn handler_add_ref(this: *mut Handler) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn handler_release(this: *mut Handler) -> u32 {
    let b = &*this;
    let remaining = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this));
    }
    remaining
}
unsafe extern "system" fn handler_invoke(this: *mut Handler, _: *mut c_void, args: *mut c_void) -> i32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { handler_invoke_inner(this, args) })).unwrap_or(E_FAIL)
}
fn activation_background(args: *mut c_void, vt: &ActivatingArgsVtable) -> Result<bool, String> {
    let mut raw = null_mut();
    let hr = unsafe { (vt.context_buffer)(args, &mut raw) };
    if hr < 0 { return Err(format!("get_ContextBuffer: {hr:#010x}")); }
    if raw.is_null() { return Ok(false); }
    let set = Com(raw);
    let map = set.query(&IID_MAP_STRING_OBJECT)?;
    let key = HString::new("IsBackgroundLifecycleApp")?;
    let mvt = unsafe { &*(*(map.0 as *mut *const MapVtable)) };
    let mut raw_value = null_mut();
    let hr = unsafe { (mvt.lookup)(map.0, key.0, &mut raw_value) };
    if hr == 0x8000_000bu32 as i32 || hr == E_FAIL || hr == 0x8007_0002u32 as i32 { return Ok(false); }
    if hr < 0 { return Err(format!("IsBackgroundLifecycleApp lookup: {hr:#010x}")); }
    if raw_value.is_null() { return Ok(false); }
    let value = Com(raw_value).query(&IID_PROPERTY_VALUE)?;
    let vvt = unsafe { &*(*(value.0 as *mut *const PropertyValueVtable)) };
    let mut background = 0;
    let hr = unsafe { (vvt.get_boolean)(value.0, &mut background) };
    if hr < 0 { Err(format!("IsBackgroundLifecycleApp Boolean: {hr:#010x}")) } else { Ok(background != 0) }
}
fn activation_experience(args: *mut c_void, vt: &ActivatingArgsVtable) -> Result<String, String> {
    let mut raw = null_mut();
    let hr = unsafe { (vt.context_buffer)(args, &mut raw) };
    if hr < 0 { return Err(format!("get_ContextBuffer: {hr:#010x}")); }
    if raw.is_null() { return Ok(String::new()); }
    let map = Com(raw).query(&IID_MAP_STRING_OBJECT)?;
    let key = HString::new("ExperienceId")?;
    let mvt = unsafe { &*(*(map.0 as *mut *const MapVtable)) };
    let mut raw_value = null_mut();
    let hr = unsafe { (mvt.lookup)(map.0, key.0, &mut raw_value) };
    if hr == 0x8000_000bu32 as i32 || hr == E_FAIL || hr == 0x8007_0002u32 as i32 {
        return Ok(String::new());
    }
    if hr < 0 { return Err(format!("ExperienceId lookup: {hr:#010x}")); }
    if raw_value.is_null() { return Ok(String::new()); }
    let value = Com(raw_value).query(&IID_PROPERTY_VALUE)?;
    let vvt = unsafe { &*(*(value.0 as *mut *const PropertyValueVtable)) };
    let mut raw_text = null_mut();
    let hr = unsafe { (vvt.get_string)(value.0, &mut raw_text) };
    if hr < 0 { return Err(format!("ExperienceId string: {hr:#010x}")); }
    let text = HString(raw_text);
    if text.0.is_null() { return Ok(String::new()); }
    let mut len = 0;
    let ptr = unsafe { WindowsGetStringRawBuffer(text.0, &mut len) };
    if ptr.is_null() { return Ok(String::new()); }
    let units = unsafe { std::slice::from_raw_parts(ptr, len as usize) };
    Ok(String::from_utf16_lossy(units))
}
fn set_window_properties(window: *mut c_void, vt: &WindowVtable, window_id: u32, context_id: u32,
    component: Guid) -> Result<(), String> {
    if ATTACHED_WINDOWS.lock().map_err(|_| "window cleanup registry poisoned")?
        .iter().any(|(id, _)| *id == window_id) { return Ok(()); }
    let mut raw = null_mut();
    let hr = unsafe { (vt.get_properties)(window, &mut raw) };
    if hr < 0 || raw.is_null() { return Err(format!("IWindow::Properties: {hr:#010x}")); }
    let properties = Com(raw).query(&IID_MAP_STRING_OBJECT)?;
    let map = unsafe { &*(*(properties.0 as *mut *const MapVtable)) };
    for name in ["UwpWindowContextId", "ComponentId"] {
        let key = HString::new(name)?;
        let mut present = 0;
        let hr = unsafe { (map.has_key)(properties.0, key.0, &mut present) };
        if hr < 0 { return Err(format!("check {name}: {hr:#010x}")); }
        if present != 0 { return Err(format!("window already has {name}")); }
    }
    let statics = factory("Windows.Foundation.PropertyValue", &IID_PROPERTY_STATICS)?;
    let values = unsafe { &*(*(statics.0 as *mut *const PropertyStaticsVtable)) };
    let mut raw_id = null_mut();
    let hr = unsafe { (values.create_uint32)(statics.0, context_id, &mut raw_id) };
    if hr < 0 || raw_id.is_null() { return Err(format!("PropertyValue::CreateUInt32: {hr:#010x}")); }
    let id = Com(raw_id);
    let key = HString::new("UwpWindowContextId")?;
    let mut replaced = 0;
    let hr = unsafe { (map.insert)(properties.0, key.0, id.0, &mut replaced) };
    if hr < 0 { return Err(format!("window context property: {hr:#010x}")); }
    let component_result = (|| {
        let mut raw_component = null_mut();
        let hr = unsafe { (values.create_guid)(statics.0, component, &mut raw_component) };
        if hr < 0 || raw_component.is_null() { return Err(format!("PropertyValue::CreateGuid: {hr:#010x}")); }
        let value = Com(raw_component);
        let key = HString::new("ComponentId")?;
        let hr = unsafe { (map.insert)(properties.0, key.0, value.0, &mut replaced) };
        if hr < 0 { return Err(format!("window component property: {hr:#010x}")); }
        Ok(())
    })();
    if let Err(error) = component_result {
        let _ = remove_window_properties(window, vt);
        return Err(error);
    }
    let mut stream = null_mut();
    let hr = unsafe { CoMarshalInterThreadInterfaceInStream(&IID_WINDOW, window, &mut stream) };
    if hr < 0 || stream.is_null() {
        let _ = remove_window_properties(window, vt);
        return Err(format!("marshal window for cleanup: {hr:#010x}"));
    }
    if let Ok(mut attached) = ATTACHED_WINDOWS.lock() {
        attached.push((window_id, MarshaledWindow(stream as usize)));
    } else {
        let mut ignored = null_mut();
        unsafe { CoGetInterfaceAndReleaseStream(stream, &IID_WINDOW, &mut ignored); }
        drop(Com(ignored));
        let _ = remove_window_properties(window, vt);
        return Err("window cleanup registry poisoned".into());
    }
    Ok(())
}
fn remove_window_properties(window: *mut c_void, vt: &WindowVtable) -> Result<(), String> {
    let mut raw = null_mut();
    let hr = unsafe { (vt.get_properties)(window, &mut raw) };
    if hr < 0 || raw.is_null() { return Err(format!("IWindow::Properties: {hr:#010x}")); }
    let properties = Com(raw).query(&IID_MAP_STRING_OBJECT)?;
    let map = unsafe { &*(*(properties.0 as *mut *const MapVtable)) };
    for name in ["UwpWindowContextId", "ComponentId"] {
        let key = HString::new(name)?;
        let hr = unsafe { (map.remove)(properties.0, key.0) };
        if hr < 0 && hr != 0x8000_000bu32 as i32 { return Err(format!("remove {name}: {hr:#010x}")); }
    }
    Ok(())
}
fn cleanup_window(mut item: MarshaledWindow) {
    let mut raw = null_mut();
    let stream = std::mem::replace(&mut item.0, 0);
    if stream == 0 { return; }
    let hr = unsafe { CoGetInterfaceAndReleaseStream(stream as *mut c_void, &IID_WINDOW, &mut raw) };
    if hr >= 0 && !raw.is_null() {
        let window = Com(raw);
        let vt = unsafe { &*(*(window.0 as *mut *const WindowVtable)) };
        if let Err(error) = remove_window_properties(window.0, vt) { eprintln!("window cleanup: {error}"); }
    }
}
fn cleanup_windows() {
    let attached = match ATTACHED_WINDOWS.lock() {
        Ok(mut value) => std::mem::take(&mut *value),
        Err(_) => return,
    };
    for (_, item) in attached { cleanup_window(item); }
}
unsafe fn handler_invoke_inner(this: *mut Handler, args: *mut c_void) -> i32 {
    if this.is_null() || args.is_null() { return E_POINTER; }
    let b = &*this;
    if b.kind == 0 {
        let mut typed = null_mut();
        let base = &*(*(args as *mut *const InspectableVtable));
        if (base.query)(args, &IID_ACTIVATING_ARGS, &mut typed) < 0 { return S_OK; }
        let vt = &*(*(typed as *mut *const ActivatingArgsVtable));
        let mut completion = ActivationCompletion { args: typed, vtable: vt, done: !b.owned };
        let mut id = 0;
        let mut app = null_mut();
        let got_id = (vt.activation_id)(typed, &mut id);
        let got_app = (vt.app_id)(typed, &mut app);
        let app_id = if got_app >= 0 && !app.is_null() {
            let mut len = 0;
            let ptr = WindowsGetStringRawBuffer(app, &mut len);
            if ptr.is_null() || len == 0 { None }
            else { Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len as usize))) }
        } else { None };
        if b.owned {
            let result = if got_id < 0 { Err("activation ID is unavailable".to_string()) }
            else if let Some(app_id) = app_id {
                let mut component = Guid(0, 0, 0, [0; 8]);
                let mut host_id = 0;
                let mut run_as_user = 0;
                let mut options = 0;
                let mut contract = null_mut();
                let contract_hr = (vt.contract_id)(typed, &mut contract);
                let contract = HString(contract);
                if (vt.component)(typed, &mut component) < 0
                    || (vt.host_id)(typed, &mut host_id) < 0
                    || (vt.run_as_user)(typed, &mut run_as_user) < 0
                    || (vt.options)(typed, &mut options) < 0
                    || contract_hr < 0 {
                    Err("activation identity is incomplete".to_string())
                } else {
                    let component_ui = if contract.0.is_null() { false } else {
                        let mut len = 0;
                        let ptr = WindowsGetStringRawBuffer(contract.0, &mut len);
                        !ptr.is_null() && String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len as usize)) == "Windows.ComponentUI"
                    };
                    activation_background(typed, vt).and_then(|background| activation_experience(typed, vt).and_then(|experience| {
                        crate::lifecycle::on_activating(id, app_id, host_id,
                            crate::lifecycle::Guid(component.0, component.1, component.2, component.3), run_as_user,
                            background, options, component_ui, experience)
                    }))
                }
            } else { Err("application ID is unavailable".to_string()) };
            // Unproven: E_FAIL is the fallback when HAM returns an error without a mapped activation status.
            let answer = if result.is_ok() { 0 } else { E_FAIL };
            completion.finish(answer);
            if let Err(error) = result { eprintln!("activation {id}: {error}"); }
        } else if let Some(app_id) = app_id { println!("activating id={id} app={app_id}"); }
        if !app.is_null() { WindowsDeleteString(app); }
        drop(completion);
        (vt.base.release)(typed);
    } else if b.kind == 1 {
        let mut typed = null_mut();
        let base = &*(*(args as *mut *const InspectableVtable));
        if (base.query)(args, &IID_COMPLETED_ARGS, &mut typed) >= 0 {
            let vt = &*(*(typed as *mut *const CompletedArgsVtable));
            let mut id = 0;
            if (vt.activation_id)(typed, &mut id) >= 0 { println!("activate-completed id={id}"); }
            (vt.base.release)(typed);
        }
    } else if b.kind == 5 {
        let base = &*(*(args as *mut *const InspectableVtable));
        let mut raw_event = null_mut();
        let mut raw_request = null_mut();
        let event = if (base.query)(args, &IID_APP_MODEL_EVENT, &mut raw_event) >= 0 && !raw_event.is_null() {
            Some(Com(raw_event))
        } else { None };
        let request = if (base.query)(args, &IID_APP_MODEL_REQUEST, &mut raw_request) >= 0 && !raw_request.is_null() {
            Some(Com(raw_request))
        } else { None };
        if let (Some(event), Some(request)) = (event, request) {
            let evt = &*(*(event.0 as *mut *const AppModelEventVtable));
            let req = &*(*(request.0 as *mut *const AppModelRequestVtable));
            let mut window_id = 0;
            let mut request_id = 0;
            let mut raw = null_mut();
            if (evt.window_id)(event.0, &mut window_id) >= 0
                && (req.get_request_id)(request.0, &mut request_id) >= 0 && b.owned
                && (req.get_deferral)(request.0, &mut raw) >= 0 && !raw.is_null() {
                let deferral = Com(raw);
                let agile = deferral.query(&IID_IAGILE_OBJECT);
                if agile.is_ok() {
                    let pending = crate::lifecycle::PendingDeferral::from_agile(deferral.0);
                    std::mem::forget(deferral);
                    if let Err(error) = crate::lifecycle::on_activation_requested(request_id, window_id, pending) {
                        eprintln!("activation request {request_id}: {error}");
                    }
                } else {
                    let mut stream = null_mut();
                    let hr = CoMarshalInterThreadInterfaceInStream(&IID_IDEFERRAL, deferral.0, &mut stream);
                    if hr >= 0 && !stream.is_null() {
                        let pending = crate::lifecycle::PendingDeferral::from_marshaled(stream);
                        if let Err(error) = crate::lifecycle::on_activation_requested(request_id, window_id, pending) {
                            eprintln!("activation request {request_id}: {error}");
                        }
                    } else {
                        let vt = &*(*(deferral.0 as *mut *const DeferralVtable));
                        (vt.complete)(deferral.0);
                        eprintln!("activation request {request_id}: COM marshaling failed: {hr:#010x}");
                    }
                }
            }
        }
    } else {
        let mut typed = null_mut();
        let base = &*(*(args as *mut *const InspectableVtable));
        if (base.query)(args, &IID_WINDOW_CHANGED_ARGS, &mut typed) >= 0 {
            let av = &*(*(typed as *mut *const WindowChangedVtable));
            let mut window = null_mut();
            if (av.get_window)(typed, &mut window) >= 0 && !window.is_null() {
                let base = &*(*(window as *mut *const InspectableVtable));
                let mut own_window = null_mut();
                if (base.query)(window, &IID_WINDOW, &mut own_window) >= 0 {
                    let wv = &*(*(own_window as *mut *const WindowVtable));
                    let mut pid = 0;
                    let mut window_id = 0;
                    let mut visibility = 0;
                    let id = if (wv.get_pid)(own_window, &mut pid) >= 0 { app_id_for_pid(pid) } else { None };
                    let got_window = (wv.get_id)(own_window, &mut window_id) >= 0;
                    let state = if (wv.get_visibility)(own_window, &mut visibility) >= 0 {
                        visibility.to_string()
                    } else { "unknown".into() };
                    if b.owned && got_window && b.kind == 2 {
                        if let Ok(host_id) = host_id_for_pid(pid) {
                            match crate::lifecycle::on_window_added(window_id, host_id, visibility == 1) {
                                Ok((context_id, component)) => {
                                    let component = Guid(component.0, component.1, component.2, component.3);
                                    if let Err(error) = set_window_properties(own_window, wv, window_id, context_id, component) {
                                        eprintln!("window {window_id}: {error}");
                                    }
                                }
                                Err(error) => eprintln!("window {window_id}: {error}"),
                            }
                        }
                    }
                    if b.owned && got_window {
                        match b.kind {
                            3 => {
                                let _ = crate::lifecycle::on_window_removed(window_id);
                                let removed = ATTACHED_WINDOWS.lock().ok().and_then(|mut items| {
                                    items.iter().position(|(id, _)| *id == window_id).map(|index| items.remove(index).1)
                                });
                                if let Some(item) = removed { cleanup_window(item); }
                            }
                            4 => { let _ = crate::lifecycle::on_window_visibility(window_id, visibility == 1); }
                            _ => {}
                        }
                    }
                    if let Some(id) = id {
                        println!("window-{} app={} pid={} visibility={}",
                            match b.kind { 2 => "added", 3 => "removed", _ => "visibility" }, id, pid, state);
                    }
                    (wv.base.release)(own_window);
                }
                (base.release)(window);
            }
            (av.base.release)(typed);
        }
    }
    S_OK
}
static HANDLER_VTABLE: HandlerVtable = HandlerVtable {
    query: handler_query, add_ref: handler_add_ref, release: handler_release, invoke: handler_invoke,
};
fn new_handler(kind: u8, owned: bool) -> *mut Handler {
    Box::into_raw(Box::new(Handler { vtable: &HANDLER_VTABLE, refs: AtomicU32::new(1), kind, owned }))
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(class: Hstring, iid: *const Guid, out: *mut *mut c_void) -> i32;
    fn WindowsCreateString(text: *const u16, len: u32, out: *mut Hstring) -> i32;
    fn WindowsDeleteString(value: Hstring) -> i32;
    fn WindowsGetStringRawBuffer(value: Hstring, len: *mut u32) -> *const u16;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoMarshalInterThreadInterfaceInStream(iid: *const Guid, object: *mut c_void, stream: *mut *mut c_void) -> i32;
    fn CoGetInterfaceAndReleaseStream(stream: *mut c_void, iid: *const Guid, object: *mut *mut c_void) -> i32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Hwnd;
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> i32, data: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn PeekMessageW(msg: *mut Message, hwnd: Hwnd, first: u32, last: u32, remove: u32) -> i32;
    fn TranslateMessage(msg: *const Message) -> i32;
    fn DispatchMessageW(msg: *const Message) -> isize;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetApplicationUserModelId(process: Handle, len: *mut u32, app_id: *mut u16) -> i32;
    fn LoadLibraryExW(path: *const u16, file: Handle, flags: u32) -> Handle;
    fn FreeLibrary(module: Handle) -> i32;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
}
#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *mut c_void, bytes: u32) -> i32;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(root: isize, key: *const u16, value: *const u16, flags: u32,
        kind: *mut u32, data: *mut c_void, bytes: *mut u32) -> i32;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlQueryTokenHostIdAsUlong64(token: Handle, host_id: *mut u64) -> i32;
}
#[repr(C)]
#[derive(Default)]
struct Message {
    hwnd: Hwnd, message: u32, wparam: usize, lparam: isize, time: u32, x: i32, y: i32, private: u32,
}
struct Apartment;
impl Apartment {
    fn new() -> Result<Self, String> {
        let hr = unsafe { RoInitialize(1) };
        if hr < 0 { Err(format!("RoInitialize: {hr:#010x}")) } else { Ok(Self) }
    }
}
impl Drop for Apartment { fn drop(&mut self) { unsafe { RoUninitialize(); } } }
struct HString(Hstring);
impl HString {
    fn new(text: &str) -> Result<Self, String> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let len = u32::try_from(units.len()).map_err(|_| "class name too long")?;
        let mut value = null_mut();
        let hr = unsafe { WindowsCreateString(units.as_ptr(), len, &mut value) };
        if hr < 0 { Err(format!("WindowsCreateString: {hr:#010x}")) } else { Ok(Self(value)) }
    }
}
impl Drop for HString { fn drop(&mut self) { unsafe { WindowsDeleteString(self.0); } } }
struct Com(*mut c_void);
impl Com {
    fn query(&self, iid: &Guid) -> Result<Self, String> {
        if self.0.is_null() { return Err("COM returned a null object".into()); }
        let vt = unsafe { &*(*(self.0 as *mut *const InspectableVtable)) };
        let mut out = null_mut();
        let hr = unsafe { (vt.query)(self.0, iid, &mut out) };
        if hr < 0 { return Err(format!("QueryInterface: {hr:#010x}")); }
        if out.is_null() { return Err("QueryInterface returned a null object".into()); }
        Ok(Self(out))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { let vt = &*(*(self.0 as *mut *const InspectableVtable)); (vt.release)(self.0); }
        }
    }
}
fn factory(class: &str, iid: &Guid) -> Result<Com, String> {
    let name = HString::new(class)?;
    let mut out = null_mut();
    let hr = unsafe { RoGetActivationFactory(name.0, iid, &mut out) };
    if hr < 0 { Err(format!("{class}: {hr:#010x}")) }
    else if out.is_null() { Err(format!("{class}: factory returned a null object")) }
    else { Ok(Com(out)) }
}
fn app_id_for_pid(pid: u32) -> Option<String> {
    let process = unsafe { OpenProcess(0x1000, 0, pid) };
    if process == 0 { return None; }
    let mut len = 0;
    let mut result = None;
    if unsafe { GetApplicationUserModelId(process, &mut len, null_mut()) } == 122 && len > 1 && len <= 1024 {
        let mut units = vec![0u16; len as usize];
        if unsafe { GetApplicationUserModelId(process, &mut len, units.as_mut_ptr()) } == 0 {
            let end = units.iter().position(|&x| x == 0).unwrap_or(units.len());
            result = Some(String::from_utf16_lossy(&units[..end]));
        }
    }
    unsafe { CloseHandle(process); }
    result
}
fn host_id_for_pid(pid: u32) -> Result<u64, String> {
    let name: Vec<u16> = "usermgrcli.dll".encode_utf16().chain(Some(0)).collect();
    let module = unsafe { LoadLibraryExW(name.as_ptr(), 0, 0x800) };
    if module == 0 { return Err("usermgrcli.dll is unavailable".into()); }
    let result = (|| {
        let address = unsafe { GetProcAddress(module, b"UMgrOpenProcessTokenForQuery\0".as_ptr()) };
        if address.is_null() { return Err("UMgrOpenProcessTokenForQuery is unavailable".into()); }
        let open: unsafe extern "system" fn(u32, *mut Handle) -> i32 = unsafe { std::mem::transmute(address) };
        let mut token = 0;
        let hr = unsafe { open(pid, &mut token) };
        if hr < 0 || token == 0 { return Err(format!("UMgrOpenProcessTokenForQuery: {hr:#010x}")); }
        let mut host_id = 0;
        let status = unsafe { RtlQueryTokenHostIdAsUlong64(token, &mut host_id) };
        unsafe { CloseHandle(token); }
        if status < 0 { Err(format!("RtlQueryTokenHostIdAsUlong64: {status:#010x}")) } else { Ok(host_id) }
    })();
    unsafe { FreeLibrary(module); }
    result
}
pub(crate) struct ExistingWindow {
    pub context_id: u32,
    pub window_id: u32,
    pub host_id: u64,
    pub app_id: String,
    pub visible: bool,
    _cleanup: MarshaledWindow,
}
pub(crate) fn existing_context_windows() -> Result<Vec<ExistingWindow>, String> {
    let _apartment = Apartment::new()?;
    let statics = factory("Windows.Internal.ApplicationModel.WindowManagement.WindowInProc", &IID_WINDOW_STATICS)?;
    let svt = unsafe { &*(*(statics.0 as *mut *const WindowStaticsVtable)) };
    let mut raw = null_mut();
    let hr = unsafe { (svt.find_all)(statics.0, &mut raw) };
    if hr < 0 || raw.is_null() { return Err(format!("IWindowStatics::FindAllAsync: {hr:#010x}")); }
    let operation = Com(raw);
    let info = operation.query(&IID_IASYNC_INFO)?;
    let ivt = unsafe { &*(*(info.0 as *mut *const AsyncInfoVtable)) };
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let mut state = 0;
        let hr = unsafe { (ivt.get_status)(info.0, &mut state) };
        if hr < 0 { return Err(format!("FindAllAsync Status: {hr:#010x}")); }
        if state == 1 { break; }
        if state != 0 { return Err(format!("FindAllAsync state: {state}")); }
        if Instant::now() >= deadline { return Err("FindAllAsync timed out".into()); }
        std::thread::sleep(Duration::from_millis(10));
    }
    let ovt = unsafe { &*(*(operation.0 as *mut *const AsyncOperationVtable)) };
    let mut raw = null_mut();
    let hr = unsafe { (ovt.get_results)(operation.0, &mut raw) };
    if hr < 0 || raw.is_null() { return Err(format!("FindAllAsync GetResults: {hr:#010x}")); }
    let view = Com(raw);
    let vvt = unsafe { &*(*(view.0 as *mut *const WindowVectorVtable)) };
    let mut count = 0;
    let hr = unsafe { (vvt.size)(view.0, &mut count) };
    if hr < 0 || count > 4096 { return Err(format!("FindAllAsync Size: {hr:#010x}, {count}")); }
    let mut found = Vec::new();
    let key = HString::new("UwpWindowContextId")?;
    for index in 0..count {
        let mut raw = null_mut();
        let hr = unsafe { (vvt.get_at)(view.0, index, &mut raw) };
        if hr < 0 || raw.is_null() { return Err(format!("FindAllAsync GetAt: {hr:#010x}")); }
        let window = Com(raw).query(&IID_WINDOW)?;
        let wvt = unsafe { &*(*(window.0 as *mut *const WindowVtable)) };
        let mut pid = 0;
        let mut window_id = 0;
        if unsafe { (wvt.get_pid)(window.0, &mut pid) } < 0
            || unsafe { (wvt.get_id)(window.0, &mut window_id) } < 0 { continue; }
        let mut raw_properties = null_mut();
        if unsafe { (wvt.get_properties)(window.0, &mut raw_properties) } < 0 || raw_properties.is_null() { continue; }
        let properties = Com(raw_properties).query(&IID_MAP_STRING_OBJECT)?;
        let map = unsafe { &*(*(properties.0 as *mut *const MapVtable)) };
        let mut raw_value = null_mut();
        let hr = unsafe { (map.lookup)(properties.0, key.0, &mut raw_value) };
        if hr == 0x8000_000bu32 as i32 || raw_value.is_null() { continue; }
        if hr < 0 { return Err(format!("UwpWindowContextId lookup: {hr:#010x}")); }
        let value = Com(raw_value).query(&IID_PROPERTY_VALUE)?;
        let pvt = unsafe { &*(*(value.0 as *mut *const PropertyValueVtable)) };
        let mut context_id = 0;
        if unsafe { (pvt.get_uint32)(value.0, &mut context_id) } < 0 { continue; }
        let mut visibility = 0;
        let _ = unsafe { (wvt.get_visibility)(window.0, &mut visibility) };
        let (Some(app_id), Ok(host_id)) = (app_id_for_pid(pid), host_id_for_pid(pid)) else { continue; };
        let mut stream = null_mut();
        let hr = unsafe { CoMarshalInterThreadInterfaceInStream(&IID_WINDOW, window.0, &mut stream) };
        if hr < 0 || stream.is_null() { return Err(format!("marshal recovered window: {hr:#010x}")); }
        found.push(ExistingWindow { context_id, window_id, host_id, app_id, visible: visibility == 1,
            _cleanup: MarshaledWindow(stream as usize) });
    }
    Ok(found)
}
fn known_build() -> bool {
    let key: Vec<u16> = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion".encode_utf16().chain(Some(0)).collect();
    let build_name: Vec<u16> = "CurrentBuildNumber".encode_utf16().chain(Some(0)).collect();
    let mut build = [0u16; 16];
    let mut build_bytes = std::mem::size_of_val(&build) as u32;
    let b = unsafe { RegGetValueW(0x8000_0002u32 as i32 as isize, key.as_ptr(), build_name.as_ptr(), 2,
        null_mut(), build.as_mut_ptr().cast(), &mut build_bytes) };
    b == 0 && build_bytes >= 12 && String::from_utf16_lossy(&build[..5]).parse().is_ok_and(crate::known_build)
}
unsafe extern "system" fn list_window(hwnd: Hwnd, data: isize) -> i32 {
    let output = &mut *(data as *mut Vec<String>);
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 { return 1; }
    let process = OpenProcess(0x1000, 0, pid);
    if process == 0 { return 1; }
    let mut len = 0;
    let result = GetApplicationUserModelId(process, &mut len, null_mut());
    if result == 122 && len > 1 && len <= 1024 {
        let mut units = vec![0u16; len as usize];
        if GetApplicationUserModelId(process, &mut len, units.as_mut_ptr()) == 0 {
            let end = units.iter().position(|&x| x == 0).unwrap_or(units.len());
            let mut cloak = 0u32;
            let cloak_result = DwmGetWindowAttribute(hwnd, 14, (&mut cloak as *mut u32).cast(), 4);
            output.push(format!("app={} pid={} visible={} minimized={} cloak={}",
                String::from_utf16_lossy(&units[..end]), pid, IsWindowVisible(hwnd) != 0, IsIconic(hwnd) != 0,
                if cloak_result >= 0 { cloak.to_string() } else { "unknown".into() }));
        }
    } else if result != APPMODEL_ERROR_NO_APPLICATION {
        // Inaccessible processes and transient windows are omitted.
    }
    CloseHandle(process);
    1
}
fn list() -> Result<(), String> {
    let _apartment = Apartment::new()?;
    let model = factory("Windows.Internal.ApplicationModel.WindowManagement.WindowInProc", &IID_WINDOW_STATICS);
    println!("WindowInProc factory: {}", if model.is_ok() { "available" } else { "unavailable" });
    let mut windows = Vec::new();
    if unsafe { EnumWindows(list_window, (&mut windows as *mut Vec<String>) as isize) } == 0 {
        return Err("EnumWindows failed".into());
    }
    windows.sort();
    for window in windows { println!("{window}"); }
    Ok(())
}
fn watch(seconds: u64, owned: bool) -> Result<(), String> {
    if !(1..=300).contains(&seconds) { return Err("--seconds must be 1..300".into()); }
    if !known_build() { return Err("private watcher layout is known only on Windows build 26200".into()); }
    let _apartment = Apartment::new()?;
    let statics = factory("Windows.ApplicationModel.Activation.Private.ApplicationActivationWatcherInProc", &IID_WATCHER_STATICS)?;
    let svt = unsafe { &*(*(statics.0 as *mut *const StaticsVtable)) };
    let mut raw = null_mut();
    let hr = unsafe { (svt.create_watcher)(statics.0, &mut raw) };
    if hr < 0 { return Err(format!("CreateWatcher: {hr:#010x}")); }
    let watcher = Com(raw).query(&IID_WATCHER)?;
    let vt = unsafe { &*(*(watcher.0 as *mut *const WatcherVtable)) };
    let window_statics = factory("Windows.Internal.ApplicationModel.WindowManagement.WindowInProc", &IID_WINDOW_STATICS)?;
    let wsvt = unsafe { &*(*(window_statics.0 as *mut *const WindowStaticsVtable)) };
    let mut raw_window_watcher = null_mut();
    let hr = unsafe { (wsvt.create_watcher)(window_statics.0, &mut raw_window_watcher) };
    if hr < 0 { return Err(format!("WindowInProc CreateWatcher: {hr:#010x}")); }
    let window_watcher = Com(raw_window_watcher).query(&IID_WINDOW_WATCHER)?;
    let wvt = unsafe { &*(*(window_watcher.0 as *mut *const WindowWatcherVtable)) };
    let universal_watcher = window_watcher.query(&IID_UNIVERSAL_WATCHER)?;
    let uvt = unsafe { &*(*(universal_watcher.0 as *mut *const UniversalWatcherVtable)) };
    let activating = new_handler(0, owned);
    let completed = new_handler(1, owned);
    let added = new_handler(2, owned);
    let removed = new_handler(3, owned);
    let visibility = new_handler(4, owned);
    let requested = new_handler(5, owned);
    let mut activating_token = 0;
    let mut completed_token = 0;
    let mut added_token = 0;
    let mut removed_token = 0;
    let mut visibility_token = 0;
    let mut requested_token = 0;
    let mut has_activating = false;
    let mut has_completed = false;
    let mut has_added = false;
    let mut has_removed = false;
    let mut has_visibility = false;
    let mut has_requested = false;
    let mut activation_started = false;
    let mut window_started = false;
    let result = (|| {
        let hr = unsafe { (vt.add_activating)(watcher.0, activating.cast(), &mut activating_token) };
        if hr < 0 { return Err(format!("add_Activating: {hr:#010x}")); }
        has_activating = true;
        let hr = unsafe { (vt.add_completed)(watcher.0, completed.cast(), &mut completed_token) };
        if hr < 0 { return Err(format!("add_ActivateCompleted: {hr:#010x}")); }
        has_completed = true;
        let hr = unsafe { (wvt.add_added)(window_watcher.0, added.cast(), &mut added_token) };
        if hr < 0 { return Err(format!("add_Added: {hr:#010x}")); }
        has_added = true;
        let hr = unsafe { (wvt.add_removed)(window_watcher.0, removed.cast(), &mut removed_token) };
        if hr < 0 { return Err(format!("add_Removed: {hr:#010x}")); }
        has_removed = true;
        let hr = unsafe { (wvt.add_visibility)(window_watcher.0, visibility.cast(), &mut visibility_token) };
        if hr < 0 { return Err(format!("add_VisibilityChanged: {hr:#010x}")); }
        has_visibility = true;
        let hr = unsafe { (uvt.add_requested)(universal_watcher.0, requested.cast(), &mut requested_token) };
        if hr < 0 { return Err(format!("add_ActivationRequested: {hr:#010x}")); }
        has_requested = true;
        let hr = unsafe { (wvt.start)(window_watcher.0) };
        if hr < 0 { return Err(format!("window watcher Start: {hr:#010x}")); }
        window_started = true;
        let hr = unsafe { (vt.start)(watcher.0) };
        if hr < 0 { return Err(format!("watcher Start: {hr:#010x}")); }
        activation_started = true;
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            let mut msg = Message::default();
            while unsafe { PeekMessageW(&mut msg, 0, 0, 0, 1) } != 0 {
                if msg.message == 0x12 { return Ok(()); }
                unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    })();
    unsafe {
        if activation_started { (vt.stop)(watcher.0); }
        if window_started { (wvt.stop)(window_watcher.0); }
        if has_requested { (uvt.remove_requested)(universal_watcher.0, requested_token); }
        if has_visibility { (wvt.remove_visibility)(window_watcher.0, visibility_token); }
        if has_removed { (wvt.remove_removed)(window_watcher.0, removed_token); }
        if has_added { (wvt.remove_added)(window_watcher.0, added_token); }
        if has_completed { (vt.remove_completed)(watcher.0, completed_token); }
        if has_activating { (vt.remove_activating)(watcher.0, activating_token); }
        handler_release(removed);
        handler_release(visibility);
        handler_release(added);
        handler_release(completed);
        handler_release(activating);
        handler_release(requested);
    }
    cleanup_windows();
    result
}

pub(crate) fn watch_owned(seconds: u64) -> Result<(), String> { watch(seconds, true) }

#[repr(C)]
struct LifecycleStaticsVtable {
    base: InspectableVtable,
    current: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
    create: unsafe extern "system" fn(*mut c_void) -> i32,
}
#[repr(C)]
struct LifecycleManagerVtable {
    base: InspectableVtable,
    before_create_watcher: [usize; 9],
    create_watcher: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct LifecycleWatcherVtable {
    base: InspectableVtable,
    before_activating: [usize; 10],
    add_activating: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_activating: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    add_requested: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_requested: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    after_requested: [usize; 4],
    start: unsafe extern "system" fn(*mut c_void) -> i32,
    stop: unsafe extern "system" fn(*mut c_void) -> i32,
}
#[repr(C)]
struct LifecycleArgsVtable {
    base: InspectableVtable,
    inner: usize,
    context: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct LifecycleContextVtable {
    base: InspectableVtable,
    id: unsafe extern "system" fn(*mut c_void, *mut u64) -> i32,
    window_id: usize,
    experience_id: usize,
    app_id: unsafe extern "system" fn(*mut c_void, *mut Hstring) -> i32,
}
#[repr(C)]
struct LifecycleHandler {
    vtable: *const HandlerVtable,
    refs: AtomicU32,
    requested: bool,
}
unsafe extern "system" fn lifecycle_query(this: *mut Handler, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if this.is_null() || iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*(this as *mut LifecycleHandler);
    let expected = if b.requested { IID_LIFECYCLE_REQUESTED_HANDLER } else { IID_LIFECYCLE_ACTIVATING_HANDLER };
    if *iid != IID_IUNKNOWN && *iid != IID_IAGILE_OBJECT && *iid != expected { return E_NOINTERFACE; }
    lifecycle_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn lifecycle_add_ref(this: *mut Handler) -> u32 {
    let b = &*(this as *mut LifecycleHandler);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn lifecycle_release(this: *mut Handler) -> u32 {
    let b = &*(this as *mut LifecycleHandler);
    let remaining = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut LifecycleHandler));
    }
    remaining
}
unsafe fn print_lifecycle_event(requested: bool, args: *mut c_void) -> i32 {
    if args.is_null() { return E_POINTER; }
    let base = &*(*(args as *mut *const InspectableVtable));
    let iid = if requested { &IID_LIFECYCLE_REQUESTED_ARGS } else { &IID_LIFECYCLE_ACTIVATING_ARGS };
    let mut typed = null_mut();
    if (base.query)(args, iid, &mut typed) < 0 { return S_OK; }
    let args = Com(typed);
    let vt = &*(*(args.0 as *mut *const LifecycleArgsVtable));
    let mut raw_context = null_mut();
    if (vt.context)(args.0, &mut raw_context) < 0 || raw_context.is_null() { return S_OK; }
    let context = Com(raw_context);
    let Ok(context) = context.query(&IID_LIFECYCLE_CONTEXT) else { return S_OK; };
    let vt = &*(*(context.0 as *mut *const LifecycleContextVtable));
    let mut id = 0;
    let mut app = null_mut();
    let got_id = (vt.id)(context.0, &mut id);
    let got_app = (vt.app_id)(context.0, &mut app);
    let app = HString(app);
    if got_id >= 0 && got_app >= 0 && !app.0.is_null() {
        let mut len = 0;
        let ptr = WindowsGetStringRawBuffer(app.0, &mut len);
        if !ptr.is_null() {
            let units = std::slice::from_raw_parts(ptr, len as usize);
            println!("lifecycle-{} context={} app={}", if requested { "requested" } else { "activating" }, id,
                String::from_utf16_lossy(units));
        }
    }
    S_OK
}
unsafe extern "system" fn lifecycle_invoke(this: *mut Handler, _: *mut c_void, args: *mut c_void) -> i32 {
    if this.is_null() { return E_POINTER; }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        let b = &*(this as *mut LifecycleHandler);
        print_lifecycle_event(b.requested, args)
    })).unwrap_or(E_FAIL)
}
static LIFECYCLE_HANDLER_VTABLE: HandlerVtable = HandlerVtable {
    query: lifecycle_query, add_ref: lifecycle_add_ref, release: lifecycle_release, invoke: lifecycle_invoke,
};
fn lifecycle_handler(requested: bool) -> *mut Handler {
    Box::into_raw(Box::new(LifecycleHandler {
        vtable: &LIFECYCLE_HANDLER_VTABLE, refs: AtomicU32::new(1), requested,
    })) as *mut Handler
}

type CoreSessionFn = unsafe extern "system" fn(*mut *mut c_void) -> i32;
struct CoreApi {
    module: Handle,
    open: CoreSessionFn,
    create: CoreSessionFn,
}
impl CoreApi {
    fn new() -> Result<Self, String> {
        let name: Vec<u16> = "CoreMessaging.dll".encode_utf16().chain(Some(0)).collect();
        let module = unsafe { LoadLibraryExW(name.as_ptr(), 0, 0x800) };
        if module == 0 { return Err("CoreMessaging.dll is unavailable".into()); }
        let open = unsafe { GetProcAddress(module, b"CoreUIOpenExisting\0".as_ptr()) };
        let create = unsafe { GetProcAddress(module, b"CoreUICreate\0".as_ptr()) };
        if open.is_null() || create.is_null() {
            unsafe { FreeLibrary(module); }
            return Err("CoreMessaging session exports are unavailable".into());
        }
        Ok(Self { module, open: unsafe { std::mem::transmute(open) }, create: unsafe { std::mem::transmute(create) } })
    }
}
impl Drop for CoreApi { fn drop(&mut self) { unsafe { FreeLibrary(self.module); } } }

pub struct Manager {
    watcher: Com,
    manager: Com,
    session: Com,
    _core: CoreApi,
    handlers: [*mut Handler; 2],
    tokens: [Option<i64>; 2],
    started: bool,
    _apartment: Apartment,
    _thread: PhantomData<Rc<()>>,
}
impl Drop for Manager {
    fn drop(&mut self) {
        unsafe {
            if !self.watcher.0.is_null() {
                let vt = &*(*(self.watcher.0 as *mut *const LifecycleWatcherVtable));
                if self.started { (vt.stop)(self.watcher.0); }
                if let Some(token) = self.tokens[1] { (vt.remove_requested)(self.watcher.0, token); }
                if let Some(token) = self.tokens[0] { (vt.remove_activating)(self.watcher.0, token); }
            }
            for handler in self.handlers { if !handler.is_null() { lifecycle_release(handler); } }
        }
    }
}

pub fn start_manager() -> Result<Manager, String> {
    if !known_build() { return Err("lifecycle ABI is known only on Windows build 26200".into()); }
    let shell = unsafe { GetShellWindow() };
    if shell != 0 {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(shell, &mut owner); }
        if owner != unsafe { GetCurrentProcessId() } {
            return Err("another process owns the shell window".into());
        }
    }
    let apartment = Apartment::new()?;
    let core = CoreApi::new()?;
    let mut raw_session = null_mut();
    let opened = unsafe { (core.open)(&mut raw_session) };
    if opened < 0 || raw_session.is_null() {
        if !raw_session.is_null() {
            drop(Com(raw_session));
            raw_session = null_mut();
        }
        let hr = unsafe { (core.create)(&mut raw_session) };
        if hr < 0 {
            if !raw_session.is_null() { drop(Com(raw_session)); }
            return Err(format!("CoreUICreate: {hr:#010x}"));
        }
    }
    if raw_session.is_null() { return Err("CoreUI returned a null session".into()); }
    let session = Com(raw_session);
    let statics = factory("Windows.Internal.Shell.UwpWindowLifecycleManagement.UwpWindowLifecycleManager", &IID_LIFECYCLE_STATICS)?;
    let svt = unsafe { &*(*(statics.0 as *mut *const LifecycleStaticsVtable)) };
    let mut raw_manager = null_mut();
    let hr = unsafe { (svt.current)(statics.0, &mut raw_manager) };
    // E_PENDING: there is none yet.
    if hr < 0 && hr as u32 != 0x8000_000a { return Err(format!("lifecycle Current: {hr:#010x}")); }
    if raw_manager.is_null() {
        let hr = unsafe { (svt.create)(statics.0) };
        if hr < 0 { return Err(format!("lifecycle Create: {hr:#010x}")); }
        let hr = unsafe { (svt.current)(statics.0, &mut raw_manager) };
        if hr < 0 { return Err(format!("lifecycle Current after Create: {hr:#010x}")); }
    }
    if raw_manager.is_null() { return Err("lifecycle Create left Current null".into()); }
    let manager = Com(raw_manager).query(&IID_LIFECYCLE_MANAGER)?;
    let mvt = unsafe { &*(*(manager.0 as *mut *const LifecycleManagerVtable)) };
    let mut raw_watcher = null_mut();
    let hr = unsafe { (mvt.create_watcher)(manager.0, &mut raw_watcher) };
    if hr < 0 { return Err(format!("lifecycle CreateWatcher: {hr:#010x}")); }
    let watcher = Com(raw_watcher).query(&IID_LIFECYCLE_WATCHER)?;
    let mut result = Manager {
        watcher, manager, session, _core: core, handlers: [null_mut(); 2], tokens: [None; 2], started: false,
        _apartment: apartment, _thread: PhantomData,
    };
    let vt = unsafe { &*(*(result.watcher.0 as *mut *const LifecycleWatcherVtable)) };
    result.handlers[0] = lifecycle_handler(false);
    let mut token = 0;
    let hr = unsafe { (vt.add_activating)(result.watcher.0, result.handlers[0].cast(), &mut token) };
    if hr < 0 { return Err(format!("lifecycle add_UwpWindowActivating: {hr:#010x}")); }
    result.tokens[0] = Some(token);
    result.handlers[1] = lifecycle_handler(true);
    let hr = unsafe { (vt.add_requested)(result.watcher.0, result.handlers[1].cast(), &mut token) };
    if hr < 0 { return Err(format!("lifecycle add_UwpWindowActivationRequested: {hr:#010x}")); }
    result.tokens[1] = Some(token);
    let hr = unsafe { (vt.start)(result.watcher.0) };
    if hr < 0 { return Err(format!("lifecycle watcher Start: {hr:#010x}")); }
    result.started = true;
    Ok(result)
}

fn manager(seconds: u64) -> Result<(), String> {
    if !(1..=300).contains(&seconds) { return Err("--seconds must be 1..300".into()); }
    let _manager = start_manager()?;
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        let mut msg = Message::default();
        while unsafe { PeekMessageW(&mut msg, 0, 0, 0, 1) } != 0 {
            if msg.message == 0x12 { return Ok(()); }
            unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[repr(C)]
struct HostInfo {
    psm_key: [u8; 0x1d0],
    sid: [u8; 0x44],
    session_id: u32,
    mode: u32,
    unknown_21c: u32,
    host_id: u64,
}
#[repr(C)]
struct ActivityProperties {
    words: [u32; 3],
    first_name: [u8; 0x80],
    second_name: [u8; 0x80],
    flags: [u32; 3],
    nested: [u8; 0x68],
    tail: [u8; 8],
}
const _: [(); 0x228] = [(); std::mem::size_of::<HostInfo>()];
const _: [(); 0x188] = [(); std::mem::size_of::<ActivityProperties>()];

type HamConnect = unsafe extern "system" fn(
    unsafe extern "system" fn(*mut c_void), u32, *const u16, *mut *mut c_void, *mut u32, *mut *mut c_void,
) -> i32;
type HamRestore = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type HamDisconnect = unsafe extern "system" fn(*mut c_void) -> i32;
struct HamApi {
    module: Handle,
    connect: HamConnect,
    restore: HamRestore,
    disconnect: HamDisconnect,
}
impl HamApi {
    fn new() -> Result<Self, String> {
        let path: Vec<u16> = "rmclient.dll".encode_utf16().chain(Some(0)).collect();
        let module = unsafe { LoadLibraryExW(path.as_ptr(), 0, 0x800) };
        if module == 0 { return Err("rmclient.dll is unavailable".into()); }
        let connect = unsafe { GetProcAddress(module, b"HamConnectToServerEx\0".as_ptr()) };
        let restore = unsafe { GetProcAddress(module, b"HamCompleteActivityRestore\0".as_ptr()) };
        let disconnect = unsafe { GetProcAddress(module, b"HamDisconnectFromServer\0".as_ptr()) };
        if connect.is_null() || restore.is_null() || disconnect.is_null() {
            unsafe { FreeLibrary(module); }
            return Err("HAM exports are unavailable".into());
        }
        Ok(Self {
            module,
            connect: unsafe { std::mem::transmute(connect) },
            restore: unsafe { std::mem::transmute(restore) },
            disconnect: unsafe { std::mem::transmute(disconnect) },
        })
    }
}
impl Drop for HamApi { fn drop(&mut self) { unsafe { FreeLibrary(self.module); } } }
unsafe extern "system" fn ham_callback(payload: *mut c_void) {
    if payload.is_null() { return; }
    let _ = std::panic::catch_unwind(|| unsafe {
        let kind = std::ptr::read_unaligned((payload as *const u8).add(0x10) as *const u32);
        println!("ham callback kind={kind}");
    });
}
fn serve(seconds: u64) -> Result<(), String> {
    if !(1..=300).contains(&seconds) { return Err("--seconds must be 1..300".into()); }
    if !known_build() { return Err("HAM ABI is known only on Windows build 26200".into()); }
    let shell = unsafe { GetShellWindow() };
    if shell != 0 {
        let mut owner = 0;
        unsafe { GetWindowThreadProcessId(shell, &mut owner); }
        if owner != unsafe { GetCurrentProcessId() } { return Err("another process owns the shell window".into()); }
    }
    let api = HamApi::new()?;
    let name: Vec<u16> = "UwpWindowLifecycleManager".encode_utf16().chain(Some(0)).collect();
    let mut restored = null_mut();
    let mut count = 0;
    let mut connection = null_mut();
    let status = unsafe { (api.connect)(ham_callback, 0, name.as_ptr(), &mut restored, &mut count, &mut connection) };
    if status < 0 { return Err(format!("HamConnectToServerEx: {status:#010x}")); }
    if connection.is_null() { return Err("HAM returned a null connection".into()); }
    let result = (|| {
        if count != 0 || !restored.is_null() {
            return Err(format!("HAM returned {count} restored activities; recovery requires their individual records"));
        }
        let status = unsafe { (api.restore)(connection, restored) };
        if status < 0 { return Err(format!("HamCompleteActivityRestore: {status:#010x}")); }
        println!("HAM connected, no restored activities");
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline { std::thread::sleep(Duration::from_millis(25)); }
        Ok(())
    })();
    unsafe { (api.disconnect)(connection); }
    result
}
pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => list(),
        [command, flag, value] if command == "watch" && flag == "--seconds" => {
            watch(value.parse().map_err(|_| "invalid seconds")?, false)
        }
        [command, flag, value] if command == "manager" && flag == "--seconds" => {
            manager(value.parse().map_err(|_| "invalid seconds")?)
        }
        [command, flag, value] if command == "serve" && flag == "--seconds" => {
            serve(value.parse().map_err(|_| "invalid seconds")?)
        }
        [command, flag, value] if command == "own" => crate::lifecycle::run(&[flag.clone(), value.clone()]),
        [command, flag, value, end] if command == "own" && end == "--recover" => {
            crate::lifecycle::run(&[flag.clone(), value.clone(), end.clone()])
        }
        [command, app_id] if command == "host-info" => crate::lifecycle::inspect_host(app_id),
        _ => Err("usage: activation [watch|manager|serve|own] --seconds 1..300 [--recover] | host-info <AUMID>".into()),
    }
}
