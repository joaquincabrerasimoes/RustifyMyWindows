//! WinRT property transport for modal view activation.
//!
//! The app window owner must pass its activation property set to `token_from_properties`.
//! Keep the activation token with the view until the result is reported.
//! Integration: `crate::activation::start_manager() -> Result<Manager, String>` owns
//! the CoreMessaging session; `crate::appviews::run_with_shell(u64, *mut c_void,
//! &Arc<Mutex<HashSet<i32>>>) -> Result<(), String>` owns frames and view events.
use super::{known_build, Guid, Hr, Ptr, E_FAIL, E_NOINTERFACE, E_NOTIMPL, E_POINTER, IID_AGILE, IID_INSPECTABLE, IID_UNKNOWN, S_OK};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

const IID_MAP: Guid = Guid(0x1b0d3570, 0x0877, 0x5ec2, [0x8a, 0x2c, 0x3b, 0x95, 0x39, 0x50, 0x6a, 0xca]);
const IID_PROPERTY_VALUE_STATICS: Guid = Guid(0x629bdbc8, 0xd932, 0x4ff4, [0x96, 0xb9, 0x8d, 0x96, 0xc5, 0xc1, 0xe8, 0x58]);
const IID_PROPERTY_VALUE: Guid = Guid(0x4bd682dd, 0x7554, 0x40e9, [0x9a, 0x9b, 0x82, 0x65, 0x4e, 0xde, 0x7e, 0x62]);
const IID_PROPERTY_SET: Guid = Guid(0x8a43ed9f, 0xf4e6, 0x4421, [0xac, 0xf9, 0x1d, 0xab, 0x29, 0x86, 0x82, 0x0c]);
const IID_ACTIVATION_STATICS: Guid = Guid(0x193d1b8e, 0xe23f, 0x4e26, [0xb4, 0x0f, 0x3b, 0x91, 0xa9, 0x9b, 0x38, 0x3f]);
const IID_ACTIVATION_PROPERTIES: Guid = Guid(0x59ae0f4e, 0x84e6, 0x4cac, [0xbf, 0x37, 0x0a, 0x45, 0x8d, 0xfd, 0xf5, 0xcd]);
const IID_ASYNC_INFO: Guid = Guid(0x00000036, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_DATA_PACKAGE: Guid = Guid(0x61ebf5c7, 0xefea, 0x4346, [0x95, 0x54, 0x98, 0x1d, 0x7e, 0x19, 0x8f, 0xfe]);
const IID_DATA_PACKAGE_VIEW: Guid = Guid(0x7b840471, 0x5900, 0x4d85, [0xa9, 0x0b, 0x10, 0xcb, 0x85, 0xfe, 0x35, 0x52]);
const IID_DATA_PACKAGE_VIEW2: Guid = Guid(0x40ecba95, 0x2450, 0x4c1d, [0xb6, 0xb4, 0xed, 0x45, 0x46, 0x3d, 0xee, 0x9c]);
const IID_URI: Guid = Guid(0x9e365e57, 0x48b2, 0x4160, [0x95, 0x6f, 0xc7, 0x38, 0x51, 0x20, 0xbb, 0xfc]);
const IID_PACKAGE_PROPERTIES: Guid = Guid(0xb94cec01, 0x0c1a, 0x4c57, [0xbe, 0x55, 0x75, 0xd0, 0x12, 0x89, 0x73, 0x5d]);
const SID_SHARE_PRESENTATION: Guid = Guid(0x2e8fcb18, 0xa0ee, 0x41ad, [0x8e, 0xf8, 0x77, 0xfb, 0x3a, 0x37, 0x0c, 0xa5]);
const IID_SHARE_MANAGER: Guid = Guid(0x0a57aff4, 0x7ba4, 0x49bf, [0x88, 0xf0, 0xb6, 0x0d, 0x42, 0xd4, 0x0a, 0x78]);
const IID_SHARING_OPERATION: Guid = Guid(0xbaf275d3, 0x50bc, 0x41d0, [0x8e, 0x9f, 0xea, 0x7c, 0x5c, 0xe8, 0xf7, 0xb3]);
const IID_SHARE_CALLBACKS: Guid = Guid(0x75a382c2, 0xc41e, 0x453a, [0x96, 0xac, 0x09, 0xf1, 0x35, 0x53, 0x98, 0xec]);
const E_INVALIDARG: Hr = 0x8007_0057u32 as Hr;

#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct MapVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    lookup: unsafe extern "system" fn(Ptr, Ptr, *mut Ptr) -> Hr,
    size: usize,
    has_key: usize,
    view: usize,
    insert: unsafe extern "system" fn(Ptr, Ptr, Ptr, *mut u8) -> Hr,
    remove: usize,
    clear: usize,
}
#[repr(C)]
struct PropertyStaticsVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    before_uint8: usize,
    uint8: unsafe extern "system" fn(Ptr, u8, *mut Ptr) -> Hr,
    before_int64: [usize; 4],
    int64: unsafe extern "system" fn(Ptr, i64, *mut Ptr) -> Hr,
    before_string: [usize; 5],
    string: unsafe extern "system" fn(Ptr, Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct PropertyValueVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    before_int64: [usize; 7],
    int64: unsafe extern "system" fn(Ptr, *mut i64) -> Hr,
}
#[repr(C)]
struct SerializerVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    serialize: unsafe extern "system" fn(Ptr, Ptr, *mut Ptr) -> Hr,
    deserialize: usize,
}
#[repr(C)]
struct ActivationPropertiesVt {
    before_options: [usize; 7],
    options: unsafe extern "system" fn(Ptr, u32) -> Hr,
    before_context: [usize; 5],
    context: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
}
#[repr(C)]
struct ActivationStaticsVt {
    before_launch: [usize; 9],
    plugin: unsafe extern "system" fn(Ptr, Ptr, Ptr, Guid, Ptr, Ptr, u64, *mut Ptr) -> Hr,
    unused_ex: [usize; 1],
    launch: unsafe extern "system" fn(Ptr, Ptr, Ptr, Ptr, Ptr, *mut Ptr) -> Hr,
    contract: unsafe extern "system" fn(Ptr, Ptr, Ptr, Ptr, Ptr, Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct SharingOperationVt {
    before_request: [usize; 14],
    request: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    other: [usize; 1],
    target_arguments: unsafe extern "system" fn(Ptr, Ptr, Ptr, *mut Ptr) -> Hr,
    extensions: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct AsyncInfoVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    id: usize,
    status: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    error: unsafe extern "system" fn(Ptr, *mut Hr) -> Hr,
    cancel: usize,
    close: usize,
}
#[repr(C)]
struct AsyncResultVt { before_result: [usize; 8], result: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct DataResultVt { before_package: [usize; 7], package: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct DataPackageVt { before_view: [usize; 6], view: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct DataViewVt { before_properties: [usize; 6], properties: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct DataReadVt {
    before_text: [usize; 12],
    text: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    before_files: [usize; 6],
    files: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct DataView2Vt {
    before_link: [usize; 7],
    web_link: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct UriVt { before_uri: [usize; 6], absolute_uri: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct ShareExtensionVt {
    before_app_id: [usize; 7],
    app_id: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct VectorVt {
    before_at: [usize; 6],
    get_at: unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> Hr,
    size: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
}
#[repr(C)]
struct PropertiesVt { before_title: [usize; 6], title: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr }
#[repr(C)]
struct ShareBrokerVt {
    base: UnknownVt,
    get_iids: unsafe extern "system" fn(Ptr, *mut u32, *mut *mut Guid) -> Hr,
    class_name: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    trust: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    get_broker: unsafe extern "system" fn(Ptr, Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct ShareManagerVt {
    base: UnknownVt,
    get_iids: unsafe extern "system" fn(Ptr, *mut u32, *mut *mut Guid) -> Hr,
    class_name: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    trust: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    show: unsafe extern "system" fn(Ptr, Ptr, Ptr, *mut Ptr) -> Hr,
    error_message: unsafe extern "system" fn(Ptr, u64) -> Hr,
    hide: unsafe extern "system" fn(Ptr) -> Hr,
    host_family: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
}
#[repr(C)]
struct ShareCallbacksVt {
    before_dismiss: [usize; 6],
    dismiss: unsafe extern "system" fn(Ptr) -> Hr,
    extension: unsafe extern "system" fn(Ptr, Ptr) -> Hr,
    provider: usize,
    copy: unsafe extern "system" fn(Ptr) -> Hr,
}
#[repr(C)]
struct ShareBroker { vt: *const ShareBrokerVt, refs: AtomicU32 }
#[repr(C)]
struct ShareManager { vt: *const ShareManagerVt, refs: AtomicU32, active: AtomicUsize, hidden: AtomicBool, busy: AtomicBool }
static NEXT_SHARE_ID: AtomicU64 = AtomicU64::new(1);

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn WindowsCreateString(text: *const u16, len: u32, out: *mut Ptr) -> Hr;
    fn WindowsDeleteString(value: Ptr) -> Hr;
    fn RoActivateInstance(name: Ptr, out: *mut Ptr) -> Hr;
    fn RoGetActivationFactory(name: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr;
    fn WindowsGetStringRawBuffer(value: Ptr, len: *mut u32) -> *const u16;
}
#[link(name = "api-ms-win-ro-typeresolution-l1-1-1", kind = "raw-dylib")]
extern "system" { fn RoCreatePropertySetSerializer(out: *mut Ptr) -> Hr; }
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoWaitForMultipleHandles(flags: u32, timeout: u32, count: u32, handles: *const Ptr, index: *mut u32) -> Hr;
    fn CoMarshalInterThreadInterfaceInStream(iid: *const Guid, object: Ptr, stream: *mut Ptr) -> Hr;
    fn CoGetInterfaceAndReleaseStream(stream: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr;
    fn CoInitializeEx(reserved: Ptr, model: u32) -> Hr;
    fn CoUninitialize();
    fn CoTaskMemAlloc(bytes: usize) -> Ptr;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateEventW(attributes: Ptr, manual: i32, initial: i32, name: *const u16) -> Ptr;
    fn CloseHandle(handle: Ptr) -> i32;
    fn GetTickCount64() -> u64;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" { fn MessageBoxW(owner: Ptr, text: *const u16, title: *const u16, flags: u32) -> i32; }

struct Com(Ptr);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { let vt = *(self.0 as *const *const UnknownVt); ((*vt).release)(self.0); }
        }
    }
}
impl Com {
    unsafe fn query(&self, iid: &Guid) -> Result<Self, Hr> {
        let mut out = null_mut();
        let vt = *(self.0 as *const *const UnknownVt);
        let hr = ((*vt).query)(self.0, iid, &mut out);
        if hr < 0 { Err(hr) } else if out.is_null() { Err(E_POINTER) } else { Ok(Self(out)) }
    }
}
struct HString(Ptr);
impl HString {
    fn new(value: &str) -> Result<Self, Hr> {
        let wide: Vec<u16> = value.encode_utf16().collect();
        let len = u32::try_from(wide.len()).map_err(|_| E_POINTER)?;
        let mut out = null_mut();
        let hr = unsafe { WindowsCreateString(wide.as_ptr(), len, &mut out) };
        if hr < 0 { Err(hr) } else { Ok(Self(out)) }
    }
}
impl Drop for HString { fn drop(&mut self) { if !self.0.is_null() { unsafe { WindowsDeleteString(self.0); } } } }

unsafe fn insert(map: &Com, key: &str, value: &Com) -> Result<(), Hr> {
    let key = HString::new(key)?;
    let vt = *(map.0 as *const *const MapVt);
    let mut replaced = 0;
    let hr = ((*vt).insert)(map.0, key.0, value.0, &mut replaced);
    if hr < 0 { Err(hr) } else { Ok(()) }
}

/// The returned IBuffer is owned by the caller. It carries both identifiers.
pub unsafe fn serialize_activation(token: i64, experience_id: &str) -> Result<Ptr, Hr> {
    if !known_build() { return Err(E_NOTIMPL); }
    let class = HString::new("Windows.Foundation.Collections.ValueSet")?;
    let mut raw = null_mut();
    let hr = RoActivateInstance(class.0, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let set = Com(raw).query(&IID_PROPERTY_SET)?;
    let map = set.query(&IID_MAP)?;
    let class = HString::new("Windows.Foundation.PropertyValue")?;
    let mut raw = null_mut();
    let hr = RoGetActivationFactory(class.0, &IID_PROPERTY_VALUE_STATICS, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let statics = Com(raw);
    let vt = *(statics.0 as *const *const PropertyStaticsVt);
    let mut raw = null_mut();
    let hr = ((*vt).int64)(statics.0, token, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    insert(&map, "ExperienceToken", &Com(raw))?;
    let mut raw = null_mut();
    let hr = ((*vt).uint8)(statics.0, 0, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    insert(&map, "AllowWindowReuse", &Com(raw))?;
    let text = HString::new(experience_id)?;
    let mut raw = null_mut();
    let hr = ((*vt).string)(statics.0, text.0, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    insert(&map, "ExperienceId", &Com(raw))?;
    let mut raw = null_mut();
    let hr = RoCreatePropertySetSerializer(&mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let serializer = Com(raw);
    let vt = *(serializer.0 as *const *const SerializerVt);
    let mut buffer = null_mut();
    let hr = ((*vt).serialize)(serializer.0, set.0, &mut buffer);
    if hr < 0 { Err(hr) } else if buffer.is_null() { Err(E_POINTER) } else { Ok(buffer) }
}

/// Read the token from the new view's activation properties, before frame creation.
pub unsafe fn token_from_properties(properties: Ptr) -> Result<i64, Hr> {
    if !known_build() { return Err(E_NOTIMPL); }
    if properties.is_null() { return Err(E_POINTER); }
    let borrowed = Com(properties);
    let map = borrowed.query(&IID_MAP);
    std::mem::forget(borrowed);
    let map = map?;
    let key = HString::new("ExperienceToken")?;
    let vt = *(map.0 as *const *const MapVt);
    let mut raw = null_mut();
    let hr = ((*vt).lookup)(map.0, key.0, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let value = Com(raw).query(&IID_PROPERTY_VALUE)?;
    let vt = *(value.0 as *const *const PropertyValueVt);
    let mut token = 0;
    let hr = ((*vt).int64)(value.0, &mut token);
    if hr < 0 { Err(hr) } else { Ok(token) }
}

/// Called on an initialized COM apartment; caller owns frame placement and closure.
unsafe fn start(kind: u32, app: Ptr, contract: Ptr, plugin_id: Ptr, plugin: Guid, args: Ptr, token: i64) -> Hr {
    if !known_build() { return E_NOTIMPL; }
    if app.is_null() || (kind != 0 && contract.is_null()) || (kind == 2 && plugin_id.is_null()) { return E_POINTER; }
    let experience_id = if kind == 2 || kind == 1 {
        let mut len = 0;
        let chars = WindowsGetStringRawBuffer(if kind == 2 { plugin_id } else { contract }, &mut len);
        if chars.is_null() { return E_INVALIDARG; }
        let b = &*std::ptr::slice_from_raw_parts(chars, len as usize);
        let Ok(value) = String::from_utf16(b) else { return E_INVALIDARG; };
        value
    } else { "Windows.Launch".to_string() };
    let buffer = match serialize_activation(token, &experience_id) { Ok(raw) => Com(raw), Err(hr) => return hr };
    let class = match HString::new("Windows.ApplicationModel.Activation.Private.ApplicationActivationProperties") {
        Ok(value) => value, Err(hr) => return hr,
    };
    let mut raw = null_mut();
    let hr = RoActivateInstance(class.0, &mut raw);
    if hr < 0 { return hr; }
    if raw.is_null() { return E_POINTER; }
    let properties = match Com(raw).query(&IID_ACTIVATION_PROPERTIES) { Ok(value) => value, Err(hr) => return hr };
    let vt = *(properties.0 as *const *const ActivationPropertiesVt);
    let hr = ((*vt).options)(properties.0, 0x4100_0006);
    if hr < 0 { return hr; }
    let hr = ((*vt).context)(properties.0, buffer.0);
    if hr < 0 { return hr; }
    let class = match HString::new("Windows.ApplicationModel.Activation.Private.ApplicationActivation") {
        Ok(value) => value, Err(hr) => return hr,
    };
    let mut raw = null_mut();
    let hr = RoGetActivationFactory(class.0, &IID_ACTIVATION_STATICS, &mut raw);
    if hr < 0 { return hr; }
    if raw.is_null() { return E_POINTER; }
    let statics = Com(raw);
    let vt = *(statics.0 as *const *const ActivationStaticsVt);
    let mut result = null_mut();
    let hr = match kind {
        0 => ((*vt).launch)(statics.0, null_mut(), app, contract, properties.0, &mut result),
        1 => ((*vt).contract)(statics.0, null_mut(), app, contract, args, properties.0, &mut result),
        _ => ((*vt).plugin)(statics.0, app, contract, plugin, args, properties.0, 0, &mut result),
    };
    if !result.is_null() { drop(Com(result)); }
    hr
}

pub unsafe fn start_launch(app: Ptr, arguments: Ptr, token: i64) -> Hr {
    start(0, app, arguments, null_mut(), Guid(0, 0, 0, [0; 8]), null_mut(), token)
}

pub unsafe fn start_contract(app: Ptr, contract: Ptr, args: Ptr, token: i64) -> Hr {
    start(1, app, contract, null_mut(), Guid(0, 0, 0, [0; 8]), args, token)
}

pub unsafe fn start_plugin(app: Ptr, contract: Ptr, plugin_id: Ptr, plugin: Guid, args: Ptr, token: i64) -> Hr {
    start(2, app, contract, plugin_id, plugin, args, token)
}

/// Request the source package through the app-model operation. Caller owns the returned view.
pub unsafe fn receive_share_package(operation: Ptr) -> Result<Ptr, Hr> {
    if !known_build() { return Err(E_NOTIMPL); }
    if operation.is_null() { return Err(E_POINTER); }
    let vt = *(operation as *const *const SharingOperationVt);
    let mut raw = null_mut();
    let hr = ((*vt).request)(operation, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let pending = Com(raw);
    let info = pending.query(&IID_ASYNC_INFO)?;
    let event = CreateEventW(null_mut(), 1, 0, std::ptr::null());
    if event.is_null() { return Err(E_POINTER); }
    let deadline = GetTickCount64().saturating_add(30_000);
    let mut status = 0;
    loop {
        let vt = *(info.0 as *const *const AsyncInfoVt);
        let hr = ((*vt).status)(info.0, &mut status);
        if hr < 0 { CloseHandle(event); return Err(hr); }
        if status != 0 { break; }
        if GetTickCount64() >= deadline { CloseHandle(event); return Err(0x8007_05b4u32 as Hr); }
        let mut index = 0;
        let _ = CoWaitForMultipleHandles(8, 20, 1, &event, &mut index);
    }
    CloseHandle(event);
    if status != 1 {
        let vt = *(info.0 as *const *const AsyncInfoVt);
        let mut error = E_FAIL;
        let _ = ((*vt).error)(info.0, &mut error);
        return Err(if error < 0 { error } else { E_FAIL });
    }
    let vt = *(pending.0 as *const *const AsyncResultVt);
    let mut raw = null_mut();
    let hr = ((*vt).result)(pending.0, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let result = Com(raw);
    let vt = *(result.0 as *const *const DataResultVt);
    let mut raw = null_mut();
    let hr = ((*vt).package)(result.0, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let package = Com(raw).query(&IID_DATA_PACKAGE)?;
    let vt = *(package.0 as *const *const DataPackageVt);
    let mut raw = null_mut();
    let hr = ((*vt).view)(package.0, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let view = Com(raw).query(&IID_DATA_PACKAGE_VIEW)?;
    let raw = view.0;
    std::mem::forget(view);
    Ok(raw)
}

/// Returns a title for UI only; it is never sent to a log.
pub unsafe fn share_title(view: Ptr) -> Result<String, Hr> {
    if view.is_null() { return Err(E_POINTER); }
    let vt = *(view as *const *const DataViewVt);
    let mut raw = null_mut();
    let hr = ((*vt).properties)(view, &mut raw);
    if hr < 0 { return Err(hr); }
    if raw.is_null() { return Err(E_POINTER); }
    let properties = Com(raw).query(&IID_PACKAGE_PROPERTIES)?;
    let vt = *(properties.0 as *const *const PropertiesVt);
    let mut title = null_mut();
    let hr = ((*vt).title)(properties.0, &mut title);
    if hr < 0 { return Err(hr); }
    if title.is_null() { return Ok(String::new()); }
    Ok(take_string(title))
}

unsafe fn take_string(value: Ptr) -> String {
    if value.is_null() { return String::new(); }
    let mut length = 0;
    let chars = WindowsGetStringRawBuffer(value, &mut length);
    let text = if chars.is_null() { String::new() } else {
        let b = &*std::ptr::slice_from_raw_parts(chars, length as usize);
        String::from_utf16_lossy(b)
    };
    WindowsDeleteString(value);
    text
}

unsafe fn await_value(operation: Ptr) -> Result<Ptr, Hr> {
    if operation.is_null() { return Err(E_POINTER); }
    let operation = Com(operation);
    let info = operation.query(&IID_ASYNC_INFO)?;
    let event = CreateEventW(null_mut(), 1, 0, std::ptr::null());
    if event.is_null() { return Err(E_FAIL); }
    let deadline = GetTickCount64().saturating_add(30_000);
    let mut status = 0;
    loop {
        let vt = *(info.0 as *const *const AsyncInfoVt);
        let hr = ((*vt).status)(info.0, &mut status);
        if hr < 0 { CloseHandle(event); return Err(hr); }
        if status != 0 { break; }
        if GetTickCount64() >= deadline { CloseHandle(event); return Err(0x8007_05b4u32 as Hr); }
        let mut index = 0;
        let _ = CoWaitForMultipleHandles(8, 20, 1, &event, &mut index);
    }
    CloseHandle(event);
    if status != 1 {
        let vt = *(info.0 as *const *const AsyncInfoVt);
        let mut error = E_FAIL;
        let _ = ((*vt).error)(info.0, &mut error);
        return Err(if error < 0 { error } else { E_FAIL });
    }
    let vt = *(operation.0 as *const *const AsyncResultVt);
    let mut raw = null_mut();
    let hr = ((*vt).result)(operation.0, &mut raw);
    if hr < 0 { Err(hr) } else { Ok(raw) }
}

/// The caller may display this text or offer it to a selected target; it is never logged.
pub unsafe fn share_text(view: Ptr) -> Result<String, Hr> {
    if view.is_null() { return Err(E_POINTER); }
    let vt = *(view as *const *const DataReadVt);
    let mut operation = null_mut();
    let hr = ((*vt).text)(view, &mut operation);
    if hr < 0 { return Err(hr); }
    Ok(take_string(await_value(operation)?))
}

/// Returns the source's web link, when its data package contains one.
pub unsafe fn share_web_link(view: Ptr) -> Result<String, Hr> {
    if view.is_null() { return Err(E_POINTER); }
    let borrowed = Com(view);
    let second = borrowed.query(&IID_DATA_PACKAGE_VIEW2);
    std::mem::forget(borrowed);
    let second = second?;
    let vt = *(second.0 as *const *const DataView2Vt);
    let mut operation = null_mut();
    let hr = ((*vt).web_link)(second.0, &mut operation);
    if hr < 0 { return Err(hr); }
    let uri = Com(await_value(operation)?).query(&IID_URI)?;
    let vt = *(uri.0 as *const *const UriVt);
    let mut value = null_mut();
    let hr = ((*vt).absolute_uri)(uri.0, &mut value);
    if hr < 0 { Err(hr) } else { Ok(take_string(value)) }
}

/// Each returned IStorageItem has one caller-owned COM reference.
pub unsafe fn share_storage_items(view: Ptr) -> Result<Vec<Ptr>, Hr> {
    if view.is_null() { return Err(E_POINTER); }
    let vt = *(view as *const *const DataReadVt);
    let mut operation = null_mut();
    let hr = ((*vt).files)(view, &mut operation);
    if hr < 0 { return Err(hr); }
    let vector = Com(await_value(operation)?);
    let vt = *(vector.0 as *const *const VectorVt);
    let mut count = 0;
    let hr = ((*vt).size)(vector.0, &mut count);
    if hr < 0 { return Err(hr); }
    if count > 1024 { return Err(E_INVALIDARG); }
    let mut items = Vec::new();
    for index in 0..count {
        let mut raw = null_mut();
        let hr = ((*vt).get_at)(vector.0, index, &mut raw);
        if hr < 0 {
            for item in items { drop(Com(item)); }
            return Err(hr);
        }
        if raw.is_null() {
            for item in items { drop(Com(item)); }
            return Err(E_POINTER);
        }
        items.push(raw);
    }
    Ok(items)
}

/// Find the app-model Share targets for this operation. Each result is caller-owned.
pub unsafe fn share_target_extensions(operation: Ptr) -> Result<Vec<Ptr>, Hr> {
    if !known_build() { return Err(E_NOTIMPL); }
    if operation.is_null() { return Err(E_POINTER); }
    let vt = *(operation as *const *const SharingOperationVt);
    let mut pending = null_mut();
    let hr = ((*vt).extensions)(operation, &mut pending);
    if hr < 0 { return Err(hr); }
    let vector = Com(await_value(pending)?);
    if vector.0.is_null() { return Err(E_POINTER); }
    let vt = *(vector.0 as *const *const VectorVt);
    let mut count = 0;
    let hr = ((*vt).size)(vector.0, &mut count);
    if hr < 0 { return Err(hr); }
    if count > 1024 { return Err(E_INVALIDARG); }
    let mut items = Vec::new();
    for index in 0..count {
        let mut raw = null_mut();
        let hr = ((*vt).get_at)(vector.0, index, &mut raw);
        if hr < 0 || raw.is_null() {
            for item in items { drop(Com(item)); }
            return Err(if hr < 0 { hr } else { E_POINTER });
        }
        items.push(raw);
    }
    Ok(items)
}

/// Ask the app-model operation for its Share-target activation arguments.
pub unsafe fn share_target_arguments(operation: Ptr) -> Result<Ptr, Hr> {
    if !known_build() { return Err(E_NOTIMPL); }
    if operation.is_null() { return Err(E_POINTER); }
    let vt = *(operation as *const *const SharingOperationVt);
    let mut raw = null_mut();
    let hr = ((*vt).target_arguments)(operation, null_mut(), null_mut(), &mut raw);
    if hr < 0 { Err(hr) } else if raw.is_null() { Err(E_POINTER) } else { Ok(raw) }
}

pub unsafe fn share_extension_app_id(extension: Ptr) -> Result<String, Hr> {
    if !known_build() { return Err(E_NOTIMPL); }
    if extension.is_null() { return Err(E_POINTER); }
    let vt = *(extension as *const *const ShareExtensionVt);
    let mut value = null_mut();
    let hr = ((*vt).app_id)(extension, &mut value);
    if hr < 0 { Err(hr) } else { Ok(take_string(value)) }
}

/// Start a selected Share-contract app with arguments made by the source operation.
pub unsafe fn activate_share_target(app_id: &str, target_arguments: Ptr) -> Hr {
    if !known_build() { return E_NOTIMPL; }
    if app_id.is_empty() || target_arguments.is_null() { return E_POINTER; }
    let class = match HString::new("Windows.ApplicationModel.Activation.Private.ApplicationActivation") {
        Ok(value) => value, Err(hr) => return hr,
    };
    let app = match HString::new(app_id) { Ok(value) => value, Err(hr) => return hr };
    let contract = match HString::new("Windows.ShareTarget") { Ok(value) => value, Err(hr) => return hr };
    let mut raw = null_mut();
    let hr = RoGetActivationFactory(class.0, &IID_ACTIVATION_STATICS, &mut raw);
    if hr < 0 { return hr; }
    if raw.is_null() { return E_POINTER; }
    let statics = Com(raw);
    let vt = *(statics.0 as *const *const ActivationStaticsVt);
    let mut result = null_mut();
    let hr = ((*vt).contract)(statics.0, null_mut(), app.0, contract.0, target_arguments, null_mut(), &mut result);
    if !result.is_null() { drop(Com(result)); }
    hr
}

unsafe extern "system" fn broker_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != SID_SHARE_PRESENTATION && *iid != IID_UNKNOWN && *iid != IID_INSPECTABLE && *iid != IID_AGILE {
        return E_NOINTERFACE;
    }
    broker_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn broker_add(this: Ptr) -> u32 {
    let object = &*(this as *const ShareBroker);
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn broker_release(this: Ptr) -> u32 {
    let object = &*(this as *const ShareBroker);
    let old = object.refs.fetch_sub(1, Ordering::Release);
    if old == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut ShareBroker));
    }
    old - 1
}
unsafe extern "system" fn broker_get(_this: Ptr, _name: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    let manager = Box::new(ShareManager { vt: &MANAGER_VT, refs: AtomicU32::new(1),
        active: AtomicUsize::new(0), hidden: AtomicBool::new(false), busy: AtomicBool::new(false) });
    *out = Box::into_raw(manager) as Ptr;
    S_OK
}
unsafe extern "system" fn broker_iids(_this: Ptr, count: *mut u32, ids: *mut *mut Guid) -> Hr {
    if count.is_null() || ids.is_null() { return E_POINTER; }
    *count = 0;
    *ids = null_mut();
    let memory = CoTaskMemAlloc(std::mem::size_of::<Guid>()) as *mut Guid;
    if memory.is_null() { return 0x8007_000eu32 as Hr; }
    *memory = SID_SHARE_PRESENTATION;
    *ids = memory;
    *count = 1;
    S_OK
}
unsafe extern "system" fn broker_class(_this: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    match HString::new("RustyShell.SharePresentation") {
        Ok(value) => { *out = value.0; std::mem::forget(value); S_OK }
        Err(hr) => hr,
    }
}
unsafe extern "system" fn manager_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_SHARE_MANAGER && *iid != IID_UNKNOWN && *iid != IID_INSPECTABLE && *iid != IID_AGILE {
        return E_NOINTERFACE;
    }
    manager_add(this);
    *out = this;
    S_OK
}
unsafe extern "system" fn manager_add(this: Ptr) -> u32 {
    let object = &*(this as *const ShareManager);
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn manager_release(this: Ptr) -> u32 {
    let object = &*(this as *const ShareManager);
    let old = object.refs.fetch_sub(1, Ordering::Release);
    if old == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this as *mut ShareManager));
    }
    old - 1
}
unsafe extern "system" fn manager_iids(_this: Ptr, count: *mut u32, ids: *mut *mut Guid) -> Hr {
    if count.is_null() || ids.is_null() { return E_POINTER; }
    *count = 0;
    *ids = null_mut();
    let memory = CoTaskMemAlloc(std::mem::size_of::<Guid>()) as *mut Guid;
    if memory.is_null() { return 0x8007_000eu32 as Hr; }
    *memory = IID_SHARE_MANAGER;
    *ids = memory;
    *count = 1;
    S_OK
}
unsafe extern "system" fn manager_class(_this: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    match HString::new("RustyShell.SharePicker") {
        Ok(value) => { *out = value.0; std::mem::forget(value); S_OK }
        Err(hr) => hr,
    }
}
unsafe extern "system" fn manager_trust(_this: Ptr, out: *mut i32) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = 0;
    S_OK
}

unsafe fn share_worker(manager: &ShareManager, operation: Ptr, callbacks: Ptr) {
    let operation = Com(operation);
    let callbacks = Com(callbacks);
    let vt = *(callbacks.0 as *const *const ShareCallbacksVt);
    let extensions = match share_target_extensions(operation.0) {
        Ok(values) => values.into_iter().map(Com).collect::<Vec<_>>(),
        Err(_) => { let _ = ((*vt).dismiss)(callbacks.0); return; }
    };
    let mut names = Vec::new();
    let mut choices = Vec::new();
    for (index, extension) in extensions.iter().enumerate() {
        if let Ok(app_id) = share_extension_app_id(extension.0) {
            if !app_id.is_empty() { names.push(app_id); choices.push(index); }
        }
    }
    names.push("Copy to clipboard".to_string());
    let title = receive_share_package(operation.0).ok().and_then(|view| {
        let view = Com(view);
        share_title(view.0).ok()
    }).filter(|text| !text.is_empty()).map(|text| {
        format!("Share: {}", text.chars().take(100).collect::<String>())
    }).unwrap_or_else(|| "Share".to_string());
    let chosen = if manager.hidden.load(Ordering::Acquire) { None } else {
        super::disambig::pick_labels(&names, &title, &manager.active, &manager.hidden)
    };
    let hr = match chosen {
        Some(index) if index < choices.len() => ((*vt).extension)(callbacks.0, extensions[choices[index]].0),
        Some(index) if index == choices.len() => ((*vt).copy)(callbacks.0),
        _ => ((*vt).dismiss)(callbacks.0),
    };
    if hr < 0 { let _ = ((*vt).dismiss)(callbacks.0); }
}

unsafe fn release_stream(stream: Ptr) {
    if !stream.is_null() { drop(Com(stream)); }
}

unsafe extern "system" fn manager_show(this: Ptr, operation: Ptr, callbacks: Ptr, id: *mut Ptr) -> Hr {
    if operation.is_null() || callbacks.is_null() || id.is_null() { return E_POINTER; }
    *id = null_mut();
    if !known_build() { return E_NOTIMPL; }
    let manager = &*(this as *const ShareManager);
    if manager.busy.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() { return E_FAIL; }
    manager.hidden.store(false, Ordering::Release);
    let number = NEXT_SHARE_ID.fetch_add(1, Ordering::Relaxed);
    let value = match HString::new(&format!("RustyShare-{number}")) {
        Ok(value) => value,
        Err(hr) => { manager.busy.store(false, Ordering::Release); return hr; }
    };
    let mut operation_stream = null_mut();
    let hr = CoMarshalInterThreadInterfaceInStream(&IID_SHARING_OPERATION, operation, &mut operation_stream);
    if hr < 0 { release_stream(operation_stream); manager.busy.store(false, Ordering::Release); return hr; }
    let mut callback_stream = null_mut();
    let hr = CoMarshalInterThreadInterfaceInStream(&IID_SHARE_CALLBACKS, callbacks, &mut callback_stream);
    if hr < 0 {
        release_stream(operation_stream);
        release_stream(callback_stream);
        manager.busy.store(false, Ordering::Release);
        return hr;
    }
    let operation_stream = operation_stream as usize;
    let callback_stream = callback_stream as usize;
    manager_add(this);
    let manager_ptr = this as usize;
    let worker = std::thread::Builder::new().name("rusty-share".into()).spawn(move || unsafe {
        let manager = &*(manager_ptr as *const ShareManager);
        let init = CoInitializeEx(null_mut(), 2);
        if init < 0 {
            release_stream(operation_stream as Ptr);
            release_stream(callback_stream as Ptr);
            manager.busy.store(false, Ordering::Release);
            manager_release(manager_ptr as Ptr);
            return;
        }
        let mut operation = null_mut();
        let mut callbacks = null_mut();
        let operation_hr = CoGetInterfaceAndReleaseStream(operation_stream as Ptr, &IID_SHARING_OPERATION, &mut operation);
        let callback_hr = CoGetInterfaceAndReleaseStream(callback_stream as Ptr, &IID_SHARE_CALLBACKS, &mut callbacks);
        if operation_hr >= 0 && callback_hr >= 0 && !operation.is_null() && !callbacks.is_null() {
            share_worker(manager, operation, callbacks);
        } else {
            release_stream(operation);
            release_stream(callbacks);
        }
        CoUninitialize();
        manager.busy.store(false, Ordering::Release);
        manager_release(manager_ptr as Ptr);
    });
    if worker.is_err() {
        release_stream(operation_stream as Ptr);
        release_stream(callback_stream as Ptr);
        manager.busy.store(false, Ordering::Release);
        manager_release(this);
        return E_FAIL;
    }
    *id = value.0;
    std::mem::forget(value);
    S_OK
}
unsafe extern "system" fn manager_error(_this: Ptr, _error: u64) -> Hr {
    let message: Vec<u16> = "Sharing could not complete.\0".encode_utf16().collect();
    let title: Vec<u16> = "Share\0".encode_utf16().collect();
    MessageBoxW(null_mut(), message.as_ptr(), title.as_ptr(), 0);
    S_OK
}
unsafe extern "system" fn manager_hide(this: Ptr) -> Hr {
    let manager = &*(this as *const ShareManager);
    manager.hidden.store(true, Ordering::Release);
    super::disambig::hide_labels(&manager.active);
    S_OK
}
unsafe extern "system" fn manager_family(_this: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    match HString::new("") {
        Ok(value) => { *out = value.0; std::mem::forget(value); S_OK }
        Err(hr) => hr,
    }
}

static BROKER_VT: ShareBrokerVt = ShareBrokerVt {
    base: UnknownVt { query: broker_query, add: broker_add, release: broker_release },
    get_iids: broker_iids, class_name: broker_class, trust: manager_trust, get_broker: broker_get,
};
static MANAGER_VT: ShareManagerVt = ShareManagerVt {
    base: UnknownVt { query: manager_query, add: manager_add, release: manager_release },
    get_iids: manager_iids, class_name: manager_class, trust: manager_trust,
    show: manager_show, error_message: manager_error, hide: manager_hide, host_family: manager_family,
};

pub unsafe fn answer_service(sid: *const std::ffi::c_void, iid: *const std::ffi::c_void, out: *mut Ptr) -> Option<Hr> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    if *(sid as *const Guid) != SID_SHARE_PRESENTATION { return None; }
    *out = null_mut();
    if *(iid as *const Guid) != SID_SHARE_PRESENTATION && *(iid as *const Guid) != IID_UNKNOWN {
        return Some(E_NOINTERFACE);
    }
    if !known_build() { return Some(E_NOTIMPL); }
    let broker = Box::new(ShareBroker { vt: &BROKER_VT, refs: AtomicU32::new(1) });
    *out = Box::into_raw(broker) as Ptr;
    Some(S_OK)
}
