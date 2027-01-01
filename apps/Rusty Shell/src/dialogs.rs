//! Read-only dialog inventory and the drag service used by dialog clients.
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

type Hkey = *mut c_void;
type Hwnd = *mut c_void;
const HKCR: Hkey = 0x8000_0000usize as Hkey;
const HKLM: Hkey = 0x8000_0002usize as Hkey;
const KEY_READ: u32 = 0x20019;
const S_OK: i32 = 0;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_NOTIMPL: i32 = 0x8000_4001u32 as i32;
const ERROR_NOT_FOUND: i32 = 0x8007_0490u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const SID_SHELL_DROP_TARGET: Guid = Guid(0xe1a2097b, 0xbd37, 0x48bb, [0x99, 0xd3, 0xa3, 0xb8, 0x00, 0x35, 0xfb, 0x57]);
const IID_SHELL_DROP_TARGET: Guid = Guid(0xe0b21fdb, 0x324b, 0x4ca2, [0xaf, 0x6e, 0x1c, 0xb4, 0x98, 0xbc, 0xae, 0xfd]);
const IID_DRAG_VIEW_TRACKER: Guid = Guid(0x924cae84, 0x12c0, 0x4f00, [0x9e, 0xd6, 0x9e, 0xc9, 0x10, 0x30, 0x0e, 0x96]);

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

/// Called by the shell broker's temporary service path.
/// The private interfaces are exposed only on the image where their layouts were read.
pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut *mut c_void) -> Option<i32> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    let service = &*(sid as *const Guid);
    let requested = &*(iid as *const Guid);
    if *service == SID_SHELL_DROP_TARGET {
        *out = null_mut();
        if *requested != IID_SHELL_DROP_TARGET && *requested != IID_UNKNOWN { return Some(E_NOINTERFACE); }
        if !os_build().is_some_and(|v| crate::known_build(v.0)) || !owns_shell_window() { return Some(E_NOTIMPL); }
        let tracker = Box::into_raw(Box::new(DragTracker {
            vtable: &DRAG_TRACKER_VTABLE,
            refs: AtomicU32::new(1),
            operations: Mutex::new(Vec::new()),
        }));
        let object = Box::into_raw(Box::new(DropService {
            vtable: &DROP_SERVICE_VTABLE,
            refs: AtomicU32::new(1),
            tracker,
        }));
        *out = object.cast();
        return Some(S_OK);
    }
    None
}

fn owns_shell_window() -> bool {
    unsafe {
        let shell = GetShellWindow();
        let mut owner = 0u32;
        !shell.is_null() && GetWindowThreadProcessId(shell, &mut owner) != 0 && owner == GetCurrentProcessId()
    }
}

#[repr(C)]
struct UnknownVtable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

unsafe fn reference(ptr: *mut c_void) {
    if !ptr.is_null() {
        let vtable = *(ptr as *mut *const UnknownVtable);
        ((*vtable).add_ref)(ptr);
    }
}

unsafe fn unreference(ptr: *mut c_void) {
    if !ptr.is_null() {
        let vtable = *(ptr as *mut *const UnknownVtable);
        ((*vtable).release)(ptr);
    }
}

struct DragOperation {
    id: Guid,
    application: *mut c_void,
    states: u32,
    point: Point,
}

impl Drop for DragOperation {
    fn drop(&mut self) { unsafe { unreference(self.application); } }
}

#[repr(C)]
struct DragTrackerVtable {
    query_interface: unsafe extern "system" fn(*mut DragTracker, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut DragTracker) -> u32,
    release: unsafe extern "system" fn(*mut DragTracker) -> u32,
    has_operation: unsafe extern "system" fn(*mut DragTracker, *const Guid, *mut i32) -> i32,
    begin_operation: unsafe extern "system" fn(*mut DragTracker, *const Guid, *mut c_void) -> i32,
    update_operation_states: unsafe extern "system" fn(*mut DragTracker, *const Guid, u32, u32) -> i32,
    get_operation_states: unsafe extern "system" fn(*mut DragTracker, *const Guid, *mut u32) -> i32,
    get_operation_data: unsafe extern "system" fn(*mut DragTracker, *const Guid, *mut *mut c_void) -> i32,
    create_operation: unsafe extern "system" fn(*mut DragTracker, *const Guid) -> i32,
    obliterate_operation: unsafe extern "system" fn(*mut DragTracker, *const Guid) -> i32,
    update_drop_point: unsafe extern "system" fn(*mut DragTracker, *const Guid, Point) -> i32,
    get_drop_point: unsafe extern "system" fn(*mut DragTracker, *const Guid, *mut Point) -> i32,
}

