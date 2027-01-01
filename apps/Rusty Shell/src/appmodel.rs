//! WindowManagement client calls used by the temporary frame host.
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

type Hr = i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);

const IID_STATICS: Guid = Guid(0xb880ce78, 0x2e50, 0x5a73, [0xbf, 0xaa, 0xa3, 0xf9, 0xa8, 0xb2, 0xf0, 0x42]);
const IID_CONTEXT: Guid = Guid(0xfc760dc3, 0x9c96, 0x583d, [0xac, 0x66, 0x31, 0x03, 0xa9, 0xe1, 0xc1, 0xc0]);
const IID_WINDOW_STATICS: Guid = Guid(0x5e75aba7, 0xc424, 0x4076, [0x9d, 0x47, 0x40, 0x9a, 0x1e, 0xda, 0x08, 0x7f]);
const IID_UNIVERSAL_MODEL: Guid = Guid(0x43c44496, 0x73a7, 0x4b25, [0xb8, 0x76, 0x1d, 0xf2, 0x70, 0x8e, 0x3e, 0x45]);
const IID_SIZING: Guid = Guid(0x93a0eed6, 0xefe7, 0x4b0d, [0x81, 0xd0, 0xaa, 0x5e, 0xe7, 0x71, 0x2f, 0xe2]);
const IID_TITLE_BROKER: Guid = Guid(0xde7191d5, 0xdd43, 0x43d3, [0xa4, 0x7b, 0xdb, 0x4d, 0x68, 0xf4, 0x24, 0x79]);
const IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IMARSHAL: Guid = Guid(3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_CALLER_PROCESS: Guid = Guid(0x68c6a1b9, 0xde39, 0x42c3, [0x8d, 0x28, 0xbf, 0x40, 0xa5, 0x12, 0x65, 0x41]);
const RPC_E_CALL_COMPLETE: Hr = 0x80010117u32 as Hr;
const E_POINTER: Hr = 0x80004003u32 as Hr;
const E_NOINTERFACE: Hr = 0x80004002u32 as Hr;
const E_ACCESSDENIED: Hr = 0x80070005u32 as Hr;
const E_INVALIDARG: Hr = 0x80070057u32 as Hr;
const E_FAIL: Hr = 0x80004005u32 as Hr;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Bounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct StaticsVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    close_requested_async: usize, // 6
    get_batch: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> Hr, // 7
    adjacent_left: unsafe extern "system" fn(*mut c_void, i32, u8) -> Hr, // 8
    adjacent_right: unsafe extern "system" fn(*mut c_void, i32, u8) -> Hr, // 9
    mode: [usize; 3], // 10..12
    set_bounds: unsafe extern "system" fn(*mut c_void, i32, *const Bounds) -> Hr, // 13
    consolidation: usize,
    full_screen: unsafe extern "system" fn(*mut c_void, i32, u8) -> Hr, // 15
    cloak: unsafe extern "system" fn(*mut c_void, i32, u8) -> Hr, // 16
    minimized: unsafe extern "system" fn(*mut c_void, i32, u8) -> Hr, // 17
    layout_to_display: [usize; 7], // 18..24
    resizing: unsafe extern "system" fn(*mut c_void, i32, u8) -> Hr, // 25
    supported_modes: [usize; 2], // 26..27
    visibility: unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> Hr, // 28
}

#[repr(C)]
struct BatchVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    get_value: usize,
    end: unsafe extern "system" fn(*mut c_void) -> Hr,
}

