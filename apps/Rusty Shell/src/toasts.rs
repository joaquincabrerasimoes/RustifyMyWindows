//! Notification change receiver for the per-user service on checked Windows builds.

use std::collections::HashMap;
use std::ffi::{c_void, CString};
use std::path::PathBuf;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::sync::atomic::{fence, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Hr = i32;
const E_NOINTERFACE: Hr = 0x8000_4002u32 as i32;
const E_POINTER: Hr = 0x8000_4003u32 as i32;
const E_INVALIDARG: Hr = 0x8007_0057u32 as i32;
const E_FAIL: Hr = 0x8000_4005u32 as i32;
const HKEY_LOCAL_MACHINE: isize = 0x8000_0002u32 as i32 as isize;
const RRF_RT_REG_DWORD: u32 = 0x10;
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);
const IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const CLSID_CONTROLLER: Guid = Guid(0x1ffe_4ffd, 0x25b1, 0x40b1, [0xa1, 0xea, 0xef, 0x63, 0x33, 0x53, 0xbb, 0x4e]);
const IID_CONTROLLER: Guid = Guid(0x2537_d644, 0x8c2f, 0x4449, [0xb8, 0xb6, 0x10, 0x92, 0x88, 0x22, 0x63, 0x0c]);
const IID_DATA_SINK: Guid = Guid(0x13c6_456c, 0xc8eb, 0x4f83, [0x91, 0xb8, 0x9d, 0x42, 0x5f, 0x54, 0x62, 0x10]);
const IID_FILTER_SINK: Guid = Guid(0x2ecb_a535, 0xb4bf, 0x42ed, [0x86, 0xee, 0x93, 0xac, 0x48, 0x80, 0x2d, 0xa9]);
const IID_BADGE_SINK: Guid = Guid(0x061a_79d7, 0x8d8d, 0x48da, [0x88, 0xf4, 0xd2, 0x6b, 0x27, 0x33, 0x32, 0x47]);
const IID_TOAST_SINK: Guid = Guid(0x4a33_8128, 0x9c2f, 0x4567, [0x91, 0x02, 0x06, 0xc8, 0x89, 0xe1, 0x9c, 0x1d]);
const CLSID_QUIET_HOURS: Guid = Guid(0xf533_21fa, 0x34f8, 0x4b7f, [0xb9, 0xa3, 0x36, 0x18, 0x77, 0xcb, 0x94, 0xcf]);
const IID_QUIET_HOURS: Guid = Guid(0x6bff_4732, 0x81ec, 0x4ffb, [0xae, 0x67, 0xb6, 0xc1, 0xbc, 0x29, 0x63, 0x1f]);
const IID_DESKTOP_ACTIVATOR: Guid = Guid(0x1a7e_31ea, 0xc744, 0x4ac4, [0xa0, 0xf6, 0xd2, 0x74, 0xc9, 0x31, 0x48, 0x63]);
const IID_NOTIFICATION_CALLBACK: Guid = Guid(0x53e3_1837, 0x6600, 0x4a81, [0x93, 0x95, 0x75, 0xcf, 0xfe, 0x74, 0x6f, 0x94]);
pub const STATUS_ACTIVATED: u32 = 1;
pub const STATUS_USER_CANCELED: u32 = 2;
pub const STATUS_TIMED_OUT: u32 = 3;
pub const STATUS_PASS_TO_NEXT_SINK: u32 = 4;
pub const STATUS_APPLICATION_HIDDEN: u32 = 4;
pub const STATUS_ACTIVATED_ALTERNATE: u32 = 8;
pub const STATUS_TIMED_OUT_ALTERNATE: u32 = 9;
#[allow(dead_code)]
pub enum SoundChoice<'a> {
    None,
    Custom { source: &'a str, looped: bool },
    Default { scenario: &'a str, looped: bool },
}
#[allow(dead_code)]
pub fn choose_sound<'a>(
    silent: bool,
    source: Option<&'a str>,
    looped: bool,
    app_enabled: bool,
    focus_allowed: bool,
    scenario: &'a str,
) -> SoundChoice<'a> {
    if silent || !app_enabled || !focus_allowed {
        return SoundChoice::None;
    }
    if let Some(source) = source.filter(|value| !value.is_empty()) {
        return SoundChoice::Custom { source, looped };
    }
    SoundChoice::Default { scenario, looped }
}

// NDR32 on x64: NotificationControllerPS's type descriptors declare these extents.
#[repr(C)]
struct NocGroup {
    app_id: *const u16,
    field_08: *const u16,
    display_name: *const u16,
    field_18: *const u16,
    fallback_image: *const u16,
    flags: [u32; 3],
    pad: u32,
}
#[repr(C)]
struct NocRefined {
    item_id: *const u16,
    timestamp: i64,
    text_and_flags: [u8; 0x90],
    group: *const NocGroup,
    rest: [u8; 0xd8],
}
#[repr(C)]
struct NocQuickRow { kind: u32, flags: u32, label: *const u16, data: *const c_void }
#[repr(C)]
struct NocQuickActions { rows: [NocQuickRow; 6] }
#[repr(C)]
struct NocQuickVerb { id: *const u16, flags: u32, pad: u32, title: *const u16,
    image_uri: *const u16, button_flag: u32, pad2: u32, style: *const u16, rest: [u8; 0xa8] }
#[repr(C)]
struct NocQuickVerbData { leading: [*const u16; 2], verbs: [NocQuickVerb; 5], count: u32, pad: u32 }
#[repr(C)]
struct NocQuickPickerItem { id: *const u16, title: *const u16, rest: [u8; 0x70] }
#[repr(C)]
struct NocQuickPicker { id: *const u16, title: *const u16, selected: *const u16, count: u32, pad: u32,
    items: *const NocQuickPickerItem }
