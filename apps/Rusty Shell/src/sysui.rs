//! Read-only system UI event probe. It owns no shell service or presentation window.
use std::ffi::{c_void, CStr};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::{Duration, Instant};

type Hwnd = *mut c_void;
type Handle = *mut c_void;
type Lresult = isize;

#[repr(C)]
struct WndClass {
    size: u32,
    style: u32,
    proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> Lresult>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Handle,
    icon: Handle,
    cursor: Handle,
    background: Handle,
    menu: *const u16,
    name: *const u16,
    small_icon: Handle,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: Point,
    private: u32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    a: u32,
    b: u16,
    c: u16,
    d: [u8; 8],
}

#[repr(C)]
struct PowerBroadcastSetting {
    setting: Guid,
    length: u32,
    data: [u8; 1],
}

#[repr(C, align(8))]
struct DisplayPath([u8; 72]);

#[repr(C, align(8))]
struct DisplayMode([u8; 64]);

#[repr(C)]
struct DeviceInfoHeader { kind: u32, size: u32, adapter: [u32; 2], id: u32 }

#[repr(C)]
struct TargetName {
    header: DeviceInfoHeader,
    flags: u32,
    technology: u32,
    manufacturer: u16,
    product: u16,
    connector: u32,
    friendly: [u16; 64],
    path: [u16; 128],
}

const _: [(); 72] = [(); size_of::<DisplayPath>()];
const _: [(); 64] = [(); size_of::<DisplayMode>()];
const _: [(); 420] = [(); size_of::<TargetName>()];