#[repr(C)]
struct DragTracker {
    vtable: *const DragTrackerVtable,
    refs: AtomicU32,
    operations: Mutex<Vec<DragOperation>>,
}

unsafe extern "system" fn tracker_query(this: *mut DragTracker, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_DRAG_VIEW_TRACKER { return E_NOINTERFACE; }
    tracker_add_ref(this);
    *out = this.cast();
    S_OK
}

unsafe extern "system" fn tracker_add_ref(this: *mut DragTracker) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn tracker_release(this: *mut DragTracker) -> u32 {
    let b = &*this;
    let remaining = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this));
    }
    remaining
}

unsafe extern "system" fn tracker_has(this: *mut DragTracker, id: *const Guid, out: *mut i32) -> i32 {
    if id.is_null() || out.is_null() { return E_POINTER; }
    *out = 0;
    let b = &*this;
    let Ok(operations) = b.operations.lock() else { return E_NOTIMPL; };
    *out = if operations.iter().any(|operation| operation.id == *id) { 1 } else { 0 };
    S_OK
}

unsafe fn insert_operation(this: *mut DragTracker, id: *const Guid, application: *mut c_void) -> i32 {
    if id.is_null() { return E_POINTER; }
    let b = &*this;
    let Ok(mut operations) = b.operations.lock() else { return E_NOTIMPL; };
    if operations.iter().any(|operation| operation.id == *id) { return S_OK; }
    reference(application);
    operations.push(DragOperation { id: *id, application, states: 0, point: Point { x: 0, y: 0 } });
    S_OK
}

unsafe extern "system" fn tracker_begin(this: *mut DragTracker, id: *const Guid, application: *mut c_void) -> i32 {
    insert_operation(this, id, application)
}

unsafe extern "system" fn tracker_create(this: *mut DragTracker, id: *const Guid) -> i32 {
    insert_operation(this, id, null_mut())
}

unsafe extern "system" fn tracker_states(this: *mut DragTracker, id: *const Guid, mask: u32, value: u32) -> i32 {
    if id.is_null() { return E_POINTER; }
    let b = &*this;
    let Ok(mut operations) = b.operations.lock() else { return E_NOTIMPL; };
    let Some(index) = operations.iter().position(|operation| operation.id == *id) else { return ERROR_NOT_FOUND; };
    let states = (operations[index].states & !mask) | (value & mask);
    if states & 3 == 3 { operations.remove(index); } else { operations[index].states = states; }
    S_OK
}

unsafe extern "system" fn tracker_get_states(this: *mut DragTracker, id: *const Guid, out: *mut u32) -> i32 {
    if id.is_null() || out.is_null() { return E_POINTER; }
    *out = 0;
    let b = &*this;
    let Ok(operations) = b.operations.lock() else { return E_NOTIMPL; };
    let Some(operation) = operations.iter().find(|operation| operation.id == *id) else { return ERROR_NOT_FOUND; };
    *out = operation.states;
    S_OK
}

unsafe extern "system" fn tracker_get_data(this: *mut DragTracker, id: *const Guid, out: *mut *mut c_void) -> i32 {
    if id.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let b = &*this;
    let Ok(operations) = b.operations.lock() else { return E_NOTIMPL; };
    let Some(operation) = operations.iter().find(|operation| operation.id == *id) else { return ERROR_NOT_FOUND; };
    reference(operation.application);
    *out = operation.application;
    S_OK
}

unsafe extern "system" fn tracker_obliterate(this: *mut DragTracker, id: *const Guid) -> i32 {
    if id.is_null() { return E_POINTER; }
    let b = &*this;
    let Ok(mut operations) = b.operations.lock() else { return E_NOTIMPL; };
    let Some(index) = operations.iter().position(|operation| operation.id == *id) else { return ERROR_NOT_FOUND; };
    operations.remove(index);
    S_OK
}

unsafe extern "system" fn tracker_set_point(this: *mut DragTracker, id: *const Guid, point: Point) -> i32 {
    if id.is_null() { return E_POINTER; }
    let b = &*this;
    let Ok(mut operations) = b.operations.lock() else { return E_NOTIMPL; };
    let Some(operation) = operations.iter_mut().find(|operation| operation.id == *id) else { return ERROR_NOT_FOUND; };
    operation.point = point;
    S_OK
}