#[repr(C)]
struct NocImagePair { uri: *const u16, alt: *const u16 }
const _: [(); 0x18] = [(); std::mem::size_of::<NocQuickRow>()];
const _: [(); 0x90] = [(); std::mem::size_of::<NocQuickActions>()];
const _: [(); 0xd8] = [(); std::mem::size_of::<NocQuickVerb>()];
const _: [(); 0x450] = [(); std::mem::size_of::<NocQuickVerbData>()];
const _: [(); 0x80] = [(); std::mem::size_of::<NocQuickPickerItem>()];
const _: [(); 0x28] = [(); std::mem::size_of::<NocQuickPicker>()];
const _: [(); 0x10] = [(); std::mem::size_of::<NocImagePair>()];
impl NocRefined {
    fn timeout_ms(&self) -> u32 {
        unsafe { std::ptr::read_unaligned((self as *const Self).cast::<u8>().add(0x80).cast::<u32>()) }
    }
    unsafe fn string(&self, offset: usize) -> String {
        let bytes = (self as *const Self).cast::<u8>();
        let ptr = std::ptr::read_unaligned(bytes.add(offset).cast::<*const u16>());
        copy_wide(ptr).unwrap_or_default()
    }
}
#[repr(C)]
struct NocUpdated {
    refined: NocRefined,
    update_id: *const u16,
    update_kind: u32,
    pad: u32,
}
#[repr(C)]
struct NocDeleted {
    item_id: *const u16,
    app_id: *const u16,
    instance: Guid,
    reason: u32,
    source: u32,
}
#[repr(C)]
struct NocBadge {
    app_id: *const u16,
    badge: [u8; 0x38],
    kind: u32,
    state: u32,
}
#[repr(C)]
struct InputPair {
    key: *const u16,
    value: *const u16,
}
#[repr(C)]
struct NocActivation {
    invoke_id: *const u16,
    inputs: *const InputPair,
    input_count: u32,
    pad0: u32,
    system_hints: *const InputPair,
    hint_count: u32,
    caller_window_id: u32,
}
#[repr(C)]
struct NocGroupItemPair {
    app_id: *const u16,
    item_id: *const u16,
}
const _: [(); 0x38] = [(); std::mem::size_of::<NocGroup>()];
const _: [(); 0x180] = [(); std::mem::size_of::<NocRefined>()];
const _: [(); 0x190] = [(); std::mem::size_of::<NocUpdated>()];
const _: [(); 0x28] = [(); std::mem::size_of::<NocDeleted>()];
const _: [(); 0x48] = [(); std::mem::size_of::<NocBadge>()];
const _: [(); 0x10] = [(); std::mem::size_of::<InputPair>()];
const _: [(); 0x28] = [(); std::mem::size_of::<NocActivation>()];
const _: [(); 0x10] = [(); std::mem::size_of::<NocGroupItemPair>()];

#[derive(Clone)]
struct Item {
    timestamp: i64,
}
struct Slot {
    keys: Vec<(String, String)>,
    since: Instant,
    updates: u64,
    raw_flags: Vec<u32>,
}
#[derive(Default)]
struct Model {
    items: HashMap<(String, String), Item>,
    badges: HashMap<String, u32>,
    slots: HashMap<u32, Slot>,
    emptied: u64,
}

// COM unmarshals these strings for the duration of the callback. Keep no borrowed pointer.
unsafe fn copy_wide(ptr: *const u16) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    let mut len = 0usize;
    while len < 16384 && *ptr.add(len) != 0 {
        len += 1;
    }
    if len == 16384 {
        return None;
    }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)))
}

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
struct NotificationCallback { vtbl: *const NotificationCallbackVtable }
#[repr(C)]
struct NotificationCallbackVtable {
    query_interface: unsafe extern "system" fn(*mut NotificationCallback, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut NotificationCallback) -> u32,
    release: unsafe extern "system" fn(*mut NotificationCallback) -> u32,
    activate: unsafe extern "system" fn(*mut NotificationCallback, *const u16, *const u16, *const InputPair, u32) -> Hr,
}
#[repr(C)]
struct ControllerVtable {
    query_interface: unsafe extern "system" fn(*mut Controller, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut Controller) -> u32,
    release: unsafe extern "system" fn(*mut Controller) -> u32,
    save_draft: usize,
    register_data_sink: unsafe extern "system" fn(*mut Controller, *mut DataSink, *mut u32, u32) -> Hr,
    register_toast_sink: unsafe extern "system" fn(*mut Controller, *mut ToastSink, *mut u32, u32, *const u16, u32) -> Hr,
    register_filter_sink: unsafe extern "system" fn(*mut Controller, *mut FilterSink, *mut u32) -> Hr,
    register_badge_sink: unsafe extern "system" fn(*mut Controller, *mut BadgeSink, *mut u32, u32, u32) -> Hr,
    unregister_sink: unsafe extern "system" fn(*mut Controller, u32) -> Hr,
    set_nocenter_status: usize,
    toast_report_status: unsafe extern "system" fn(*mut Controller, *const u16, *const u16, u32) -> Hr,
    delete_notifications: unsafe extern "system" fn(*mut Controller, *const NocGroupItemPair, u32) -> Hr,
    activate_notification_group: usize,
    activate_notification: unsafe extern "system" fn(*mut Controller, *const u16, *const u16, *const NocActivation) -> Hr,
    get_settings_for_aumid: unsafe extern "system" fn(*mut Controller, *const u16, *mut *mut Settings) -> Hr,
}
#[repr(C)]
struct Settings {
    vtbl: *const SettingsVtable,
}
#[repr(C)]
struct SettingsVtable {
    query_interface: unsafe extern "system" fn(*mut Settings, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut Settings) -> u32,
    release: unsafe extern "system" fn(*mut Settings) -> u32,
    get_aumid: usize,
    get_package_full_name: usize,
    get_enabled: unsafe extern "system" fn(*mut Settings, *mut i32) -> Hr,
    put_enabled: usize,
    get_show_banner: unsafe extern "system" fn(*mut Settings, *mut i32) -> Hr,
    put_show_banner: usize,
    get_show_in_center: unsafe extern "system" fn(*mut Settings, *mut i32) -> Hr,
    put_show_in_center: usize,
    get_allow_content_above_lock: usize,
    put_allow_content_above_lock: usize,
    get_allow_urgent: unsafe extern "system" fn(*mut Settings, *mut i32) -> Hr,
    put_allow_urgent: usize,
    rest: [usize; 18],
    get_sound_file: unsafe extern "system" fn(*mut Settings, *mut *mut u16) -> Hr,
}
#[repr(C)]
struct QuietHours {
    vtbl: *const QuietHoursVtable,
}
#[repr(C)]
struct QuietHoursVtable {
    query_interface: unsafe extern "system" fn(*mut QuietHours, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut QuietHours) -> u32,
    release: unsafe extern "system" fn(*mut QuietHours) -> u32,
    get_selected: unsafe extern "system" fn(*mut QuietHours, *mut *mut u16) -> Hr,
    put_selected: unsafe extern "system" fn(*mut QuietHours, *const u16) -> Hr,
    middle: [usize; 4],
    get_off: unsafe extern "system" fn(*mut QuietHours, *mut *mut u16) -> Hr,
    get_moment: usize,
    put_moment: usize,
    get_active: unsafe extern "system" fn(*mut QuietHours, *mut *mut u16) -> Hr,
}
#[repr(C)]
struct DataSink {
    vtbl: *const DataSinkVtable,
    references: AtomicU32,
    added: AtomicU64,
    updated: AtomicU64,
    removed: AtomicU64,
    malformed: AtomicU64,
    model: Arc<Mutex<Model>>,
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
struct ToastSink {
    vtbl: *const ToastSinkVtable,
    references: AtomicU32,
    model: Arc<Mutex<Model>>,
    received: AtomicU64,
    presenter: Option<crate::banner::Presenter>,
}
#[repr(C)]
struct ToastSinkVtable {
    query_interface: unsafe extern "system" fn(*mut ToastSink, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut ToastSink) -> u32,
    release: unsafe extern "system" fn(*mut ToastSink) -> u32,
    slot_new: unsafe extern "system" fn(*mut ToastSink, u32, *const NocRefined, u32) -> Hr,
    slot_update: unsafe extern "system" fn(*mut ToastSink, u32, *const NocUpdated, u32) -> Hr,
    slot_empty: unsafe extern "system" fn(*mut ToastSink, u32, u32) -> Hr,
}
#[repr(C)]
struct BadgeSink {
    vtbl: *const BadgeSinkVtable,
    references: AtomicU32,
    received: AtomicU64,
    model: Arc<Mutex<Model>>,
}
#[repr(C)]
struct BadgeSinkVtable {
    query_interface: unsafe extern "system" fn(*mut BadgeSink, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut BadgeSink) -> u32,
    release: unsafe extern "system" fn(*mut BadgeSink) -> u32,
    badges_changed: unsafe extern "system" fn(*mut BadgeSink, u32, *const NocBadge, u32) -> Hr,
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
    fn CoAllowSetForegroundWindow(object: *mut c_void, reserved: *mut c_void) -> Hr;
    fn CoTaskMemFree(ptr: *mut c_void);
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> isize;
    fn SetForegroundWindow(hwnd: isize) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn FreeLibrary(module: isize) -> i32;
}
fn primary_toast_slots() -> Result<u32, String> {
    fn read_dword(subkey: &str, value: &str) -> Result<u32, String> {
        let mut result = 0u32;
        let mut size = 4u32;
        let status = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, wide(subkey).as_ptr(), wide(value).as_ptr(), RRF_RT_REG_DWORD,
                null_mut(), (&mut result as *mut u32).cast(), &mut size)
        };
        if status != 0 || size != 4 { return Err(format!("toast slot configuration unavailable: {status}")); }
        Ok(result)
    }
    let disabled = read_dword("Software\\Microsoft\\Windows\\CurrentVersion\\Notifications", "DisableStackedPriorityToasts")
        .unwrap_or(0);
    let key = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Controller\\NamedToastSinks\\ActionCenter";
    let slots = read_dword(key, if disabled == 0 { "stackedSlotsAvailable" } else { "slotsAvailable" })?;
    if !(1..=16).contains(&slots) { return Err("invalid ActionCenter slot count".into()); }
    Ok(slots)
}