const VIDEO_BRIGHTNESS: Guid = Guid { a: 0xaded5e82, b: 0xb909, c: 0x4619, d: [0x99, 0x49, 0xf5, 0xd7, 0x1d, 0xac, 0x0b, 0xcb] };
const BATTERY_PERCENT: Guid = Guid { a: 0xa7ad8041, b: 0xb45a, c: 0x4cae, d: [0x87, 0xa3, 0xee, 0xcb, 0xb4, 0x68, 0xa9, 0xe1] };
const AC_DC_SOURCE: Guid = Guid { a: 0x5d3e9a59, b: 0xe9d5, c: 0x4b00, d: [0xa6, 0xbd, 0xff, 0x34, 0xff, 0x51, 0x65, 0x48] };
const ENERGY_SAVER: Guid = Guid { a: 0x550e8400, b: 0xe29b, c: 0x41d4, d: [0xa7, 0x16, 0x44, 0x66, 0x55, 0x44, 0x00, 0x00] };
const IID_IUNKNOWN: Guid = Guid { a: 0, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const CLSID_RADIO_MANAGER: Guid = Guid { a: 0x581333f6, b: 0x28db, c: 0x41be, d: [0xbc, 0x7a, 0xff, 0x20, 0x1f, 0x12, 0xf3, 0xf6] };
const IID_RADIO_MANAGER: Guid = Guid { a: 0xdb3afbfb, b: 0x08e6, c: 0x46c6, d: [0xaa, 0x70, 0xbf, 0x9a, 0x34, 0xc3, 0x0a, 0xb7] };
const IID_CONNECTION_POINT: Guid = Guid { a: 0xb196b286, b: 0xbab4, c: 0x101a, d: [0xb6, 0x9c, 0x00, 0xaa, 0x00, 0x34, 0x1d, 0x07] };
const IID_RADIO_SINK: Guid = Guid { a: 0xb453e674, b: 0xf489, c: 0x41c5, d: [0x99, 0x55, 0x98, 0x3c, 0x9f, 0xc2, 0x64, 0xb2] };
const IID_MEDIA_STATICS: Guid = Guid { a: 0x2050c4ee, b: 0x11a0, c: 0x57de, d: [0xae, 0xd7, 0xc9, 0x7c, 0x70, 0x33, 0x82, 0x45] };
const IID_ASYNC_INFO: Guid = Guid { a: 0x00000036, b: 0, c: 0, d: [0xc0, 0, 0, 0, 0, 0, 0, 0x46] };
const WNF_BACKLIGHT: u64 = 0x158e_0921_a3bc_0875;
const WNF_CAMERA_PRIVACY: u64 = 0x4190_1d26_a3bc_2875;
const WNF_AIRPLANE: u64 = 0x0d8a_0b2e_a3bc_3075;
const WNF_REBOOT_REQUIRED: u64 = 0x4189_1d38_a3bc_2075;

#[repr(C)]
struct Version {
    size: u32, major: u32, minor: u32, build: u32, platform: u32, csd: [u16; 128],
    sp_major: u16, sp_minor: u16, suite: u16, product: u8, reserved: u8,
}

#[repr(C)]
struct RadioManager { vt: *const RadioManagerVtable }
#[repr(C)]
struct RadioManagerVtable {
    query_interface: unsafe extern "system" fn(*mut RadioManager, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut RadioManager) -> u32,
    release: unsafe extern "system" fn(*mut RadioManager) -> u32,
    is_supported: usize,
    get_instances: usize,
    get_system_state: unsafe extern "system" fn(*mut RadioManager, *mut i32, *mut i32, *mut i32) -> i32,
}

#[repr(C)]
struct ConnectionPoint { vt: *const ConnectionPointVtable }
#[repr(C)]
struct ConnectionPointVtable {
    query_interface: unsafe extern "system" fn(*mut ConnectionPoint, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ConnectionPoint) -> u32,
    release: unsafe extern "system" fn(*mut ConnectionPoint) -> u32,
    get_connection_interface: usize,
    get_container: usize,
    advise: unsafe extern "system" fn(*mut ConnectionPoint, *mut c_void, *mut u32) -> i32,
    unadvise: unsafe extern "system" fn(*mut ConnectionPoint, u32) -> i32,
}

#[repr(C)]
struct RadioSink { vt: *const RadioSinkVtable, references: AtomicU32, hwnd: Hwnd }
#[repr(C)]
struct RadioSinkVtable {
    query_interface: unsafe extern "system" fn(*mut RadioSink, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut RadioSink) -> u32,
    release: unsafe extern "system" fn(*mut RadioSink) -> u32,
    instance_added: unsafe extern "system" fn(*mut RadioSink, *mut c_void, *const u16) -> i32,
    instance_removed: unsafe extern "system" fn(*mut RadioSink, *const u16) -> i32,
    system_changed: unsafe extern "system" fn(*mut RadioSink, i32, i32, i32) -> i32,
    instance_changed: unsafe extern "system" fn(*mut RadioSink, *const u16, i32, i32, i32) -> i32,
}

struct RadioSubscription { manager: *mut RadioManager, point: *mut ConnectionPoint, sink: *mut RadioSink, cookie: u32 }

#[repr(C)]
struct Inspectable { vt: *const InspectableVtable }
#[repr(C)]
struct InspectableVtable {
    query_interface: unsafe extern "system" fn(*mut Inspectable, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut Inspectable) -> u32,
    release: unsafe extern "system" fn(*mut Inspectable) -> u32,
    get_iids: usize,
    get_runtime_class_name: usize,
    get_trust_level: usize,
}
#[repr(C)]
struct MediaStatics { vt: *const MediaStaticsVtable }
#[repr(C)]
struct MediaStaticsVtable {
    base: InspectableVtable,
    request_async: unsafe extern "system" fn(*mut MediaStatics, *mut *mut AsyncManager) -> i32,
}
#[repr(C)]
struct AsyncManager { vt: *const AsyncManagerVtable }
#[repr(C)]
struct AsyncManagerVtable {
    base: InspectableVtable,
    put_completed: usize,
    get_completed: usize,
    get_results: unsafe extern "system" fn(*mut AsyncManager, *mut *mut MediaManager) -> i32,
}
#[repr(C)]
struct AsyncBool { vt: *const AsyncBoolVtable }
#[repr(C)]
struct AsyncBoolVtable {
    base: InspectableVtable,
    put_completed: usize,
    get_completed: usize,
    get_results: unsafe extern "system" fn(*mut AsyncBool, *mut u8) -> i32,
}
#[repr(C)]
struct AsyncInfo { vt: *const AsyncInfoVtable }
#[repr(C)]
struct AsyncInfoVtable {
    base: InspectableVtable,
    get_id: usize,
    get_status: unsafe extern "system" fn(*mut AsyncInfo, *mut i32) -> i32,
    get_error_code: usize,
    cancel: unsafe extern "system" fn(*mut AsyncInfo) -> i32,
    close: unsafe extern "system" fn(*mut AsyncInfo) -> i32,
}
#[repr(C)]
struct MediaManager { vt: *const MediaManagerVtable }
#[repr(C)]
struct MediaManagerVtable {
    base: InspectableVtable,
    get_current_session: unsafe extern "system" fn(*mut MediaManager, *mut *mut MediaSession) -> i32,
}
#[repr(C)]
struct MediaSession { vt: *const MediaSessionVtable }
#[repr(C)]
struct MediaSessionVtable {
    base: InspectableVtable,
    get_source_app_id: usize,
    get_media_properties: usize,
    get_timeline: usize,
    get_playback_info: usize,
    try_play: unsafe extern "system" fn(*mut MediaSession, *mut *mut AsyncBool) -> i32,
    try_pause: unsafe extern "system" fn(*mut MediaSession, *mut *mut AsyncBool) -> i32,
    try_stop: unsafe extern "system" fn(*mut MediaSession, *mut *mut AsyncBool) -> i32,
    try_record: usize,
    try_fast_forward: usize,
    try_rewind: usize,
    try_next: unsafe extern "system" fn(*mut MediaSession, *mut *mut AsyncBool) -> i32,
    try_previous: unsafe extern "system" fn(*mut MediaSession, *mut *mut AsyncBool) -> i32,
    try_channel_up: usize,
    try_channel_down: usize,
    try_toggle: unsafe extern "system" fn(*mut MediaSession, *mut *mut AsyncBool) -> i32,
}

static SHELL_MESSAGE: AtomicU32 = AtomicU32::new(0);
static MEDIA_SENDER: OnceLock<mpsc::Sender<u32>> = OnceLock::new();
static MEDIA_RUNNING: AtomicBool = AtomicBool::new(false);
const WM_DISPLAYCHANGE: u32 = 0x007e;
const WM_POWERBROADCAST: u32 = 0x0218;
const WM_HOTKEY: u32 = 0x0312;
const WM_TIMER: u32 = 0x0113;
const WM_WTSSESSION_CHANGE: u32 = 0x02b1;
const WM_RADIO_CHANGE: u32 = 0x8001;
const WM_WNF_CHANGE: u32 = 0x8002;
const PBT_POWERSETTINGCHANGE: usize = 0x8013;
const HSHELL_APPCOMMAND: usize = 12;

#[repr(C)]
struct SystemPowerStatus {
    ac_line: u8, battery_flag: u8, battery_percent: u8, system_status: u8,
    lifetime: u32, full_lifetime: u32,
}
const _: [(); 12] = [(); size_of::<SystemPowerStatus>()];

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Hwnd;
    fn RegisterClassExW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: Handle) -> i32;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32,
        parent: Hwnd, menu: Handle, instance: Handle, param: *mut c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> Lresult;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn RegisterHotKey(hwnd: Hwnd, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(hwnd: Hwnd, id: i32) -> i32;
    fn SetTimer(hwnd: Hwnd, id: usize, interval: u32, callback: *const c_void) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
    fn GetMessageW(message: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(message: *const Msg) -> i32;
    fn DispatchMessageW(message: *const Msg) -> Lresult;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
    fn RegisterPowerSettingNotification(recipient: Handle, setting: *const Guid, flags: u32) -> Handle;
    fn UnregisterPowerSettingNotification(registration: Handle) -> i32;
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(flags: u32, paths: *mut u32, path_data: *mut DisplayPath, modes: *mut u32,
        mode_data: *mut DisplayMode, topology: *mut u32) -> i32;
    fn DisplayConfigGetDeviceInfo(header: *mut DeviceInfoHeader) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const i8) -> *const c_void;
    fn GetLastError() -> u32;
    fn Sleep(milliseconds: u32);
    fn GetLogicalDriveStringsW(length: u32, buffer: *mut u16) -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetDiskFreeSpaceExW(root: *const u16, available: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
}
#[link(name = "wtsapi32", kind = "raw-dylib")]
extern "system" {
    fn WTSRegisterSessionNotification(hwnd: Hwnd, flags: u32) -> i32;
    fn WTSUnRegisterSessionNotification(hwnd: Hwnd) -> i32;
}

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(class: Handle, iid: *const Guid, out: *mut *mut c_void) -> i32;
    fn WindowsCreateString(source: *const u16, length: u32, out: *mut Handle) -> i32;
    fn WindowsDeleteString(value: Handle) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetVersion(version: *mut Version) -> i32;
    fn RtlSubscribeWnfStateChangeNotification(subscription: *mut Handle, state: u64, stamp: u32,
        callback: unsafe extern "system" fn(u64, u32, *const c_void, *mut c_void, *const c_void, u32) -> i32,
        context: *mut c_void, type_id: *const c_void, group: u32, flags: u32) -> i32;
    fn RtlUnsubscribeWnfNotificationWaitForCompletion(subscription: Handle) -> i32;
    fn NtQueryWnfStateData(state: *const u64, type_id: *const c_void, scope: *const c_void,
        stamp: *mut u32, data: *mut c_void, length: *mut u32) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn user32_export(name: &CStr) -> Option<*const c_void> {
    let dll = wide("user32.dll");
    let module = unsafe { GetModuleHandleW(dll.as_ptr()) };
    if module.is_null() { return None; }
    let p = unsafe { GetProcAddress(module, name.as_ptr()) };
    (!p.is_null()).then_some(p)
}

fn known_build() -> bool {
    let mut version: Version = unsafe { zeroed() };
    version.size = size_of::<Version>() as u32;
    if unsafe { RtlGetVersion(&mut version) } < 0 { return false; }
    crate::known_build(version.build)
}

fn show_update_restart() {
    if !known_build() { return; }
    let mut value = 0u32;
    let mut length = 4u32;
    let mut stamp = 0u32;
    let result = unsafe { NtQueryWnfStateData(&WNF_REBOOT_REQUIRED, null(), null(), &mut stamp,
        (&mut value as *mut u32).cast(), &mut length) };
    if result >= 0 && length == 4 { println!("Windows Update restart required: {}", if value == 1 { "yes" } else { "no" }); }
}

unsafe fn release_inspectable(object: *mut c_void) {
    if !object.is_null() {
        let item = object as *mut Inspectable;
        let vt = &*(*item).vt;
        (vt.release)(item);
    }
}

unsafe fn await_operation(object: *mut c_void) -> Result<(), String> {
    let item = object as *mut Inspectable;
    let vt = &*(*item).vt;
    let mut info: *mut c_void = null_mut();
    let hr = (vt.query_interface)(item, &IID_ASYNC_INFO, &mut info);
    if hr < 0 || info.is_null() { return Err(format!("IAsyncInfo unavailable: {hr:#x}")); }
    let info = info as *mut AsyncInfo;
    let info_vt = &*(*info).vt;
    let until = Instant::now() + Duration::from_secs(5);
    let result = loop {
        let mut status = 0;
        let hr = (info_vt.get_status)(info, &mut status);
        if hr < 0 { break Err(format!("async status failed: {hr:#x}")); }
        if status == 1 { break Ok(()); }
        if status == 2 || status == 3 { break Err(format!("async operation ended with status {status}")); }
        if Instant::now() >= until {
            (info_vt.cancel)(info);
            break Err("media request timed out".into());
        }
        Sleep(10);
    };
    release_inspectable(info.cast());
    result
}

unsafe fn send_media_command(command: u32) -> Result<bool, String> {
    let class_name: Vec<u16> = "Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager".encode_utf16().collect();
    let mut class: Handle = null_mut();
    let hr = WindowsCreateString(class_name.as_ptr(), class_name.len() as u32, &mut class);
    if hr < 0 { return Err(format!("WindowsCreateString failed: {hr:#x}")); }
    let mut statics: *mut c_void = null_mut();
    let hr = RoGetActivationFactory(class, &IID_MEDIA_STATICS, &mut statics);
    WindowsDeleteString(class);
    if hr < 0 || statics.is_null() { return Err(format!("media manager activation failed: {hr:#x}")); }
    let statics = statics as *mut MediaStatics;
    let mut request: *mut AsyncManager = null_mut();
    let statics_vt = &*(*statics).vt;
    let hr = (statics_vt.request_async)(statics, &mut request);
    release_inspectable(statics.cast());
    if hr < 0 || request.is_null() { return Err(format!("media manager request failed: {hr:#x}")); }
    let requested = await_operation(request.cast());
    if let Err(error) = requested { release_inspectable(request.cast()); return Err(error); }
    let request_vt = &*(*request).vt;
    let mut manager: *mut MediaManager = null_mut();
    let hr = (request_vt.get_results)(request, &mut manager);
    release_inspectable(request.cast());
    if hr < 0 || manager.is_null() { return Err(format!("media manager result failed: {hr:#x}")); }
    let manager_vt = &*(*manager).vt;
    let mut session: *mut MediaSession = null_mut();
    let hr = (manager_vt.get_current_session)(manager, &mut session);
    release_inspectable(manager.cast());
    if hr < 0 { return Err(format!("current media session failed: {hr:#x}")); }
    if session.is_null() { return Ok(false); }
    let session_vt = &*(*session).vt;
    let mut operation: *mut AsyncBool = null_mut();
    let hr = match command {
        11 => (session_vt.try_next)(session, &mut operation),
        12 => (session_vt.try_previous)(session, &mut operation),
        13 => (session_vt.try_stop)(session, &mut operation),
        14 => (session_vt.try_toggle)(session, &mut operation),
        _ => 0x8007_0057u32 as i32,
    };
    release_inspectable(session.cast());
    if hr < 0 || operation.is_null() { return Err(format!("media command failed: {hr:#x}")); }
    let waited = await_operation(operation.cast());
    if let Err(error) = waited { release_inspectable(operation.cast()); return Err(error); }
    let operation_vt = &*(*operation).vt;
    let mut accepted = 0u8;
    let hr = (operation_vt.get_results)(operation, &mut accepted);
    release_inspectable(operation.cast());
    if hr < 0 { return Err(format!("media command result failed: {hr:#x}")); }
    Ok(accepted != 0)
}

unsafe extern "system" fn radio_query(this: *mut RadioSink, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if this.is_null() || iid.is_null() || out.is_null() { return 0x8000_4003u32 as i32; }
    *out = null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_RADIO_SINK { return 0x8000_4002u32 as i32; }
    *out = this.cast();
    radio_add_ref(this);
    0
}

unsafe extern "system" fn radio_add_ref(this: *mut RadioSink) -> u32 {
    let sink = &*this;
    sink.references.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn radio_release(this: *mut RadioSink) -> u32 {
    let sink = &*this;
    let old = sink.references.fetch_sub(1, Ordering::Release);
    if old == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this));
        0
    } else { old - 1 }
}