unsafe extern "system" fn tracker_get_point(this: *mut DragTracker, id: *const Guid, out: *mut Point) -> i32 {
    if id.is_null() || out.is_null() { return E_POINTER; }
    *out = Point { x: 0, y: 0 };
    let b = &*this;
    let Ok(operations) = b.operations.lock() else { return E_NOTIMPL; };
    let Some(operation) = operations.iter().find(|operation| operation.id == *id) else { return ERROR_NOT_FOUND; };
    *out = operation.point;
    S_OK
}

static DRAG_TRACKER_VTABLE: DragTrackerVtable = DragTrackerVtable {
    query_interface: tracker_query, add_ref: tracker_add_ref, release: tracker_release,
    has_operation: tracker_has, begin_operation: tracker_begin, update_operation_states: tracker_states,
    get_operation_states: tracker_get_states, get_operation_data: tracker_get_data,
    create_operation: tracker_create, obliterate_operation: tracker_obliterate,
    update_drop_point: tracker_set_point, get_drop_point: tracker_get_point,
};

#[repr(C)]
struct DropServiceVtable {
    query_interface: unsafe extern "system" fn(*mut DropService, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut DropService) -> u32,
    release: unsafe extern "system" fn(*mut DropService) -> u32,
    get_tracker: unsafe extern "system" fn(*mut DropService, *mut *mut c_void) -> i32,
}

#[repr(C)]
struct DropService {
    vtable: *const DropServiceVtable,
    refs: AtomicU32,
    tracker: *mut DragTracker,
}

unsafe extern "system" fn drop_query(this: *mut DropService, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_SHELL_DROP_TARGET { return E_NOINTERFACE; }
    drop_add_ref(this);
    *out = this.cast();
    S_OK
}

unsafe extern "system" fn drop_add_ref(this: *mut DropService) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn drop_release(this: *mut DropService) -> u32 {
    let b = &*this;
    let remaining = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        tracker_release(b.tracker);
        drop(Box::from_raw(this));
    }
    remaining
}

unsafe extern "system" fn drop_get_tracker(this: *mut DropService, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_POINTER; }
    let b = &*this;
    tracker_add_ref(b.tracker);
    *out = b.tracker.cast();
    S_OK
}

static DROP_SERVICE_VTABLE: DropServiceVtable = DropServiceVtable {
    query_interface: drop_query, add_ref: drop_add_ref, release: drop_release, get_tracker: drop_get_tracker,
};

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

fn reg_string(root: Hkey, key: &str, value: &str) -> Option<String> {
    let mut handle = null_mut();
    if unsafe { RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_READ, &mut handle) } != 0 { return None; }
    let mut kind = 0u32;
    let mut bytes = 0u32;
    let name = wide(value);
    let first = unsafe { RegQueryValueExW(handle, name.as_ptr(), null_mut(), &mut kind, null_mut(), &mut bytes) };
    if first != 0 || (kind != 1 && kind != 2) || bytes == 0 || bytes > 8192 {
        unsafe { RegCloseKey(handle); }
        return None;
    }
    let mut data = vec![0u8; bytes as usize];
    let result = unsafe { RegQueryValueExW(handle, name.as_ptr(), null_mut(), &mut kind, data.as_mut_ptr(), &mut bytes) };
    unsafe { RegCloseKey(handle); }
    if result != 0 || (kind != 1 && kind != 2) || bytes % 2 != 0 { return None; }
    let words: Vec<u16> = data[..bytes as usize].chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
    let end = words.iter().position(|&w| w == 0).unwrap_or(words.len());
    Some(String::from_utf16_lossy(&words[..end]))
}

fn os_build() -> Option<(u32, u32)> {
    let key = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    Some((reg_string(HKLM, key, "CurrentBuildNumber")?.parse().ok()?,
        reg_dword(HKLM, key, "UBR")?))
}

fn reg_dword(root: Hkey, key: &str, value: &str) -> Option<u32> {
    let mut handle = null_mut();
    if unsafe { RegOpenKeyExW(root, wide(key).as_ptr(), 0, KEY_READ, &mut handle) } != 0 { return None; }
    let mut kind = 0u32;
    let mut bytes = 4u32;
    let mut data = 0u32;
    let status = unsafe {
        RegQueryValueExW(handle, wide(value).as_ptr(), null_mut(), &mut kind, (&mut data as *mut u32).cast(), &mut bytes)
    };
    unsafe { RegCloseKey(handle); }
    if status == 0 && kind == 4 && bytes == 4 { Some(data) } else { None }
}