type SqlOpen = unsafe extern "C" fn(*const i8, *mut *mut c_void, i32, *const i8) -> i32;
type SqlClose = unsafe extern "C" fn(*mut c_void) -> i32;
type SqlPrepare = unsafe extern "C" fn(*mut c_void, *const i8, i32, *mut *mut c_void, *mut *const i8) -> i32;
type SqlStep = unsafe extern "C" fn(*mut c_void) -> i32;
type SqlColumnInt64 = unsafe extern "C" fn(*mut c_void, i32) -> i64;
type SqlFinalize = unsafe extern "C" fn(*mut c_void) -> i32;
type SqlColumnBlob = unsafe extern "C" fn(*mut c_void, i32) -> *const c_void;
type SqlColumnBytes = unsafe extern "C" fn(*mut c_void, i32) -> i32;

struct Sqlite {
    module: isize,
    open: SqlOpen,
    close: SqlClose,
    prepare: SqlPrepare,
    step: SqlStep,
    int64: SqlColumnInt64,
    finalize: SqlFinalize,
    blob: SqlColumnBlob,
    bytes: SqlColumnBytes,
}
impl Sqlite {
    fn load() -> Option<Self> {
        let module = unsafe { LoadLibraryW(wide("winsqlite3.dll").as_ptr()) };
        if module == 0 {
            return None;
        }
        let get = |name: &'static [u8]| unsafe { GetProcAddress(module, name.as_ptr()) };
        let exports = [
            get(b"sqlite3_open_v2\0"),
            get(b"sqlite3_close\0"),
            get(b"sqlite3_prepare_v2\0"),
            get(b"sqlite3_step\0"),
            get(b"sqlite3_column_int64\0"),
            get(b"sqlite3_finalize\0"),
            get(b"sqlite3_column_blob\0"),
            get(b"sqlite3_column_bytes\0"),
        ];
        if exports.iter().any(|p| p.is_null()) {
            unsafe { FreeLibrary(module) };
            return None;
        }
        Some(unsafe {
            Self {
                module,
                open: std::mem::transmute::<*const c_void, SqlOpen>(exports[0]),
                close: std::mem::transmute::<*const c_void, SqlClose>(exports[1]),
                prepare: std::mem::transmute::<*const c_void, SqlPrepare>(exports[2]),
                step: std::mem::transmute::<*const c_void, SqlStep>(exports[3]),
                int64: std::mem::transmute::<*const c_void, SqlColumnInt64>(exports[4]),
                finalize: std::mem::transmute::<*const c_void, SqlFinalize>(exports[5]),
                blob: std::mem::transmute::<*const c_void, SqlColumnBlob>(exports[6]),
                bytes: std::mem::transmute::<*const c_void, SqlColumnBytes>(exports[7]),
            }
        })
    }
    fn count(&self, db: *mut c_void, kind: &str) -> Option<i64> {
        let query = CString::new(format!("SELECT count(*) FROM Notification WHERE Type = '{kind}'")).ok()?;
        let mut statement = null_mut();
        if unsafe { (self.prepare)(db, query.as_ptr(), -1, &mut statement, null_mut()) } != 0 || statement.is_null() {
            if !statement.is_null() {
                unsafe { (self.finalize)(statement) };
            }
            return None;
        }
        let result = if unsafe { (self.step)(statement) } == 100 {
            Some(unsafe { (self.int64)(statement, 0) })
        } else {
            None
        };
        unsafe { (self.finalize)(statement) };
        result
    }
}
impl Drop for Sqlite {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.module) };
    }
}