unsafe extern "system" fn radio_added(this: *mut RadioSink, _instance: *mut c_void, _id: *const u16) -> i32 {
    let sink = &*this;
    PostMessageW(sink.hwnd, WM_RADIO_CHANGE, 2, 0);
    0
}

unsafe extern "system" fn radio_removed(this: *mut RadioSink, _id: *const u16) -> i32 {
    let sink = &*this;
    PostMessageW(sink.hwnd, WM_RADIO_CHANGE, 3, 0);
    0
}

unsafe extern "system" fn radio_system_changed(this: *mut RadioSink, enabled: i32, _ui_enabled: i32, reason: i32) -> i32 {
    let sink = &*this;
    PostMessageW(sink.hwnd, WM_RADIO_CHANGE, if enabled == 0 { 0 } else { 1 }, reason as isize);
    0
}

unsafe extern "system" fn radio_instance_changed(this: *mut RadioSink, _id: *const u16, _state: i32, _unknown: i32,
    reason: i32) -> i32 {
    let sink = &*this;
    PostMessageW(sink.hwnd, WM_RADIO_CHANGE, 4, reason as isize);
    0
}

static RADIO_SINK_VTABLE: RadioSinkVtable = RadioSinkVtable {
    query_interface: radio_query, add_ref: radio_add_ref, release: radio_release,
    instance_added: radio_added, instance_removed: radio_removed, system_changed: radio_system_changed,
    instance_changed: radio_instance_changed,
};