#[repr(C)]
struct ContextVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    before_host: [usize; 4], // slots 6..9
    get_host_id: unsafe extern "system" fn(*mut c_void, *mut u64) -> Hr, // slot 10
    run_as: usize, // slot 11
    start_execution: usize, // slot 12
    get_execution: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr, // slot 13
    start_visibility: unsafe extern "system" fn(*mut c_void, i32) -> Hr, // slot 14
    get_visibility: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr, // slot 15
    before_importance: [usize; 2], // slots 16..17
    set_importance: unsafe extern "system" fn(*mut c_void, u32) -> Hr, // slot 18
}
#[repr(C)]
struct WindowStaticsVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    before_get: [usize; 4], // 6..9
    get_from_id: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> Hr, // 10
}
#[repr(C)]
struct WindowVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    get_app_model: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr, // 6
}
#[repr(C)]
struct UniversalModelVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    before_mode: [usize; 2], // 6..7
    get_app_view_mode: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr, // 8
    get_presenter: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr, // 9
    before_bounds: usize, // 10
    get_bounds: unsafe extern "system" fn(*mut c_void, *mut Bounds) -> Hr, // 11
    before_full_screen: [usize; 4], // 12..15
    get_full_screen: unsafe extern "system" fn(*mut c_void, *mut u8) -> Hr, // 16
}

pub struct Presentation { pub app_view_mode: i32, pub presenter: i32, pub bounds: Bounds, pub full_screen: bool }

#[repr(C)]
#[derive(Clone, Copy)]
struct Size { width: i32, height: i32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }

#[repr(C)]
struct CallerProcessVt {
    base: UnknownVt,
    open_caller_process: unsafe extern "system" fn(*mut c_void, u32, *mut isize) -> Hr,
}

#[repr(C)]
struct SizingVt {
    base: UnknownVt,
    try_resize: unsafe extern "system" fn(*mut c_void, isize, Size, *mut i32) -> Hr,
    set_minimum: unsafe extern "system" fn(*mut c_void, isize, Size) -> Hr,
    set_launch_mode: unsafe extern "system" fn(*mut c_void, i32) -> Hr,
    get_launch_mode: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
    set_launch_size: unsafe extern "system" fn(*mut c_void, Size) -> Hr,
    get_launch_size: unsafe extern "system" fn(*mut c_void, *mut Size) -> Hr,
    try_position: unsafe extern "system" fn(*mut c_void, isize, Rect, u32, *mut u8) -> Hr,
}
#[derive(Clone, Copy)]
struct SizingSettings { launch_mode: i32, launch_size: Size }
static SIZING_SETTINGS: Mutex<Vec<(String, SizingSettings)>> = Mutex::new(Vec::new());
#[repr(C)]
struct SizingObject {
    vt: *const SizingVt,
    refs: AtomicU32,
    marshal: *mut c_void,
}
#[repr(C)]
struct TitleVt {
    base: UnknownVt,
    color: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
    drawn: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
    hit_test: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
    overlay: unsafe extern "system" fn(*mut c_void, isize) -> Hr,
    icon: unsafe extern "system" fn(*mut c_void, isize, *const u8, u32) -> Hr,
}
#[repr(C)]
struct TitleObject { vt: *const TitleVt, refs: AtomicU32, marshal: *mut c_void }

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoGetActivationFactory(name: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr;
    fn WindowsCreateString(text: *const u16, length: u32, out: *mut *mut c_void) -> Hr;
    fn WindowsDeleteString(value: *mut c_void) -> Hr;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoGetCallContext(iid: *const Guid, out: *mut *mut c_void) -> Hr;
    fn CoCreateFreeThreadedMarshaler(outer: *mut c_void, out: *mut *mut c_void) -> Hr;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn GetCurrentProcess() -> isize;
    fn GetProcessId(process: isize) -> u32;
    fn GetApplicationUserModelId(process: isize, length: *mut u32, buffer: *mut u16) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" { fn OpenProcessToken(process: isize, access: u32, token: *mut isize) -> i32; }
#[link(name = "user32", kind = "raw-dylib")]
extern "system" { fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32; }

pub struct Model(*mut c_void);
impl Drop for Model {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let vt = *(self.0 as *mut *const UnknownVt);
                ((*vt).release)(self.0);
            }
        }
    }
}

fn check(hr: Hr, operation: &str) -> Result<(), String> {
    if hr < 0 { Err(format!("{operation}: {hr:#010x}")) } else { Ok(()) }
}