fn stored_counts() -> Option<(i64, i64)> {
    let mut path = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
    path.push("Microsoft\\Windows\\Notifications\\wpndatabase.db");
    let path = CString::new(path.to_str()?).ok()?;
    let sql = Sqlite::load()?;
    let mut db = null_mut();
    let result = unsafe { (sql.open)(path.as_ptr(), &mut db, 1, std::ptr::null()) };
    if result != 0 || db.is_null() {
        if !db.is_null() {
            unsafe { (sql.close)(db) };
        }
        return None;
    }
    let counts = sql.count(db, "toast").zip(sql.count(db, "badge"));
    unsafe { (sql.close)(db) };
    counts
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
fn valid_records(ptr: *const c_void, count: u32, stride: usize) -> bool {
    count <= 256 && (count == 0 || !ptr.is_null()) && (ptr as usize) % 8 == 0 && (count as usize).checked_mul(stride).is_some()
}
fn guarded(f: impl FnOnce()) -> Hr {
    if catch_unwind(AssertUnwindSafe(f)).is_err() { E_FAIL } else { 0 }
}
fn callback_line(line: String) {
    let _ = catch_unwind(AssertUnwindSafe(|| println!("{line}")));
}
unsafe extern "system" fn added(this: *mut DataSink, _: u32, ptr: *const c_void, count: u32) -> Hr {
    callback_line(format!("callback data-added count={count}"));
    if !valid_records(ptr, count, 0x180) {
        (*this).malformed.fetch_add(1, Ordering::Relaxed);
        return E_INVALIDARG;
    }
    (*this).added.fetch_add(u64::from(count), Ordering::Relaxed);
    guarded(|| unsafe {
        if count != 0 {
            let first = &*ptr.cast::<NocRefined>();
            let records = std::slice::from_raw_parts(first, count as usize);
            let sink = &*this;
            let mut model = sink.model.lock().unwrap_or_else(|e| e.into_inner());
            for record in records {
                if record.group.is_null() { continue; }
                let group = &*record.group;
                if let (Some(app), Some(id)) = (copy_wide(group.app_id), copy_wide(record.item_id)) {
                    model.items.insert((app, id), Item { timestamp: record.timestamp });
                }
            }
        }
    })
}
unsafe extern "system" fn updated(this: *mut DataSink, _: u32, ptr: *const c_void, count: u32) -> Hr {
    callback_line(format!("callback data-updated count={count}"));
    if !valid_records(ptr, count, 0x190) {
        (*this).malformed.fetch_add(1, Ordering::Relaxed);
        return E_INVALIDARG;
    }
    (*this).updated.fetch_add(u64::from(count), Ordering::Relaxed);
    guarded(|| unsafe {
        if count != 0 {
            let first = &*ptr.cast::<NocUpdated>();
            let records = std::slice::from_raw_parts(first, count as usize);
            let sink = &*this;
            let mut model = sink.model.lock().unwrap_or_else(|e| e.into_inner());
            for update in records {
                let record = &update.refined;
                if record.group.is_null() { continue; }
                let group = &*record.group;
                if let (Some(app), Some(id)) = (copy_wide(group.app_id), copy_wide(record.item_id)) {
                    model.items.insert((app, id), Item { timestamp: record.timestamp });
                }
            }
        }
    })
}
unsafe extern "system" fn deleted(this: *mut DataSink, _: u32, ptr: *const c_void, count: u32) -> Hr {
    callback_line(format!("callback data-deleted count={count}"));
    if !valid_records(ptr, count, 0x28) {
        (*this).malformed.fetch_add(1, Ordering::Relaxed);
        return E_INVALIDARG;
    }
    (*this).removed.fetch_add(u64::from(count), Ordering::Relaxed);
    guarded(|| unsafe {
        if count != 0 {
            let first = &*ptr.cast::<NocDeleted>();
            let records = std::slice::from_raw_parts(first, count as usize);
            let sink = &*this;
            let mut model = sink.model.lock().unwrap_or_else(|e| e.into_inner());
            for record in records {
                if let (Some(app), Some(id)) = (copy_wide(record.app_id), copy_wide(record.item_id)) {
                    model.items.remove(&(app, id));
                }
            }
        }
    })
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
    callback_line("callback toast-filter".into());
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
unsafe extern "system" fn toast_query(this: *mut ToastSink, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_TOAST_SINK {
        return E_NOINTERFACE;
    }
    *out = this.cast();
    toast_add_ref(this);
    0
}
unsafe extern "system" fn toast_add_ref(this: *mut ToastSink) -> u32 {
    (*this).references.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn toast_release(this: *mut ToastSink) -> u32 {
    let left = (*this).references.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        fence(Ordering::Acquire);
        drop(Box::from_raw(this));
    }
    left
}
unsafe fn slot_item(record: &NocRefined) -> Option<(String, String)> {
    if record.group.is_null() {
        return None;
    }
    let group = &*record.group;
    Some((copy_wide(group.app_id)?, copy_wide(record.item_id)?))
}
unsafe fn banner_data(record: &NocRefined) -> Option<crate::banner::BannerData> {
    let (app, id) = slot_item(record)?;
    let group = &*record.group;
    let mut body = record.string(0x28);
    let extra = record.string(0x40);
    if !extra.is_empty() {
        if !body.is_empty() { body.push('\n'); }
        body.push_str(&extra);
    }
    let flags = std::ptr::read_unaligned((record as *const NocRefined).cast::<u8>().add(0x88).cast::<u32>());
    let logo_pair = std::ptr::read_unaligned((record as *const NocRefined).cast::<u8>().add(0x110)
        .cast::<*const NocImagePair>());
    let logo = if logo_pair.is_null() { String::new() } else { copy_wide((*logo_pair).uri).unwrap_or_default() };
    let mut data = crate::banner::BannerData {
        app: app.clone(), source: copy_wide(group.display_name).filter(|s| !s.is_empty()).unwrap_or(app), id,
        title: record.string(0x10), body, launch: String::new(), buttons: Vec::new(), input: None,
        scenario: record.string(0xd8),
        sound: [record.string(0x90), record.string(0x98)].into_iter().find(|s| !s.is_empty()),
        silent: flags & 1 != 0, looped: flags & 4 != 0, attribution: record.string(0xf0),
        app_icon: copy_wide(group.fallback_image).unwrap_or_default(),
        logo: if logo.is_empty() { record.string(0x50) } else { logo },
        hero: record.string(0x60), progress: None, selection: None,
    };
    for offset in [0xb0, 0xa8] {
        let quick = std::ptr::read_unaligned((record as *const NocRefined).cast::<u8>().add(offset)
            .cast::<*const NocQuickActions>());
        if quick.is_null() { continue; }
        let actions = &*quick;
        for row in &actions.rows {
            if row.data.is_null() { continue; }
            match row.kind {
                1 => {
                    let verbs = &*row.data.cast::<NocQuickVerbData>();
                    for verb in verbs.verbs.iter().take(verbs.count.min(5) as usize) {
                        if data.buttons.len() == 5 { break; }
                        if let (Some(label), Some(id)) = (copy_wide(verb.title), copy_wide(verb.id)) {
                            if !label.is_empty() {
                                data.buttons.push((label, id, copy_wide(verb.image_uri).unwrap_or_default(),
                                    copy_wide(verb.style).unwrap_or_default()));
                            }
                        }
                    }
                }
                2 if data.input.is_none() => {
                    let base = row.data.cast::<*const u16>();
                    if let Some(id) = copy_wide(*base) {
                        let hint = copy_wide(*base.add(3)).unwrap_or_default();
                        data.input = Some((id, hint));
                    }
                }
                3 if data.selection.is_none() => {
                    let picker = &*row.data.cast::<NocQuickPicker>();
                    if picker.count > 64 || (picker.count != 0 && picker.items.is_null()) { return None; }
                    if let Some(id) = copy_wide(picker.id) {
                        let mut choices = Vec::new();
                        for index in 0..picker.count as usize {
                            let item = &*picker.items.add(index);
                            if let (Some(value), Some(label)) = (copy_wide(item.id), copy_wide(item.title)) {
                                choices.push((value, label));
                            }
                        }
                        data.selection = Some((id, choices));
                    }
                }
                7 if data.progress.is_none() => {
                    let base = row.data.cast::<u8>();
                    let raw = std::ptr::read_unaligned(base.add(0x10).cast::<u64>());
                    let value = f64::from_bits(raw);
                    let title = copy_wide(std::ptr::read_unaligned(base.cast::<*const u16>())).unwrap_or_default();
                    let status = copy_wide(std::ptr::read_unaligned(base.add(8).cast::<*const u16>()))
                        .unwrap_or_default();
                    if value.is_finite() && (0.0..=1.0).contains(&value) {
                        data.progress = Some((value as f32, format!("{title} {status}")));
                    }
                }
                _ => {}
            }
        }
        break;
    }
    Some(data)
}
unsafe fn slot_flags(record: &NocRefined) -> u32 {
    std::ptr::read_unaligned((record as *const NocRefined).cast::<u8>().add(0x70).cast::<u32>())
}
unsafe extern "system" fn toast_new(this: *mut ToastSink, slot: u32, ptr: *const NocRefined, count: u32) -> Hr {
    callback_line(format!("callback toast-new slot={slot} count={count}"));
    if !valid_records(ptr.cast(), count, 0x180) {
        return E_INVALIDARG;
    }
    guarded(|| unsafe {
        let sink = &*this;
        let mut keys = Vec::new();
        let mut raw_flags = Vec::new();
        if count != 0 {
            let first = &*ptr;
            for record in std::slice::from_raw_parts(first, count as usize) {
                if let Some(key) = slot_item(record) {
                    if let Some(presenter) = &sink.presenter {
                        if let Some(data) = banner_data(record) {
                            presenter.post(crate::banner::Event::New { slot, data, duration_ms: record.timeout_ms() });
                        } else {
                            presenter.post(crate::banner::Event::Failed { app: key.0.clone(), id: key.1.clone() });
                        }
                    }
                    keys.push(key);
                    raw_flags.push(slot_flags(record));
                }
            }
        }
        sink.received.fetch_add(u64::from(count), Ordering::Relaxed);
        let mut model = sink.model.lock().unwrap_or_else(|e| e.into_inner());
        model.slots.insert(slot, Slot { keys, since: Instant::now(), updates: 0, raw_flags });
    })
}
unsafe extern "system" fn toast_update(this: *mut ToastSink, slot: u32, ptr: *const NocUpdated, count: u32) -> Hr {
    callback_line(format!("callback toast-updated slot={slot} count={count}"));
    if !valid_records(ptr.cast(), count, 0x190) {
        return E_INVALIDARG;
    }
    guarded(|| unsafe {
        let sink = &*this;
        let mut model = sink.model.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(current) = model.slots.get_mut(&slot) {
            if count != 0 {
                let first = &*ptr;
                for record in std::slice::from_raw_parts(first, count as usize) {
                    if let Some(key) = slot_item(&record.refined) {
                        if let Some(presenter) = &sink.presenter {
                            if let Some(data) = banner_data(&record.refined) {
                                presenter.post(crate::banner::Event::New {
                                    slot, data, duration_ms: record.refined.timeout_ms(),
                                });
                            } else {
                                presenter.post(crate::banner::Event::Failed { app: key.0.clone(), id: key.1.clone() });
                            }
                        }
                        if let Some(index) = current.keys.iter().position(|old| old == &key) {
                            current.raw_flags[index] = slot_flags(&record.refined);
                        } else {
                            current.keys.push(key);
                            current.raw_flags.push(slot_flags(&record.refined));
                        }
                    }
                }
            }
            current.updates += u64::from(count);
        }
    })
}
unsafe extern "system" fn toast_empty(this: *mut ToastSink, slot: u32, _reason: u32) -> Hr {
    callback_line(format!("callback toast-empty slot={slot}"));
    guarded(|| unsafe {
        let sink = &*this;
        let mut model = sink.model.lock().unwrap_or_else(|e| e.into_inner());
        model.slots.remove(&slot);
        if let Some(presenter) = &sink.presenter { presenter.post(crate::banner::Event::Empty { slot }); }
        model.emptied += 1;
    })
}
static TOAST_SINK_VTABLE: ToastSinkVtable = ToastSinkVtable {
    query_interface: toast_query,
    add_ref: toast_add_ref,
    release: toast_release,
    slot_new: toast_new,
    slot_update: toast_update,
    slot_empty: toast_empty,
};
unsafe extern "system" fn badge_query(this: *mut BadgeSink, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    *out = null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_BADGE_SINK {
        return E_NOINTERFACE;
    }
    *out = this.cast();
    badge_add_ref(this);
    0
}
unsafe extern "system" fn badge_add_ref(this: *mut BadgeSink) -> u32 {
    (*this).references.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn badge_release(this: *mut BadgeSink) -> u32 {
    let left = (*this).references.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        fence(Ordering::Acquire);
        drop(Box::from_raw(this));
    }
    left
}
unsafe extern "system" fn badges_changed(this: *mut BadgeSink, _: u32, ptr: *const NocBadge, count: u32) -> Hr {
    callback_line(format!("callback badge-changed count={count}"));
    if !valid_records(ptr.cast(), count, 0x48) {
        return E_INVALIDARG;
    }
    (*this).received.fetch_add(u64::from(count), Ordering::Relaxed);
    guarded(|| unsafe {
        if count != 0 {
            let first = &*ptr;
            let records = std::slice::from_raw_parts(first, count as usize);
            let sink = &*this;
            let mut model = sink.model.lock().unwrap_or_else(|e| e.into_inner());
            for record in records {
                if let Some(app) = copy_wide(record.app_id) {
                    model.badges.insert(app, record.kind);
                }
            }
        }
    })
}
static BADGE_SINK_VTABLE: BadgeSinkVtable = BadgeSinkVtable {
    query_interface: badge_query,
    add_ref: badge_add_ref,
    release: badge_release,
    badges_changed,
};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn version() -> Result<u32, String> {
    let mut v: Version = unsafe { std::mem::zeroed() };
    v.size = std::mem::size_of::<Version>() as u32;
    if unsafe { RtlGetVersion(&mut v) } < 0 {
        return Err("RtlGetVersion failed".into());
    }
    Ok(v.build)
}
struct ComApartment(bool);
impl ComApartment {
    fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(null_mut(), 0) };
        if hr == 0x8001_0106u32 as i32 {
            Ok(Self(false))
        } else if hr < 0 {
            Err(format!("CoInitializeEx failed: {hr:#x}"))
        } else {
            Ok(Self(true))
        }
    }
}
impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.0 { unsafe { CoUninitialize() } }
    }
}