unsafe fn subscribe_radio(hwnd: Hwnd) -> Result<RadioSubscription, String> {
    let mut out: *mut c_void = null_mut();
    let hr = CoCreateInstance(&CLSID_RADIO_MANAGER, null_mut(), 0x17, &IID_RADIO_MANAGER, &mut out);
    if hr < 0 || out.is_null() { return Err(format!("radio manager activation failed: {hr:#x}")); }
    let manager = out as *mut RadioManager;
    let manager_vt = &*(*manager).vt;
    let mut point_out: *mut c_void = null_mut();
    let hr = (manager_vt.query_interface)(manager, &IID_CONNECTION_POINT, &mut point_out);
    if hr < 0 || point_out.is_null() {
        (manager_vt.release)(manager);
        return Err(format!("radio connection point unavailable: {hr:#x}"));
    }
    let point = point_out as *mut ConnectionPoint;
    let point_vt = &*(*point).vt;
    let sink = Box::into_raw(Box::new(RadioSink { vt: &RADIO_SINK_VTABLE, references: AtomicU32::new(1), hwnd }));
    let mut cookie = 0u32;
    let hr = (point_vt.advise)(point, sink.cast(), &mut cookie);
    if hr < 0 {
        radio_release(sink);
        (point_vt.release)(point);
        (manager_vt.release)(manager);
        return Err(format!("radio event subscription failed: {hr:#x}"));
    }
    let (mut enabled, mut ui_enabled, mut reason) = (0, 0, 0);
    if (manager_vt.get_system_state)(manager, &mut enabled, &mut ui_enabled, &mut reason) >= 0 {
        println!("airplane mode: {}", if enabled == 0 { "on" } else { "off" });
    }
    Ok(RadioSubscription { manager, point, sink, cookie })
}