impl Model {
    pub fn new() -> Result<Self, String> {
        let class: Vec<u16> = "Windows.Internal.ApplicationModel.WindowManagement.UniversalAppModelInProc"
            .encode_utf16().collect();
        let mut name = null_mut();
        check(unsafe { WindowsCreateString(class.as_ptr(), class.len() as u32, &mut name) }, "WindowsCreateString")?;
        let mut object = null_mut();
        let hr = unsafe { RoGetActivationFactory(name, &IID_STATICS, &mut object) };
        unsafe { WindowsDeleteString(name); }
        if hr < 0 && !object.is_null() {
            unsafe {
                let vt = *(object as *mut *const UnknownVt);
                ((*vt).release)(object);
            }
        }
        check(hr, "UniversalAppModelInProc factory")?;
        if object.is_null() { return Err("UniversalAppModelInProc returned null".into()); }
        Ok(Self(object))
    }

    pub fn bounds(&self, id: i32, rect: Bounds) -> Result<(), String> {
        if id == 0 || ![rect.x, rect.y, rect.width, rect.height].iter().all(|n| n.is_finite())
            || rect.width <= 0.0 || rect.height <= 0.0 {
            return Err("invalid WindowId or bounds".into());
        }
        unsafe {
            let vt = *(self.0 as *mut *const StaticsVt);
            let mut batch = null_mut();
            let batch_hr = ((*vt).get_batch)(self.0, id, 0, &mut batch);
            if batch_hr < 0 {
                if !batch.is_null() {
                    let unknown = *(batch as *mut *const UnknownVt);
                    ((*unknown).release)(batch);
                }
                return check(batch_hr, "GetBatch");
            }
            let result = check(((*vt).set_bounds)(self.0, id, &rect), "SetBounds");
            if !batch.is_null() {
                let bvt = *(batch as *mut *const BatchVt);
                let end = check(((*bvt).end)(batch), "IUniversalBatch::End");
                let unknown = *(batch as *mut *const UnknownVt);
                ((*unknown).release)(batch);
                result?;
                end
            } else { result }
        }
    }

    pub fn minimized(&self, id: i32, value: bool) -> Result<(), String> {
        let vt = unsafe { *(self.0 as *mut *const StaticsVt) };
        check(unsafe { ((*vt).minimized)(self.0, id, u8::from(value)) }, "SetIsMinimized")
    }

    pub fn resizing(&self, id: i32, value: bool) -> Result<(), String> {
        let vt = unsafe { *(self.0 as *mut *const StaticsVt) };
        check(unsafe { ((*vt).resizing)(self.0, id, u8::from(value)) }, "SetResizing")
    }

    pub fn visible(&self, id: i32, value: i32) -> Result<(), String> {
        let vt = unsafe { *(self.0 as *mut *const StaticsVt) };
        let mut operation = null_mut();
        let hr = unsafe { ((*vt).visibility)(self.0, id, value, &mut operation) };
        if !operation.is_null() {
            unsafe {
                let unknown = *(operation as *mut *const UnknownVt);
                ((*unknown).release)(operation);
            }
        }
        check(hr, "SetVisibilityAsync")
    }

    pub fn cloak(&self, id: i32, value: bool) -> Result<(), String> {
        if id == 0 { return Err("invalid WindowId".into()); }
        let vt = unsafe { *(self.0 as *mut *const StaticsVt) };
        check(unsafe { ((*vt).cloak)(self.0, id, u8::from(value)) }, "SetIsCloaked")
    }

    pub fn desktop_visibility(&self, id: i32, shown: bool, frame_visible: bool) -> Result<(), String> {
        if shown {
            self.cloak(id, false)?;
            self.visible(id, i32::from(frame_visible))
        } else {
            self.visible(id, 0)?;
            self.cloak(id, true)
        }
    }
}

pub fn importance(context: *mut c_void, word: u32) -> Result<(), String> {
    if context.is_null() { return Err("missing window context".into()); }
    let unknown = unsafe { *(context as *mut *const UnknownVt) };
    let mut typed = null_mut();
    let hr = unsafe { ((*unknown).query)(context, &IID_CONTEXT, &mut typed) };
    let held = Model(typed);
    check(hr, "IUwpWindowContext QueryInterface")?;
    if held.0.is_null() { return Err("IUwpWindowContext QueryInterface returned null".into()); }
    let vt = unsafe { *(held.0 as *mut *const ContextVt) };
    check(unsafe { ((*vt).set_importance)(held.0, word) }, "SetActivityImportance")
}