fn controller() -> Result<*mut Controller, String> {
    let mut object = null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_CONTROLLER, null_mut(), 4, &IID_IUNKNOWN, &mut object) };
    if hr < 0 || object.is_null() {
        return Err(format!("notification controller unavailable: {hr:#x}"));
    }
    let unknown = object.cast::<Unknown>();
    let mut queried = null_mut();
    let hr = unsafe { ((*(*unknown).vtbl).query_interface)(unknown, &IID_CONTROLLER, &mut queried) };
    unsafe { ((*(*unknown).vtbl).release)(unknown) };
    if hr < 0 || queried.is_null() {
        return Err(format!("INotificationController unavailable: {hr:#x}"));
    }
    Ok(queried.cast())
}
fn read_app_settings(app: &str) -> Result<(), String> {
    if !crate::known_build(version()?) {
        return Err("notification settings layout unverified on this build".into());
    }
    let _apartment = ComApartment::new()?;
    let controller = controller()?;
    let mut settings: *mut Settings = null_mut();
    let hr = unsafe { ((*(*controller).vtbl).get_settings_for_aumid)(controller, wide(app).as_ptr(), &mut settings) };
    unsafe { ((*(*controller).vtbl).release)(controller) };
    if hr < 0 || settings.is_null() {
        return Err(format!("GetSettingsForAumid failed: {hr:#x}"));
    }
    let mut values = [0i32; 4];
    let methods = unsafe {
        let v = &*(*settings).vtbl;
        [v.get_enabled, v.get_show_banner, v.get_show_in_center, v.get_allow_urgent]
    };
    for (method, value) in methods.into_iter().zip(values.iter_mut()) {
        let hr = unsafe { method(settings, value) };
        if hr < 0 {
            unsafe { ((*(*settings).vtbl).release)(settings) };
            return Err(format!("notification setting getter failed: {hr:#x}"));
        }
    }
    let mut sound: *mut u16 = null_mut();
    let sound_hr = unsafe { ((*(*settings).vtbl).get_sound_file)(settings, &mut sound) };
    let has_sound_file = sound_hr >= 0 && !sound.is_null();
    unsafe {
        if !sound.is_null() { CoTaskMemFree(sound.cast()); }
        ((*(*settings).vtbl).release)(settings);
    }
    if sound_hr < 0 {
        return Err(format!("get_SoundFile failed: {sound_hr:#x}"));
    }
    println!("enabled={} banner={} center={} urgent={} custom_sound={}", values[0], values[1], values[2], values[3], has_sound_file);
    Ok(())
}
fn read_focus() -> Result<(), String> {
    if !crate::known_build(version()?) {
        return Err("Quiet Hours interface unverified on this build".into());
    }
    let _apartment = ComApartment::new()?;
    let mut unknown: *mut c_void = null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_QUIET_HOURS, null_mut(), 1, &IID_IUNKNOWN, &mut unknown) };
    if hr < 0 || unknown.is_null() {
        return Err(format!("Quiet Hours unavailable: {hr:#x}"));
    }
    let object = unknown.cast::<Unknown>();
    let mut queried = null_mut();
    let hr = unsafe { ((*(*object).vtbl).query_interface)(object, &IID_QUIET_HOURS, &mut queried) };
    unsafe { ((*(*object).vtbl).release)(object) };
    if hr < 0 || queried.is_null() {
        return Err(format!("IQuietHoursSettings unavailable: {hr:#x}"));
    }
    let settings = queried.cast::<QuietHours>();
    let methods = unsafe {
        let v = &*(*settings).vtbl;
        [v.get_selected, v.get_off, v.get_active]
    };
    let mut values = [String::new(), String::new(), String::new()];
    for (index, method) in methods.into_iter().enumerate() {
        let mut value: *mut u16 = null_mut();
        let hr = unsafe { method(settings, &mut value) };
        let copied = if hr >= 0 { unsafe { copy_wide(value) } } else { None };
        unsafe { if !value.is_null() { CoTaskMemFree(value.cast()); } }
        if let Some(copied) = copied {
            values[index] = copied;
        } else {
            unsafe { ((*(*settings).vtbl).release)(settings) };
            return Err(format!("Quiet Hours profile getter failed: {hr:#x}"));
        }
    }
    unsafe { ((*(*settings).vtbl).release)(settings) };
    println!("Do not disturb: selected_on={}, active_on={}", values[0] != values[1], values[2] != values[1]);
    Ok(())
}
fn set_focus(enabled: bool, seconds: u64) -> Result<(), String> {
    if !crate::known_build(version()?) { return Err("Quiet Hours interface unverified on this build".into()); }
    let _apartment = ComApartment::new()?;
    let mut unknown = null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_QUIET_HOURS, null_mut(), 1, &IID_IUNKNOWN, &mut unknown) };
    if hr < 0 || unknown.is_null() { return Err(format!("Quiet Hours unavailable: {hr:#x}")); }
    let object = unknown.cast::<Unknown>();
    let mut queried = null_mut();
    let hr = unsafe { ((*(*object).vtbl).query_interface)(object, &IID_QUIET_HOURS, &mut queried) };
    unsafe { ((*(*object).vtbl).release)(object) };
    if hr < 0 || queried.is_null() { return Err(format!("IQuietHoursSettings unavailable: {hr:#x}")); }
    let settings = queried.cast::<QuietHours>();
    let result = (|| {
        let mut old = null_mut();
        let mut off = null_mut();
        let selected_hr = unsafe { ((*(*settings).vtbl).get_selected)(settings, &mut old) };
        let off_hr = unsafe { ((*(*settings).vtbl).get_off)(settings, &mut off) };
        let old_id = if selected_hr >= 0 { unsafe { copy_wide(old) } } else { None };
        let off_id = if off_hr >= 0 { unsafe { copy_wide(off) } } else { None };
        unsafe { if !old.is_null() { CoTaskMemFree(old.cast()); } if !off.is_null() { CoTaskMemFree(off.cast()); } }
        let old_id = old_id.ok_or_else(|| format!("get_UserSelectedProfile failed: {selected_hr:#x}"))?;
        let off_id = off_id.ok_or_else(|| format!("get_OffProfileId failed: {off_hr:#x}"))?;
        let wanted = if enabled { "Microsoft.QuietHoursProfile.PriorityOnly" } else { &off_id };
        if wanted != old_id {
            let hr = unsafe { ((*(*settings).vtbl).put_selected)(settings, wide(wanted).as_ptr()) };
            if hr < 0 { return Err(format!("put_UserSelectedProfile failed: {hr:#x}")); }
        }
        println!("Do not disturb temporarily {} for {seconds} second(s)", if enabled { "on" } else { "off" });
        std::thread::sleep(Duration::from_secs(seconds));
        if wanted != old_id {
            let hr = unsafe { ((*(*settings).vtbl).put_selected)(settings, wide(&old_id).as_ptr()) };
            if hr < 0 { return Err(format!("restoring Do not disturb failed: {hr:#x}")); }
        }
        Ok(())
    })();
    unsafe { ((*(*settings).vtbl).release)(settings) };
    result
}