unsafe fn unsubscribe_radio(subscription: RadioSubscription) {
    let point_vt = &*(*subscription.point).vt;
    let manager_vt = &*(*subscription.manager).vt;
    (point_vt.unadvise)(subscription.point, subscription.cookie);
    (point_vt.release)(subscription.point);
    (manager_vt.release)(subscription.manager);
    radio_release(subscription.sink);
}

unsafe extern "system" fn wnf_callback(state: u64, _stamp: u32, _type_id: *const c_void, context: *mut c_void,
    data: *const c_void, length: u32) -> i32 {
    let event = match state {
        WNF_BACKLIGHT => 1,
        WNF_CAMERA_PRIVACY => 2,
        WNF_AIRPLANE => 3,
        WNF_REBOOT_REQUIRED => 4,
        _ => 0,
    };
    if event != 0 && !context.is_null() {
        let value = if !data.is_null() && length >= 4 { std::ptr::read_unaligned(data as *const u32) } else { u32::MAX };
        PostMessageW(context, WM_WNF_CHANGE, event, value as isize);
    }
    0
}

fn display_paths(flags: u32) -> Result<(u32, Vec<DisplayPath>), String> {
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    for _ in 0..3 {
        let (mut path_count, mut mode_count) = (0, 0);
        let status = unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
        if status != 0 { return Err(format!("GetDisplayConfigBufferSizes failed: {status}")); }
        if path_count > 256 || mode_count > 512 { return Err("display configuration exceeds probe limits".into()); }
        let mut paths: Vec<DisplayPath> = (0..path_count.max(1)).map(|_| DisplayPath([0; 72])).collect();
        let mut modes: Vec<DisplayMode> = (0..mode_count.max(1)).map(|_| DisplayMode([0; 64])).collect();
        let mut topology = 0;
        let topology_ptr = if flags == 4 { &mut topology } else { null_mut() };
        let status = unsafe { QueryDisplayConfig(flags, &mut path_count, paths.as_mut_ptr(),
            &mut mode_count, modes.as_mut_ptr(), topology_ptr) };
        if status == 0 { paths.truncate(path_count as usize); return Ok((topology, paths)); }
        if status != ERROR_INSUFFICIENT_BUFFER { return Err(format!("QueryDisplayConfig failed: {status}")); }
    }
    Err("display configuration changed during query".into())
}