/// Tells the lifecycle manager that the window can be seen: it keeps the app running only while one can (1), and lets it be
/// suspended otherwise.
pub fn context_visible(context: *mut c_void, visible: bool) -> Result<(), String> {
    if context.is_null() { return Err("missing window context".into()); }
    let unknown = unsafe { *(context as *mut *const UnknownVt) };
    let mut typed = null_mut();
    let hr = unsafe { ((*unknown).query)(context, &IID_CONTEXT, &mut typed) };
    let held = Model(typed);
    check(hr, "IUwpWindowContext QueryInterface")?;
    let vt = unsafe { *(held.0 as *mut *const ContextVt) };
    check(unsafe { ((*vt).start_visibility)(held.0, i32::from(visible)) }, "StartVisibilityChange")
}

/// Execution state and visibility, as the lifecycle manager has them.
pub fn states(context: *mut c_void) -> Result<(i32, i32), String> {
    if context.is_null() { return Err("missing window context".into()); }
    let unknown = unsafe { *(context as *mut *const UnknownVt) };
    let mut typed = null_mut();
    let hr = unsafe { ((*unknown).query)(context, &IID_CONTEXT, &mut typed) };
    let held = Model(typed);
    check(hr, "IUwpWindowContext QueryInterface")?;
    let vt = unsafe { *(held.0 as *mut *const ContextVt) };
    let (mut execution, mut visibility) = (-1, -1);
    check(unsafe { ((*vt).get_execution)(held.0, &mut execution) }, "get_ExecutionState")?;
    check(unsafe { ((*vt).get_visibility)(held.0, &mut visibility) }, "get_Visibility")?;
    Ok((execution, visibility))
}

pub fn host_id(context: *mut c_void) -> Result<u64, String> {
    if context.is_null() { return Err("missing window context".into()); }
    let unknown = unsafe { *(context as *mut *const UnknownVt) };
    let mut typed = null_mut();
    let hr = unsafe { ((*unknown).query)(context, &IID_CONTEXT, &mut typed) };
    let held = Model(typed);
    check(hr, "IUwpWindowContext QueryInterface")?;
    if held.0.is_null() { return Err("IUwpWindowContext QueryInterface returned null".into()); }
    let vt = unsafe { *(held.0 as *mut *const ContextVt) };
    let mut id = 0u64;
    check(unsafe { ((*vt).get_host_id)(held.0, &mut id) }, "get_HostId")?;
    if id == 0 { return Err("window context has no HAM host ID".into()); }
    Ok(id)
}