// The UI passes the exact invoke ID from the toast, including system actions.
#[allow(dead_code)]
pub fn activate_item(app: &str, id: &str, invoke: &str, inputs: &[(String, String)]) -> Result<(), String> {
    if !crate::known_build(version()?) {
        return Err("notification activation layout unverified on this build".into());
    }
    if inputs.len() > 64 {
        return Err("too many toast inputs".into());
    }
    let _apartment = ComApartment::new()?;
    let controller = controller()?;
    let app = wide(app);
    let id = wide(id);
    let invoke = wide(invoke);
    let strings: Vec<(Vec<u16>, Vec<u16>)> = inputs.iter().map(|(key, value)| (wide(key), wide(value))).collect();
    let pairs: Vec<InputPair> = strings.iter().map(|(key, value)| InputPair { key: key.as_ptr(), value: value.as_ptr() }).collect();
    let data = NocActivation {
        invoke_id: invoke.as_ptr(),
        inputs: if pairs.is_empty() { std::ptr::null() } else { pairs.as_ptr() },
        input_count: pairs.len() as u32,
        pad0: 0,
        system_hints: std::ptr::null(),
        hint_count: 0,
        caller_window_id: 0,
    };
    // Action Center attempts this transfer and still calls ActivateNotification if it fails.
    let _ = unsafe { CoAllowSetForegroundWindow(controller.cast(), null_mut()) };
    let hr = unsafe { ((*(*controller).vtbl).activate_notification)(controller, app.as_ptr(), id.as_ptr(), &data) };
    unsafe { ((*(*controller).vtbl).release)(controller) };
    if hr < 0 { Err(format!("toast activation failed: {hr:#x}")) } else { Ok(()) }
}