fn show_projection() {
    match display_paths(4) {
        Ok((current, _)) => {
            for (id, name) in [(1, "PC screen only"), (2, "Duplicate"), (4, "Extend"), (8, "Second screen only")] {
                println!("projection: {name}{}", if current == id { " [current]" } else { "" });
            }
            if ![1, 2, 4, 8].contains(&current) { println!("projection: current topology={current}, outside the four standard modes"); }
        }
        Err(error) => println!("projection: {error}"),
    }
}

fn show_connected_wireless_displays() {
    match display_paths(2) {
        Ok((_, paths)) => {
            let mut count = 0;
            for path in paths {
                let bytes = &path.0;
                let technology = u32::from_le_bytes(bytes[36..40].try_into().unwrap());
                if technology != 15 { continue; }
                let adapter = [u32::from_le_bytes(bytes[20..24].try_into().unwrap()),
                    u32::from_le_bytes(bytes[24..28].try_into().unwrap())];
                let id = u32::from_le_bytes(bytes[28..32].try_into().unwrap());
                let mut name = TargetName { header: DeviceInfoHeader { kind: 2, size: size_of::<TargetName>() as u32, adapter, id },
                    flags: 0, technology: 0, manufacturer: 0, product: 0, connector: 0, friendly: [0; 64], path: [0; 128] };
                let status = unsafe { DisplayConfigGetDeviceInfo(&mut name.header) };
                if status == 0 {
                    let end = name.friendly.iter().position(|&c| c == 0).unwrap_or(name.friendly.len());
                    println!("connected wireless display: {}", String::from_utf16_lossy(&name.friendly[..end]));
                } else { println!("connected wireless display: target {id}, name query failed: {status}"); }
                count += 1;
            }
            if count == 0 { println!("connected wireless displays: none"); }
        }
        Err(error) => println!("connected wireless displays: {error}"),
    }
}

fn show_power_and_storage() {
    let mut status: SystemPowerStatus = unsafe { zeroed() };
    if unsafe { GetSystemPowerStatus(&mut status) } != 0 {
        if status.battery_flag & 128 == 0 {
            let level = if status.battery_percent <= 100 { format!("{}%", status.battery_percent) } else { "unknown".into() };
            let warning = if status.battery_flag & 4 != 0 { "critical" }
                else if status.battery_flag & 2 != 0 { "low" } else { "normal" };
            println!("battery: {level}, {warning}, {}", if status.ac_line == 1 { "AC" } else { "battery power" });
        }
        println!("energy saver: {}", if status.system_status == 1 { "on" } else { "off" });
    }
    let mut roots = [0u16; 512];
    let length = unsafe { GetLogicalDriveStringsW(roots.len() as u32, roots.as_mut_ptr()) } as usize;
    if length == 0 || length >= roots.len() { return; }
    let mut offset = 0;
    while offset < length {
        let end = offset + roots[offset..length].iter().position(|&c| c == 0).unwrap_or(length - offset);
        if end == offset { break; }
        let root = &roots[offset..=end];
        if unsafe { GetDriveTypeW(root.as_ptr()) } == 3 {
            let (mut available, mut total) = (0u64, 0u64);
            if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut available, &mut total, null_mut()) } != 0
                && available < 2 * 1024 * 1024 * 1024 {
                println!("low disk: {} has {} MiB available", String::from_utf16_lossy(&root[..root.len() - 1]),
                    available / (1024 * 1024));
            }
        }
        offset = end + 1;
    }
}

unsafe extern "system" fn window_proc(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> Lresult {
    std::panic::catch_unwind(|| unsafe { dispatch_message(hwnd, message, wp, lp) })
        .unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, message, wp, lp) })
}