pub fn presentation(id: i32) -> Result<Presentation, String> {
    if id == 0 { return Err("invalid WindowId".into()); }
    let class: Vec<u16> = "Windows.Internal.ApplicationModel.WindowManagement.WindowInProc".encode_utf16().collect();
    let mut name = null_mut();
    check(unsafe { WindowsCreateString(class.as_ptr(), class.len() as u32, &mut name) }, "WindowsCreateString")?;
    let mut raw = null_mut();
    let hr = unsafe { RoGetActivationFactory(name, &IID_WINDOW_STATICS, &mut raw) };
    unsafe { WindowsDeleteString(name); }
    let statics = Model(raw);
    check(hr, "WindowInProc factory")?;
    if statics.0.is_null() { return Err("WindowInProc factory returned null".into()); }
    let vt = unsafe { *(statics.0 as *mut *const WindowStaticsVt) };
    let mut raw = null_mut();
    let hr = unsafe { ((*vt).get_from_id)(statics.0, id, &mut raw) };
    let window = Model(raw);
    check(hr, "WindowInProc GetFromId")?;
    if window.0.is_null() { return Err("WindowInProc returned null".into()); }
    let vt = unsafe { *(window.0 as *mut *const WindowVt) };
    let mut raw = null_mut();
    let hr = unsafe { ((*vt).get_app_model)(window.0, &mut raw) };
    let base = Model(raw);
    check(hr, "IWindow get_AppModel")?;
    if base.0.is_null() { return Err("IWindow returned no app model".into()); }
    let vt = unsafe { *(base.0 as *mut *const UnknownVt) };
    let mut raw = null_mut();
    let hr = unsafe { ((*vt).query)(base.0, &IID_UNIVERSAL_MODEL, &mut raw) };
    let universal = Model(raw);
    check(hr, "IUniversalAppModel QueryInterface")?;
    if universal.0.is_null() { return Err("IUniversalAppModel returned null".into()); }
    let vt = unsafe { *(universal.0 as *mut *const UniversalModelVt) };
    let mut app_view_mode = 0;
    let mut presenter = 0;
    let mut bounds = Bounds { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
    let mut full_screen = 0;
    check(unsafe { ((*vt).get_app_view_mode)(universal.0, &mut app_view_mode) }, "get_AppViewMode")?;
    check(unsafe { ((*vt).get_presenter)(universal.0, &mut presenter) }, "get_AppliedPresenterMode")?;
    check(unsafe { ((*vt).get_bounds)(universal.0, &mut bounds) }, "get_Bounds")?;
    check(unsafe { ((*vt).get_full_screen)(universal.0, &mut full_screen) }, "get_FullScreenMode")?;
    Ok(Presentation { app_view_mode, presenter, bounds, full_screen: full_screen != 0 })
}

fn caller_pid() -> Result<u32, Hr> {
    let mut raw = null_mut();
    let hr = unsafe { CoGetCallContext(&IID_CALLER_PROCESS, &mut raw) };
    if hr == RPC_E_CALL_COMPLETE { return Ok(unsafe { GetCurrentProcessId() }); }
    let context = Model(raw);
    if hr < 0 { return Err(hr); }
    if context.0.is_null() { return Err(E_FAIL); }
    let vt = unsafe { *(context.0 as *mut *const CallerProcessVt) };
    let mut handle = 0isize;
    let hr = unsafe { ((*vt).open_caller_process)(context.0, 0x1000, &mut handle) };
    if hr < 0 { return Err(hr); }
    if handle == 0 { return Err(E_FAIL); }
    let pid = unsafe { GetProcessId(handle) };
    unsafe { CloseHandle(handle); }
    if pid == 0 { Err(E_FAIL) } else { Ok(pid) }
}

fn caller_app_id() -> Result<String, Hr> {
    let mut raw = null_mut();
    let hr = unsafe { CoGetCallContext(&IID_CALLER_PROCESS, &mut raw) };
    let context = Model(raw);
    let (process, close_process) = if hr == RPC_E_CALL_COMPLETE {
        (unsafe { GetCurrentProcess() }, false)
    } else {
        if hr < 0 { return Err(hr); }
        if context.0.is_null() { return Err(E_FAIL); }
        let vt = unsafe { *(context.0 as *mut *const CallerProcessVt) };
        let mut handle = 0isize;
        let hr = unsafe { ((*vt).open_caller_process)(context.0, 0x1000, &mut handle) };
        if hr < 0 { return Err(hr); }
        if handle == 0 { return Err(E_FAIL); }
        (handle, true)
    };
    let result = (|| {
        let mut length = 0u32;
        let status = unsafe { GetApplicationUserModelId(process, &mut length, null_mut()) };
        if status != 122 || length == 0 || length > 4096 { return Err(E_FAIL); }
        let mut buffer = vec![0u16; length as usize];
        let status = unsafe { GetApplicationUserModelId(process, &mut length, buffer.as_mut_ptr()) };
        if status != 0 || length == 0 || length as usize > buffer.len() { return Err(E_FAIL); }
        buffer.truncate(length as usize);
        if buffer.last() != Some(&0) { return Err(E_FAIL); }
        buffer.pop();
        String::from_utf16(&buffer).map_err(|_| E_FAIL)
    })();
    if close_process { unsafe { CloseHandle(process); } }
    result
}

fn check_window_caller(hwnd: isize) -> Result<(), Hr> {
    if hwnd == 0 { return Err(E_INVALIDARG); }
    let caller = caller_pid()?;
    let mut owner = 0;
    if unsafe { GetWindowThreadProcessId(hwnd, &mut owner) } == 0 { return Err(E_INVALIDARG); }
    if caller == owner { Ok(()) } else { Err(E_ACCESSDENIED) }
}

fn caller_has_capability(name: &str) -> Result<bool, Hr> {
    let mut raw = null_mut();
    let hr = unsafe { CoGetCallContext(&IID_CALLER_PROCESS, &mut raw) };
    let context = Model(raw);
    let (process, close_process) = if hr == RPC_E_CALL_COMPLETE {
        (unsafe { GetCurrentProcess() }, false)
    } else {
        if hr < 0 { return Err(hr); }
        if context.0.is_null() { return Err(E_FAIL); }
        let vt = unsafe { *(context.0 as *mut *const CallerProcessVt) };
        let mut handle = 0isize;
        let hr = unsafe { ((*vt).open_caller_process)(context.0, 0x1000, &mut handle) };
        if hr < 0 { return Err(hr); }
        if handle == 0 { return Err(E_FAIL); }
        (handle, true)
    };
    let mut token = 0isize;
    let opened = unsafe { OpenProcessToken(process, 8, &mut token) };
    if close_process { unsafe { CloseHandle(process); } }
    if opened == 0 || token == 0 { return Err(E_ACCESSDENIED); }
    let result = (|| {
        let module_name: Vec<u16> = "ntdll.dll".encode_utf16().chain(Some(0)).collect();
        let module = unsafe { GetModuleHandleW(module_name.as_ptr()) };
        if module == 0 { return Err(E_FAIL); }
        let address = unsafe { GetProcAddress(module, b"RtlCapabilityCheck\0".as_ptr()) };
        if address.is_null() { return Err(E_FAIL); }
        let call: unsafe extern "system" fn(isize, *const u16, *mut u8) -> i32 = unsafe { std::mem::transmute(address) };
        let capability: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut has = 0u8;
        let status = unsafe { call(token, capability.as_ptr(), &mut has) };
        if status < 0 { Err(status) } else { Ok(has != 0) }
    })();
    unsafe { CloseHandle(token); }
    result
}

unsafe extern "system" fn sizing_qi(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let id = &*iid;
    if *id == IID_IUNKNOWN || *id == IID_SIZING {
        sizing_add_ref(this);
        *out = this;
        0
    } else if *id == IID_IMARSHAL {
        let object = &*(this as *mut SizingObject);
        let vt = *(object.marshal as *mut *const UnknownVt);
        ((*vt).query)(object.marshal, iid, out)
    } else { E_NOINTERFACE }
}
unsafe extern "system" fn sizing_add_ref(this: *mut c_void) -> u32 {
    let object = &*(this as *mut SizingObject);
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn sizing_release(this: *mut c_void) -> u32 {
    let object = &*(this as *mut SizingObject);
    let remaining = object.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let vt = *(object.marshal as *mut *const UnknownVt);
        ((*vt).release)(object.marshal);
        drop(Box::from_raw(this as *mut SizingObject));
    }
    remaining
}
unsafe extern "system" fn sizing_resize(_: *mut c_void, hwnd: isize, size: Size, accepted: *mut i32) -> Hr {
    if accepted.is_null() { return E_POINTER; }
    *accepted = 0;
    if hwnd == 0 { return E_INVALIDARG; }
    *accepted = i32::from(crate::appviews::request_resize(hwnd, size.width, size.height));
    0
}
unsafe extern "system" fn sizing_minimum(_: *mut c_void, hwnd: isize, size: Size) -> Hr {
    if let Err(hr) = check_window_caller(hwnd) { return hr; }
    let size = if size.width == 0 && size.height == 0 { size } else {
        Size { width: size.width.clamp(192, 500), height: size.height.clamp(48, 500) }
    };
    if crate::appviews::request_minimum_size(hwnd, size.width, size.height) { 0 } else { E_INVALIDARG }
}
unsafe extern "system" fn sizing_set_mode(this: *mut c_void, mode: i32) -> Hr {
    if mode != 1 && mode != 2 { return 0; }
    let _ = this;
    let app = match caller_app_id() { Ok(app) => app, Err(hr) => return hr };
    match SIZING_SETTINGS.lock() {
        Ok(mut entries) => {
            if let Some((_, settings)) = entries.iter_mut().find(|(key, _)| key.as_str() == app.as_str()) {
                settings.launch_mode = mode;
            } else { entries.push((app, SizingSettings { launch_mode: mode, launch_size: Size { width: 0, height: 0 } })); }
            0
        }
        Err(_) => E_FAIL,
    }
}
unsafe extern "system" fn sizing_get_mode(this: *mut c_void, out: *mut i32) -> Hr {
    if out.is_null() { return E_POINTER; }
    let _ = this;
    let app = match caller_app_id() { Ok(app) => app, Err(hr) => return hr };
    match SIZING_SETTINGS.lock() {
        Ok(entries) => { *out = entries.iter().find(|(key, _)| key.as_str() == app.as_str()).map_or(0, |(_, value)| value.launch_mode); 0 }
        Err(_) => E_FAIL,
    }
}
unsafe extern "system" fn sizing_set_size(this: *mut c_void, size: Size) -> Hr {
    if size.width < 0 || size.height < 0 { return E_INVALIDARG; }
    let _ = this;
    let app = match caller_app_id() { Ok(app) => app, Err(hr) => return hr };
    match SIZING_SETTINGS.lock() {
        Ok(mut entries) => {
            if let Some((_, settings)) = entries.iter_mut().find(|(key, _)| key.as_str() == app.as_str()) {
                settings.launch_size = size;
            } else { entries.push((app, SizingSettings { launch_mode: 0, launch_size: size })); }
            0
        }
        Err(_) => E_FAIL,
    }
}
unsafe extern "system" fn sizing_get_size(this: *mut c_void, out: *mut Size) -> Hr {
    if out.is_null() { return E_POINTER; }
    let _ = this;
    let app = match caller_app_id() { Ok(app) => app, Err(hr) => return hr };
    match SIZING_SETTINGS.lock() {
        Ok(entries) => {
            *out = entries.iter().find(|(key, _)| key.as_str() == app.as_str())
                .map_or(Size { width: 0, height: 0 }, |(_, value)| value.launch_size);
            0
        }
        Err(_) => E_FAIL,
    }
}
unsafe extern "system" fn sizing_position(_: *mut c_void, hwnd: isize, rect: Rect, flags: u32, accepted: *mut u8) -> Hr {
    if accepted.is_null() { return E_POINTER; }
    *accepted = 0;
    if hwnd == 0 { return E_INVALIDARG; }
    match caller_has_capability("confirmAppClose") {
        Ok(true) => {}
        Ok(false) => return E_ACCESSDENIED,
        Err(hr) => return hr,
    }
    if flags != 0 { return E_INVALIDARG; }
    *accepted = u8::from(crate::appviews::request_position(hwnd, (rect.left, rect.top, rect.right, rect.bottom)));
    0
}
static SIZING_VT: SizingVt = SizingVt {
    base: UnknownVt { query: sizing_qi, add_ref: sizing_add_ref, release: sizing_release },
    try_resize: sizing_resize, set_minimum: sizing_minimum,
    set_launch_mode: sizing_set_mode, get_launch_mode: sizing_get_mode,
    set_launch_size: sizing_set_size, get_launch_size: sizing_get_size, try_position: sizing_position,
};

unsafe extern "system" fn title_qi(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid == IID_IUNKNOWN || *iid == IID_TITLE_BROKER {
        title_add_ref(this);
        *out = this;
        0
    } else if *iid == IID_IMARSHAL {
        let object = &*(this as *mut TitleObject);
        let vt = *(object.marshal as *mut *const UnknownVt);
        ((*vt).query)(object.marshal, iid, out)
    } else { E_NOINTERFACE }
}
unsafe extern "system" fn title_add_ref(this: *mut c_void) -> u32 {
    let object = &*(this as *mut TitleObject);
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn title_release(this: *mut c_void) -> u32 {
    let object = &*(this as *mut TitleObject);
    let remaining = object.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let vt = *(object.marshal as *mut *const UnknownVt);
        ((*vt).release)(object.marshal);
        drop(Box::from_raw(this as *mut TitleObject));
    }
    remaining
}
unsafe extern "system" fn title_color(_: *mut c_void, hwnd: isize) -> Hr { title_notice(hwnd, crate::appviews::TitleNotice::Color) }
unsafe extern "system" fn title_drawn(_: *mut c_void, hwnd: isize) -> Hr { title_notice(hwnd, crate::appviews::TitleNotice::Drawn) }
unsafe extern "system" fn title_hit_test(_: *mut c_void, hwnd: isize) -> Hr { title_notice(hwnd, crate::appviews::TitleNotice::HitTest) }
unsafe extern "system" fn title_overlay(_: *mut c_void, hwnd: isize) -> Hr { title_notice(hwnd, crate::appviews::TitleNotice::Overlay) }
unsafe extern "system" fn title_icon(_: *mut c_void, hwnd: isize, data: *const u8, size: u32) -> Hr {
    if size > 4 * 1024 * 1024 || (size != 0 && data.is_null()) { return E_INVALIDARG; }
    if let Err(hr) = check_window_caller(hwnd) { return hr; }
    let bytes = if size == 0 { Vec::new() } else { std::slice::from_raw_parts(data, size as usize).to_vec() };
    if crate::appviews::request_title_notice(hwnd, crate::appviews::TitleNotice::Icon(bytes)) { 0 } else { E_FAIL }
}
fn title_notice(hwnd: isize, notice: crate::appviews::TitleNotice) -> Hr {
    if let Err(hr) = check_window_caller(hwnd) { return hr; }
    if crate::appviews::request_title_notice(hwnd, notice) { 0 } else { E_FAIL }
}
static TITLE_VT: TitleVt = TitleVt { base: UnknownVt { query: title_qi, add_ref: title_add_ref, release: title_release },
    color: title_color, drawn: title_drawn, hit_test: title_hit_test, overlay: title_overlay, icon: title_icon };

// Full screen is deliberately absent: twinapi.appcore uses its model fallback.
pub fn answer_broker(id: &[u8; 16], iid: &[u8; 16], out: *mut *mut c_void) -> Option<i32> {
    const SIZING: [u8; 16] = [0xd6, 0xee, 0xa0, 0x93, 0xe7, 0xef, 0x0d, 0x4b,
        0x81, 0xd0, 0xaa, 0x5e, 0xe7, 0x71, 0x2f, 0xe2];
    const TITLE: [u8; 16] = [0xd5, 0x91, 0x71, 0xde, 0x43, 0xdd, 0xd3, 0x43,
        0xa4, 0x7b, 0xdb, 0x4d, 0x68, 0xf4, 0x24, 0x79];
    if id != &SIZING && id != &TITLE { return None; }
    if out.is_null() { return Some(E_POINTER); }
    unsafe { *out = null_mut(); }
    if id != iid { return Some(E_NOINTERFACE); }
    if id == &TITLE {
        let mut object = Box::new(TitleObject { vt: &TITLE_VT, refs: AtomicU32::new(1), marshal: null_mut() });
        let pointer = &mut *object as *mut TitleObject as *mut c_void;
        let hr = unsafe { CoCreateFreeThreadedMarshaler(pointer, &mut object.marshal) };
        if hr < 0 { return Some(hr); }
        unsafe { *out = Box::into_raw(object) as *mut c_void; }
        return Some(0);
    }
    let mut object = Box::new(SizingObject { vt: &SIZING_VT, refs: AtomicU32::new(1), marshal: null_mut() });
    let pointer = &mut *object as *mut SizingObject as *mut c_void;
    let hr = unsafe { CoCreateFreeThreadedMarshaler(pointer, &mut object.marshal) };
    if hr < 0 { return Some(hr); }
    unsafe { *out = Box::into_raw(object) as *mut c_void; }
    Some(0)
}