#[allow(dead_code)]
pub fn dismiss_item(app: &str, id: &str) -> Result<(), String> {
    if !crate::known_build(version()?) {
        return Err("notification deletion layout unverified on this build".into());
    }
    let _apartment = ComApartment::new()?;
    let controller = controller()?;
    let app = wide(app);
    let id = wide(id);
    let pair = NocGroupItemPair { app_id: app.as_ptr(), item_id: id.as_ptr() };
    let hr = unsafe { ((*(*controller).vtbl).delete_notifications)(controller, &pair, 1) };
    unsafe { ((*(*controller).vtbl).release)(controller) };
    if hr < 0 { Err(format!("toast dismissal failed: {hr:#x}")) } else { Ok(()) }
}

#[allow(dead_code)]
pub fn report_status(app: &str, id: &str, status: u32) -> Result<(), String> {
    if !crate::known_build(version()?) {
        return Err("notification status contract unverified on this build".into());
    }
    if status > 10 {
        return Err("unknown toast status".into());
    }
    let _apartment = ComApartment::new()?;
    let controller = controller()?;
    let app = wide(app);
    let id = wide(id);
    let hr = unsafe { ((*(*controller).vtbl).toast_report_status)(controller, app.as_ptr(), id.as_ptr(), status) };
    unsafe { ((*(*controller).vtbl).release)(controller) };
    if hr < 0 { Err(format!("toast status report failed: {hr:#x}")) } else { Ok(()) }
}