unsafe fn dispatch_message(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> Lresult {
    if message != 0 && message == SHELL_MESSAGE.load(Ordering::Relaxed) && wp == HSHELL_APPCOMMAND {
        let command = ((lp as usize >> 16) & 0x0fff) as u32;
        let kind = match command {
            8..=10 => "volume", 11..=14 | 46..=52 => "media", 24 | 44 => "microphone", _ => "other app command",
        };
        println!("{kind}: APPCOMMAND {command}");
        if (11..=14).contains(&command) && MEDIA_RUNNING.load(Ordering::Relaxed) {
            if let Some(sender) = MEDIA_SENDER.get() { let _ = sender.send(command); }
        }
        return 0; // Observation only: do not consume a key needed by another handler.
    }
    match message {
        WM_DISPLAYCHANGE => { println!("display: configuration changed"); show_projection(); show_connected_wireless_displays(); 0 }
        WM_POWERBROADCAST if wp == PBT_POWERSETTINGCHANGE && lp != 0 => {
            let event = &*(lp as *const PowerBroadcastSetting);
            if event.setting == VIDEO_BRIGHTNESS && event.length >= 1 {
                println!("brightness: {}%", event.data[0]);
            } else if event.setting == BATTERY_PERCENT && event.length >= 4 {
                let value = std::ptr::read_unaligned(event.data.as_ptr() as *const u32);
                println!("battery: {value}%");
            } else if event.setting == AC_DC_SOURCE && event.length >= 4 {
                let value = std::ptr::read_unaligned(event.data.as_ptr() as *const u32);
                println!("power source: {value}");
            } else if event.setting == ENERGY_SAVER && event.length >= 4 {
                let value = std::ptr::read_unaligned(event.data.as_ptr() as *const u32);
                println!("energy saver: {}", if value == 0 { "off" } else { "on" });
            }
            1
        }
        WM_POWERBROADCAST => { println!("power: event={wp}"); 1 }
        WM_WTSSESSION_CHANGE => {
            if wp == 7 { println!("session: locked"); }
            else if wp == 8 { println!("session: unlocked"); }
            0
        }
        WM_RADIO_CHANGE => {
            match wp {
                0 => println!("airplane mode: on (reason={lp})"),
                1 => println!("airplane mode: off (reason={lp})"),
                2 => println!("radio: device added"),
                3 => println!("radio: device removed"),
                _ => println!("radio: device state changed (reason={lp})"),
            }
            0
        }
        WM_WNF_CHANGE => {
            if wp == 4 { println!("Windows Update restart required: {}", if lp == 1 { "yes" } else { "no" }); }
            else {
                let state = match wp { 1 => "keyboard backlight", 2 => "camera privacy", 3 => "airplane mode", _ => "unknown" };
                println!("{state}: state changed (raw first DWORD={:#x})", lp as u32);
            }
            0
        }
        WM_HOTKEY => {
            println!("shortcut: {}", match wp { 1 => "Win+P projection", 2 => "Win+K cast", _ => "other" });
            if wp == 2 {
                if let Err(error) = crate::miracast::show() { eprintln!("wireless display panel: {error}"); }
            }
            0
        }
        WM_TIMER if wp == 1 => { PostQuitMessage(0); 0 }
        WM_TIMER if wp == 2 => { show_power_and_storage(); 0 }
        _ => DefWindowProcW(hwnd, message, wp, lp),
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let shell = unsafe { GetShellWindow() };
    println!("shell window: {}", if shell.is_null() { "absent" } else { "present" });
    let register = user32_export(CStr::from_bytes_with_nul(b"RegisterShellHookWindow\0").unwrap());
    let deregister = user32_export(CStr::from_bytes_with_nul(b"DeregisterShellHookWindow\0").unwrap());
    println!("shell hook registration: {}", if register.is_some() && deregister.is_some() { "available" } else { "unavailable" });
    let radio_known = known_build();
    println!("radio event layout: {}", if radio_known { "known for this build" } else { "unverified build" });
    show_projection();
    show_connected_wireless_displays();
    show_power_and_storage();
    show_update_restart();
    if args.is_empty() { return Ok(()); }
    if args.len() != 3 || args[0] != "serve" || args[1] != "--seconds" {
        return Err("usage: sysui [serve --seconds 1..3600]".into());
    }
    let seconds: u32 = args[2].parse().map_err(|_| "seconds must be an integer")?;
    if !(1..=3600).contains(&seconds) { return Err("seconds must be in 1..3600".into()); }

    let name = wide("RustyShellSysUiProbe");
    let shell_name = wide("SHELLHOOK");
    let instance = unsafe { GetModuleHandleW(null()) };
    if instance.is_null() { return Err("GetModuleHandleW failed".into()); }
    let class = WndClass { size: size_of::<WndClass>() as u32, style: 0, proc: Some(window_proc), cls_extra: 0, wnd_extra: 0,
        instance, icon: null_mut(), cursor: null_mut(), background: null_mut(), menu: null(), name: name.as_ptr(), small_icon: null_mut() };
    if unsafe { RegisterClassExW(&class) } == 0 { return Err(format!("RegisterClassExW failed: {}", unsafe { GetLastError() })); }
    let hwnd = unsafe { CreateWindowExW(0, name.as_ptr(), name.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, null_mut()) };
    if hwnd.is_null() {
        let error = unsafe { GetLastError() };
        unsafe { UnregisterClassW(name.as_ptr(), instance) };
        return Err(format!("CreateWindowExW failed: {error}"));
    }
    let hook_message = unsafe { RegisterWindowMessageW(shell_name.as_ptr()) };
    SHELL_MESSAGE.store(hook_message, Ordering::Relaxed);
    let hook: Option<unsafe extern "system" fn(Hwnd) -> i32> = register.map(|p| unsafe { std::mem::transmute(p) });
    let unhook: Option<unsafe extern "system" fn(Hwnd) -> i32> = deregister.map(|p| unsafe { std::mem::transmute(p) });
    let hooked = hook_message != 0 && unhook.is_some() && hook.is_some_and(|f| unsafe { f(hwnd) != 0 });
    println!("app command events: {}", if hooked { "registered" } else { "unavailable" });
    // Keep projection off an occupied shell; Win+K is attempted for our own panel.
    let projection = shell.is_null() && unsafe { RegisterHotKey(hwnd, 1, 8 | 0x4000, b'P' as u32) != 0 };
    let cast = unsafe { RegisterHotKey(hwnd, 2, 8 | 0x4000, b'K' as u32) != 0 };
    let state = |registered| if registered { "registered" } else if shell.is_null() { "occupied" } else { "existing shell" };
    println!("Win+P: {}; Win+K: {}", state(projection), state(cast));
    let power_registrations: Vec<Handle> = [VIDEO_BRIGHTNESS, BATTERY_PERCENT, AC_DC_SOURCE, ENERGY_SAVER].iter().filter_map(|guid| {
        let handle = unsafe { RegisterPowerSettingNotification(hwnd, guid, 0) };
        if handle.is_null() { println!("power event registration failed: {}", unsafe { GetLastError() }); None } else { Some(handle) }
    }).collect();
    let session_registered = unsafe { WTSRegisterSessionNotification(hwnd, 0) != 0 };
    println!("session changes: {}", if session_registered { "registered" } else { "unavailable" });
    let mut wnf_registrations = Vec::new();
    if radio_known {
        for (state_name, label) in [(WNF_BACKLIGHT, "keyboard backlight"), (WNF_CAMERA_PRIVACY, "camera privacy"),
            (WNF_AIRPLANE, "airplane mode"), (WNF_REBOOT_REQUIRED, "Windows Update restart")] {
            let mut registration: Handle = null_mut();
            let status = unsafe { RtlSubscribeWnfStateChangeNotification(&mut registration, state_name, 0, wnf_callback,
                hwnd, null(), 0, 1) };
            if status >= 0 && !registration.is_null() {
                println!("{label}: WNF subscribed");
                wnf_registrations.push(registration);
            } else { println!("{label}: WNF subscription failed: {status:#x}"); }
        }
    }
    let mut radio_apartment = false;
    let mut radio_subscription = None;
    if radio_known {
        let hr = unsafe { CoInitializeEx(null_mut(), 2) };
        if hr >= 0 {
            radio_apartment = true;
            match unsafe { subscribe_radio(hwnd) } {
                Ok(subscription) => { println!("radio events: subscribed"); radio_subscription = Some(subscription); }
                Err(error) => println!("radio events: {error}"),
            }
        } else { println!("radio events: COM initialization failed: {hr:#x}"); }
    } else { println!("radio events: private interface requires Windows build 26200"); }
    let timer = unsafe { SetTimer(hwnd, 1, seconds * 1000, null()) };
    let status_timer = unsafe { SetTimer(hwnd, 2, 60_000, null()) };
    let (media_sender, media_receiver) = mpsc::channel::<u32>();
    let media_worker = std::thread::Builder::new().name("sysui-media".into()).spawn(move || {
        let initialized = unsafe { RoInitialize(1) };
        if initialized < 0 { println!("media control: RoInitialize failed: {initialized:#x}"); return; }
        for command in media_receiver {
            if command == 0 || !MEDIA_RUNNING.load(Ordering::Relaxed) { break; }
            let result = unsafe { send_media_command(command) };
            match result {
                Ok(true) => println!("media command {command}: accepted"),
                Ok(false) => println!("media command {command}: no current session or player declined"),
                Err(error) => println!("media command {command}: {error}"),
            }
        }
        unsafe { RoUninitialize(); }
    });
    if media_worker.is_ok() { MEDIA_RUNNING.store(true, Ordering::Relaxed); let _ = MEDIA_SENDER.set(media_sender.clone()); }
    else if let Err(error) = &media_worker { println!("media worker failed: {error}"); }
    let mut result = Ok(());
    if timer == 0 { result = Err(format!("SetTimer failed: {}", unsafe { GetLastError() })); }
    else {
        loop {
            let mut msg: Msg = unsafe { zeroed() };
            let status = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            if status <= 0 {
                if status < 0 { result = Err(format!("GetMessageW failed: {}", unsafe { GetLastError() })); }
                break;
            }
            unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
    }
    unsafe {
        if timer != 0 { KillTimer(hwnd, 1); }
        if status_timer != 0 { KillTimer(hwnd, 2); }
        if projection { UnregisterHotKey(hwnd, 1); }
        if cast { UnregisterHotKey(hwnd, 2); }
        if hooked { if let Some(f) = unhook { f(hwnd); } }
        for registration in power_registrations { UnregisterPowerSettingNotification(registration); }
        if session_registered { WTSUnRegisterSessionNotification(hwnd); }
        for registration in wnf_registrations { RtlUnsubscribeWnfNotificationWaitForCompletion(registration); }
        if let Some(subscription) = radio_subscription { unsubscribe_radio(subscription); }
        if radio_apartment { CoUninitialize(); }
        DestroyWindow(hwnd);
        UnregisterClassW(name.as_ptr(), instance);
    }
    MEDIA_RUNNING.store(false, Ordering::Relaxed);
    let _ = media_sender.send(0);
    if let Ok(worker) = media_worker { let _ = worker.join(); }
    result
}