fn system_dir() -> Result<String, String> {
    let mut buffer = [0u16; 32768];
    let length = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    if length == 0 || length >= buffer.len() { return Err("GetSystemDirectoryW failed".into()); }
    Ok(String::from_utf16_lossy(&buffer[..length]))
}

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() { return Err("dialogs takes no arguments; the inventory is read only".into()); }
    println!("Windows build: {:?}", os_build());
    let dir = system_dir()?;
    for (name, host) in [
        ("Modern file picker", "PickerHost.exe"),
        ("Modern file picker modal", "windows.ui.storage.dll"),
        ("Open With", "OpenWith.exe"),
        ("Open With UI", "Windows.Internal.OpenWithHost.dll"),
        ("Account picker", "Windows.Internal.ShellCommon.AccountsControlExperience.dll"),
        ("Web sign-in", "Windows.Internal.ShellCommon.TokenBrokerModal.dll"),
        ("Contact picker", "ContactApis.dll"),
        ("Contact activation", "ContactActivation.dll"),
        ("Print", "PrintDialog.exe"),
        ("Print modal", "Windows.Internal.ShellCommon.PrintExperience.dll"),
        ("Device pairing", "DevicePairingWizard.exe"),
        ("Device flow", "DevicesFlowBroker.dll"),
        ("Privacy consent", "ConsentUX.dll"),
        ("Privacy consent service", "ConsentUxClient.dll"),
        ("Camera UI", "CameraCaptureUI.dll"),
        ("Capture picker", "Windows.Internal.CapturePicker.Desktop.dll"),
        ("Capture picker alternate", "Windows.Internal.CapturePicker.dll"),
        ("Graphics capture client", "GraphicsCapture.dll"),
        ("Share", "Windows.Internal.ShellCommon.ShareExperience.dll"),
        ("Share picker UI", "SharePickerUI.dll"),
        ("Near Share", "Microsoft-Windows-Internal-Shell-NearShareExperience.dll"),
        ("SmartScreen", "smartscreen.exe"),
        ("Cross-app drag", "DataExchangeHost.exe"),
    ] {
        println!("{name}: {}", if std::path::Path::new(&dir).join(host).is_file() { "host file present" } else { "host file absent" });
    }
    for (label, clsid) in [
        ("Picker local controller", "{C58CA859-80BC-48DF-8F06-FFA94A405BFF}"),
        ("Picker in-process controller", "{D41748F8-737C-4EDB-BB21-18D8B37C511E}"),
        ("Sihost broker", "{3480A401-BDE9-4407-BC02-798A866AC051}"),
    ] {
        let key = format!(r"CLSID\{clsid}");
        let server = reg_string(HKCR, &format!(r"{key}\LocalServer32"), "")
            .or_else(|| reg_string(HKCR, &format!(r"{key}\InProcServer32"), ""));
        println!("{label}: {}", server.as_deref().unwrap_or("not registered"));
    }
    for (label, iid) in [
        ("Shell drop target proxy", "{E0B21FDB-324B-4CA2-AF6E-1CB498BCAEFD}"),
        ("Drag tracker proxy", "{924CAE84-12C0-4F00-9ED6-9EC910300E96}"),
        ("Modal manager proxy", "{FAACF24C-7DE0-4EA3-9D2A-0DCC7475E219}"),
    ] {
        let proxy = reg_string(HKCR, &format!(r"Interface\{iid}\ProxyStubClsid32"), "");
        println!("{label}: {}", proxy.as_deref().unwrap_or("not registered"));
    }
    for (label, class) in [
        ("Modal experience manager", "Windows.Internal.Shell.ModalExperience.ModalExperienceManager"),
        ("Contact picker", "Windows.ApplicationModel.Contacts.ContactPicker"),
        ("Camera capture UI", "Windows.Media.Capture.CameraCaptureUI"),
        ("Screen capture picker", "Windows.Graphics.Capture.GraphicsCapturePicker"),
    ] {
        let key = format!(r"SOFTWARE\Microsoft\WindowsRuntime\ActivatableClassId\{class}");
        let dll = reg_string(HKLM, &key, "DllPath");
        println!("{label} runtime class: {}", dll.as_deref().unwrap_or("not registered"));
    }
    Ok(())
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegOpenKeyExW(root: Hkey, key: *const u16, options: u32, access: u32, out: *mut Hkey) -> u32;
    fn RegQueryValueExW(key: Hkey, value: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, size: *mut u32) -> u32;
    fn RegCloseKey(key: Hkey) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    fn GetCurrentProcessId() -> u32;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Hwnd;
    fn GetWindowThreadProcessId(hwnd: Hwnd, process_id: *mut u32) -> u32;
}