#[repr(C)]
struct DesktopActivator {
    vtbl: *const DesktopActivatorVtable,
    references: AtomicU32,
}
#[repr(C)]
struct DesktopActivatorVtable {
    query_interface: unsafe extern "system" fn(*mut DesktopActivator, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut DesktopActivator) -> u32,
    release: unsafe extern "system" fn(*mut DesktopActivator) -> u32,
    activate: unsafe extern "system" fn(*mut DesktopActivator, *const u16, *const u16, Guid, i32,
        *const *const u16, *const *const u16, u32) -> Hr,
    switch_to_shell: unsafe extern "system" fn(*mut DesktopActivator) -> Hr,
}
unsafe extern "system" fn desktop_query(this: *mut DesktopActivator, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_DESKTOP_ACTIVATOR { return E_NOINTERFACE; }
    *out = this.cast(); desktop_add_ref(this); 0
}
unsafe extern "system" fn desktop_add_ref(this: *mut DesktopActivator) -> u32 {
    (*this).references.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn desktop_release(this: *mut DesktopActivator) -> u32 {
    let left = (*this).references.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn desktop_activate(_: *mut DesktopActivator, app: *const u16, args: *const u16,
    class: Guid, _foreground: i32, keys: *const *const u16, values: *const *const u16, count: u32) -> Hr {
    if app.is_null() || count > 64 || (count != 0 && (keys.is_null() || values.is_null())) { return E_INVALIDARG; }
    let mut callback = null_mut();
    let hr = CoCreateInstance(&class, null_mut(), 1 | 4, &IID_NOTIFICATION_CALLBACK, &mut callback);
    if hr < 0 || callback.is_null() { return hr.min(E_FAIL); }
    let callback = callback.cast::<NotificationCallback>();
    let mut pairs = Vec::with_capacity(count as usize);
    for index in 0..count as usize {
        pairs.push(InputPair { key: *keys.add(index), value: *values.add(index) });
    }
    let hr = ((*(*callback).vtbl).activate)(callback, app, args, if pairs.is_empty() { std::ptr::null() } else { pairs.as_ptr() }, count);
    ((*(*callback).vtbl).release)(callback);
    hr
}
unsafe extern "system" fn desktop_switch(_: *mut DesktopActivator) -> Hr {
    let shell = GetShellWindow();
    if shell == 0 || SetForegroundWindow(shell) == 0 { E_FAIL } else { 0 }
}
static DESKTOP_ACTIVATOR_VTABLE: DesktopActivatorVtable = DesktopActivatorVtable {
    query_interface: desktop_query, add_ref: desktop_add_ref, release: desktop_release,
    activate: desktop_activate, switch_to_shell: desktop_switch,
};

/// Answer the one notification service that used to be supplied by twinui.dll.
pub unsafe fn answer_service(sid: *const Guid, iid: *const Guid, out: *mut *mut c_void) -> Option<i32> {
    if sid.is_null() || *sid != IID_DESKTOP_ACTIVATOR { return None; }
    if out.is_null() || iid.is_null() { return Some(E_POINTER); }
    *out = null_mut();
    if !version().is_ok_and(crate::known_build) { return Some(E_NOINTERFACE); }
    if *iid != IID_IUNKNOWN && *iid != IID_DESKTOP_ACTIVATOR { return Some(E_NOINTERFACE); }
    *out = Box::into_raw(Box::new(DesktopActivator { vtbl: &DESKTOP_ACTIVATOR_VTABLE, references: AtomicU32::new(1) })).cast();
    Some(0)
}

fn serve(seconds: u64, suppress: bool, present: bool) -> Result<(), String> {
    if !crate::known_build(version()?) {
        return Err("notification COM layout unverified on this build".into());
    }
    let primary_slots = if present { primary_toast_slots()? } else { 0 };
    let mut presenter = if present { Some(crate::banner::Presenter::start()?) } else { None };
    let _apartment = ComApartment::new()?;
    if !_apartment.0 {
        return Err("toast receiver requires an MTA thread".into());
    }
    let controller = controller()?;
    let sink = Box::into_raw(Box::new(DataSink {
        vtbl: &DATA_SINK_VTABLE,
        references: AtomicU32::new(1),
        added: AtomicU64::new(0),
        updated: AtomicU64::new(0),
        removed: AtomicU64::new(0),
        malformed: AtomicU64::new(0),
        model: Arc::new(Mutex::new(Model::default())),
    }));
    let mut cookie = 0u32;
    // Added, updated, deleted, full payload; include records regardless of presentation flags.
    const DATA_MODE: u32 = 0x110e;
    let hr = unsafe { ((*(*controller).vtbl).register_data_sink)(controller, sink, &mut cookie, DATA_MODE) };
    if hr < 0 {
        unsafe {
            release(sink);
            ((*(*controller).vtbl).release)(controller);
        }
        return Err(format!("data sink registration failed: {hr:#x}"));
    }
    let badge = Box::into_raw(Box::new(BadgeSink {
        vtbl: &BADGE_SINK_VTABLE,
        references: AtomicU32::new(1),
        received: AtomicU64::new(0),
        model: unsafe { (*sink).model.clone() },
    }));
    let mut badge_cookie = 0u32;
    let hr = unsafe { ((*(*controller).vtbl).register_badge_sink)(controller, badge, &mut badge_cookie, 1, 0) };
    if hr < 0 {
        unsafe {
            badge_release(badge);
            ((*(*controller).vtbl).unregister_sink)(controller, cookie);
            release(sink);
            ((*(*controller).vtbl).release)(controller);
        }
        return Err(format!("badge sink registration failed: {hr:#x}"));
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
                ((*(*controller).vtbl).unregister_sink)(controller, badge_cookie);
                badge_release(badge);
                ((*(*controller).vtbl).unregister_sink)(controller, cookie);
                release(sink);
                ((*(*controller).vtbl).release)(controller);
            }
            return Err(format!("toast filter registration failed: {hr:#x}"));
        }
    }
    let mut toast: *mut ToastSink = null_mut();
    let mut toast_cookie = 0u32;
    if present {
        toast = Box::into_raw(Box::new(ToastSink {
            vtbl: &TOAST_SINK_VTABLE,
            references: AtomicU32::new(1),
            model: unsafe { (*sink).model.clone() },
            received: AtomicU64::new(0),
            presenter: presenter.take(),
        }));
        // A distinct name avoids ActionCenter's package lifetime path; bit 8 joins the sequenced presenter path.
        let name = wide("RustyExplorer");
        let hr = unsafe {
            ((*(*controller).vtbl).register_toast_sink)(controller, toast, &mut toast_cookie, primary_slots, name.as_ptr(), 8)
        };
        if hr < 0 {
            unsafe {
                toast_release(toast);
                if suppress {
                    ((*(*controller).vtbl).unregister_sink)(controller, filter_cookie);
                    filter_release(filter);
                }
                ((*(*controller).vtbl).unregister_sink)(controller, badge_cookie);
                badge_release(badge);
                ((*(*controller).vtbl).unregister_sink)(controller, cookie);
                release(sink);
                ((*(*controller).vtbl).release)(controller);
            }
            return Err(format!("toast sink registration failed: {hr:#x}"));
        }
    }
    println!("listening for {seconds} second(s): data mode {DATA_MODE:#x}, badge mode 0{}",
        if present { ", toast name RustyExplorer mode 8" } else { "" });
    std::thread::sleep(Duration::from_secs(seconds));
    let toast_result = if present {
        unsafe { ((*(*controller).vtbl).unregister_sink)(controller, toast_cookie) }
    } else {
        0
    };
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
    let badge_result = unsafe { ((*(*controller).vtbl).unregister_sink)(controller, badge_cookie) };
    let badge_total = unsafe { (*badge).received.load(Ordering::Relaxed) };
    unsafe { badge_release(badge) };
    let toast_total = if present { unsafe { (*toast).received.load(Ordering::Relaxed) } } else { 0 };
    if present {
        unsafe { toast_release(toast) };
    }
    let (item_keys, badge_apps, latest_stamp, slot_summary, emptied) = unsafe {
        let sink_ref = &*sink;
        let model = sink_ref.model.lock().unwrap_or_else(|e| e.into_inner());
        let slots: Vec<_> = model.slots.iter().map(|(number, slot)| {
            (*number, slot.keys.len(), slot.updates, slot.since.elapsed().as_secs(), slot.raw_flags.clone())
        }).collect();
        (model.items.len(), model.badges.len(), model.items.values().map(|item| item.timestamp).max(), slots, model.emptied)
    };
    let totals = unsafe {
        (
            (*sink).added.load(Ordering::Relaxed),
            (*sink).updated.load(Ordering::Relaxed),
            (*sink).removed.load(Ordering::Relaxed),
            (*sink).malformed.load(Ordering::Relaxed),
        )
    };
    unsafe {
        release(sink);
        ((*(*controller).vtbl).release)(controller);
    }
    println!("counts: {} new, {} updated, {} removed, {} invalid callbacks", totals.0, totals.1, totals.2, totals.3);
    println!("badges received: {badge_total}");
    if present {
        println!("toast slot records: {toast_total}; emptied slots: {emptied}");
        for (number, count, updates, age, flags) in slot_summary {
            println!("slot {number}: {count} items, {updates} updates, {age}s open, raw flags {flags:?}");
        }
    }
    println!("model: {item_keys} item keys, {badge_apps} badge apps; latest raw stamp {latest_stamp:?}");
    if totals.0 + totals.1 + totals.2 == 0 {
        println!("no data records arrived: data mode {DATA_MODE:#x}");
    }
    if present && toast_total == 0 {
        println!("no toast records arrived: toast name RustyExplorer mode 8, slots {primary_slots}");
    }
    if badge_total == 0 {
        println!("no badge records arrived: badge mode 0, slots 1");
    }
    if toast_result < 0 || filter_result < 0 || data_result < 0 || badge_result < 0 {
        Err(format!(
            "UnregisterSink failed: toast={toast_result:#x}, filter={filter_result:#x}, data={data_result:#x}, badge={badge_result:#x}"
        ))
    } else {
        Ok(())
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => {
            let build = version()?;
            println!(
                "Windows build {build}; notification receiver: {}",
                if crate::known_build(build) {
                    "available for VM trial"
                } else {
                    "unverified"
                }
            );
            if let Some((toasts, badges)) = stored_counts() {
                println!("stored: {toasts} toasts, {badges} badges");
            } else {
                println!("stored counts unavailable");
            }
            Ok(())
        }
        [serve_arg] if serve_arg == "serve" => serve(60, false, false),
        [serve_arg, seconds_arg, value, ..] if serve_arg == "serve" && seconds_arg == "--seconds" => {
            let seconds = value.parse::<u64>().map_err(|_| "seconds must be an integer".to_string())?;
            if seconds == 0 || seconds > 3600 {
                return Err("seconds must be from 1 to 3600".into());
            }
            let mut suppress = false;
            let mut present = false;
            for arg in &args[3..] {
                match arg.as_str() {
                    "--suppress" if !suppress => suppress = true,
                    "--present" if !present => present = true,
                    _ => return Err("expected --suppress or --present once".into()),
                }
            }
            serve(seconds, suppress, present)
        }
        [settings, app] if settings == "settings" => read_app_settings(app),
        [focus] if focus == "focus" => read_focus(),
        [focus, set, value] if focus == "focus" && set == "--set" && matches!(value.as_str(), "on" | "off") => {
            set_focus(value == "on", 30)
        }
        [focus, set, value, seconds_arg, amount] if focus == "focus" && set == "--set" && seconds_arg == "--seconds"
            && matches!(value.as_str(), "on" | "off") => {
            let seconds = amount.parse::<u64>().map_err(|_| "seconds must be an integer".to_string())?;
            if seconds == 0 || seconds > 3600 { return Err("seconds must be from 1 to 3600".into()); }
            set_focus(value == "on", seconds)
        }
        _ => Err(
            "usage: rusty-shell toasts [focus [--set on|off [--seconds 1..3600]] | settings <AUMID> | \
             serve [--seconds <1..3600> [--suppress] [--present]]]".into(),
        ),
    }
}
