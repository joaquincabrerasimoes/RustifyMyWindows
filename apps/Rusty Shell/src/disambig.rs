//! Link association chooser. The pending launch owns the actual launch and its result.
use super::{known_build, Guid, Hr, Ptr, E_FAIL, E_NOINTERFACE, E_NOTIMPL, E_POINTER, IID_AGILE, IID_UNKNOWN, S_OK};
use std::cell::RefCell;
use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::OnceLock;

const SID: Guid = Guid(0x121dd38c, 0x5d3d, 0x43fb, [0x8d, 0x0b, 0xcf, 0x7c, 0x2a, 0x4d, 0xd8, 0xdd]);
const IID_CHOOSER: Guid = Guid(0xf43411e1, 0xc021, 0x44f5, [0x93, 0x8a, 0x9d, 0x7d, 0x9e, 0xe1, 0x11, 0x72]);
const IID_PENDING2: Guid = Guid(0x14a3be07, 0x5bd4, 0x4667, [0xb8, 0x5d, 0xd9, 0x23, 0x58, 0xb0, 0x00, 0xfa]);
const IID_EXTENSION: Guid = Guid(0xdef041c5, 0xcd85, 0x4add, [0x95, 0x9b, 0xe8, 0x48, 0xf8, 0x00, 0xd0, 0x00]);
const IID_ASYNC_INFO: Guid = Guid(0x00000036, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const WS_CHILD: u32 = 0x4000_0000;
const WS_VISIBLE: u32 = 0x1000_0000;
const WS_OVERLAPPEDWINDOW: u32 = 0x00cf_0000;
const LBS_NOTIFY: u32 = 1;
const LB_ADDSTRING: u32 = 0x180;
const LB_GETCURSEL: u32 = 0x188;
const WM_COMMAND: u32 = 0x111;
const WM_CLOSE: u32 = 0x10;
const WM_DESTROY: u32 = 2;
const ID_LIST: usize = 100;
const ID_ONCE: usize = 101;
const ID_ALWAYS: usize = 102;
const ID_CANCEL: usize = 103;
const CANCELLED: Hr = 0x8007_04c7u32 as Hr;

#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct ChooserVt { base: UnknownVt, show: unsafe extern "system" fn(Ptr, Ptr) -> Hr }
#[repr(C)]
struct Pending2Vt {
    base: UnknownVt,
    inspectable: [usize; 3],
    providers: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    launch: unsafe extern "system" fn(Ptr, Ptr, *mut Ptr) -> Hr,
    storage_item: usize,
}
#[repr(C)]
struct VectorVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    get_at: unsafe extern "system" fn(Ptr, u32, *mut Ptr) -> Hr,
    size: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
}
#[repr(C)]
struct ExtensionVt {
    base: UnknownVt,
    inspectable: [usize; 3],
    aumid: usize,
    prog_id: usize,
    description: usize,
    application_name: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    icon: usize,
    family: usize,
    publisher: usize,
    full_name: usize,
    users: usize,
    display_name: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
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
struct AsyncBoolVt { before_result: [usize; 8], result: unsafe extern "system" fn(Ptr, *mut u8) -> Hr }
#[repr(C)]
struct Chooser { vt: *const ChooserVt, refs: AtomicU32 }
#[repr(C)]
struct WndClass {
    style: u32,
    wnd_proc: unsafe extern "system" fn(Ptr, u32, usize, isize) -> isize,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Ptr,
    icon: Ptr,
    cursor: Ptr,
    background: Ptr,
    menu_name: *const u16,
    class_name: *const u16,
}
#[repr(C)]
struct Msg { hwnd: Ptr, message: u32, wparam: usize, lparam: isize, time: u32, point: [i32; 2], private: u32 }

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoMarshalInterThreadInterfaceInStream(iid: *const Guid, object: Ptr, stream: *mut Ptr) -> Hr;
    fn CoGetInterfaceAndReleaseStream(stream: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr;
    fn CoInitializeEx(reserved: Ptr, model: u32) -> Hr;
    fn CoUninitialize();
    fn CoWaitForMultipleHandles(flags: u32, timeout: u32, count: u32, handles: *const Ptr, index: *mut u32) -> Hr;
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn WindowsGetStringRawBuffer(value: Ptr, length: *mut u32) -> *const u16;
    fn WindowsDeleteString(value: Ptr) -> Hr;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" { fn GetModuleHandleW(name: *const u16) -> Ptr; }
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn CreateEventW(attributes: Ptr, manual: i32, initial: i32, name: *const u16) -> Ptr;
    fn CloseHandle(handle: Ptr) -> i32;
    fn GetTickCount64() -> u64;
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32,
        width: i32, height: i32, parent: Ptr, menu: Ptr, instance: Ptr, param: Ptr) -> Ptr;
    fn ShowWindow(hwnd: Ptr, command: i32) -> i32;
    fn UpdateWindow(hwnd: Ptr) -> i32;
    fn DestroyWindow(hwnd: Ptr) -> i32;
    fn DefWindowProcW(hwnd: Ptr, msg: u32, w: usize, l: isize) -> isize;
    fn GetMessageW(msg: *mut Msg, hwnd: Ptr, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: Ptr, msg: u32, w: usize, l: isize) -> i32;
    fn SendMessageW(hwnd: Ptr, msg: u32, w: usize, l: isize) -> isize;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" { fn ShellExecuteW(hwnd: Ptr, verb: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> Ptr; }

struct Com(Ptr);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let vt = *(self.0 as *const *const UnknownVt);
                ((*vt).release)(self.0);
            }
        }
    }
}
impl Com {
    unsafe fn query(&self, iid: &Guid) -> Result<Self, Hr> {
        let vt = *(self.0 as *const *const UnknownVt);
        let mut out = null_mut();
        let hr = ((*vt).query)(self.0, iid, &mut out);
        if hr < 0 { Err(hr) } else if out.is_null() { Err(E_POINTER) } else { Ok(Self(out)) }
    }
}
fn wide(value: &str) -> Vec<u16> { value.encode_utf16().chain([0]).collect() }
unsafe fn wait_launch(operation: Ptr) -> Hr {
    if operation.is_null() { return E_POINTER; }
    let value = Com(operation);
    let info = match value.query(&IID_ASYNC_INFO) { Ok(info) => info, Err(hr) => return hr };
    let event = CreateEventW(null_mut(), 1, 0, std::ptr::null());
    if event.is_null() { return E_FAIL; }
    let deadline = GetTickCount64().saturating_add(30_000);
    let mut status = 0;
    loop {
        let vt = *(info.0 as *const *const AsyncInfoVt);
        let hr = ((*vt).status)(info.0, &mut status);
        if hr < 0 { CloseHandle(event); return hr; }
        if status != 0 { break; }
        if GetTickCount64() >= deadline { CloseHandle(event); return 0x8007_05b4u32 as Hr; }
        let mut index = 0;
        let _ = CoWaitForMultipleHandles(8, 20, 1, &event, &mut index);
    }
    CloseHandle(event);
    if status != 1 {
        let vt = *(info.0 as *const *const AsyncInfoVt);
        let mut error = E_FAIL;
        let _ = ((*vt).error)(info.0, &mut error);
        return if error < 0 { error } else { E_FAIL };
    }
    let vt = *(value.0 as *const *const AsyncBoolVt);
    let mut result = 0;
    let hr = ((*vt).result)(value.0, &mut result);
    if hr < 0 { hr } else if result == 0 { E_FAIL } else { S_OK }
}
unsafe fn string(value: Ptr) -> String {
    if value.is_null() { return String::new(); }
    let mut length = 0;
    let chars = WindowsGetStringRawBuffer(value, &mut length);
    let text = if chars.is_null() { String::new() } else {
        let b = &*std::ptr::slice_from_raw_parts(chars, length as usize);
        String::from_utf16_lossy(b)
    };
    let _ = WindowsDeleteString(value);
    text
}

type ChooserFn = fn(Ptr) -> Hr;
static CUSTOM: OnceLock<ChooserFn> = OnceLock::new();
pub fn set_chooser(chooser: ChooserFn) -> Result<(), ChooserFn> { CUSTOM.set(chooser) }

struct UiState { pending: Com, providers: Vec<Com>, list: Ptr, result: Hr }
thread_local! { static UI: RefCell<Option<UiState>> = const { RefCell::new(None) }; }
struct ListState { list: Ptr, choice: Option<usize> }
thread_local! { static LIST: RefCell<Option<ListState>> = const { RefCell::new(None) }; }

unsafe extern "system" fn list_proc(hwnd: Ptr, message: u32, w: usize, l: isize) -> isize {
    if message == WM_CLOSE { DestroyWindow(hwnd); return 0; }
    if message == WM_DESTROY { PostQuitMessage(0); return 0; }
    if message == WM_COMMAND {
        let id = w & 0xffff;
        if id == ID_CANCEL { DestroyWindow(hwnd); return 0; }
        if id == ID_ONCE {
            let choice = LIST.with(|cell| {
                cell.borrow().as_ref().and_then(|state| {
                    let index = SendMessageW(state.list, LB_GETCURSEL, 0, 0);
                    (index >= 0).then_some(index as usize)
                })
            });
            if let Some(choice) = choice {
                LIST.with(|cell| {
                    if let Some(state) = cell.borrow_mut().as_mut() { state.choice = Some(choice); }
                });
                DestroyWindow(hwnd);
            }
            return 0;
        }
    }
    DefWindowProcW(hwnd, message, w, l)
}

/// Present a list in an STA thread. The caller owns the labels and receives only an index.
pub(crate) unsafe fn pick_labels(names: &[String], title: &str, active: &AtomicUsize, hidden: &AtomicBool) -> Option<usize> {
    if names.is_empty() { return None; }
    let class = wide("RustyShareTargetList");
    let title = wide(title);
    let instance = GetModuleHandleW(std::ptr::null());
    let wc = WndClass { style: 0, wnd_proc: list_proc, cls_extra: 0, wnd_extra: 0, instance, icon: null_mut(),
        cursor: null_mut(), background: 6usize as Ptr, menu_name: std::ptr::null(), class_name: class.as_ptr() };
    let _ = RegisterClassW(&wc);
    let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW, 200, 160, 440, 350,
        null_mut(), null_mut(), instance, null_mut());
    if hwnd.is_null() { return None; }
    let list_class = wide("LISTBOX");
    let button_class = wide("BUTTON");
    let list = CreateWindowExW(0, list_class.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE | LBS_NOTIFY,
        16, 16, 390, 230, hwnd, ID_LIST as Ptr, instance, null_mut());
    if list.is_null() { DestroyWindow(hwnd); return None; }
    for name in names {
        let label = wide(name);
        SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize);
    }
    for (id, label, x) in [(ID_ONCE, "Share", 16), (ID_CANCEL, "Cancel", 148)] {
        let text = wide(label);
        CreateWindowExW(0, button_class.as_ptr(), text.as_ptr(), WS_CHILD | WS_VISIBLE, x, 260, 120, 30,
            hwnd, id as Ptr, instance, null_mut());
    }
    LIST.with(|cell| *cell.borrow_mut() = Some(ListState { list, choice: None }));
    active.store(hwnd as usize, Ordering::Release);
    if hidden.load(Ordering::Acquire) {
        active.store(0, Ordering::Release);
        LIST.with(|cell| { cell.borrow_mut().take(); });
        DestroyWindow(hwnd);
        return None;
    }
    ShowWindow(hwnd, 1);
    UpdateWindow(hwnd);
    let mut msg = Msg { hwnd: null_mut(), message: 0, wparam: 0, lparam: 0, time: 0, point: [0; 2], private: 0 };
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 { TranslateMessage(&msg); DispatchMessageW(&msg); }
    active.store(0, Ordering::Release);
    LIST.with(|cell| cell.borrow_mut().take().and_then(|state| state.choice))
}

pub(crate) unsafe fn hide_labels(active: &AtomicUsize) {
    let hwnd = active.load(Ordering::Acquire) as Ptr;
    if !hwnd.is_null() { PostMessageW(hwnd, WM_CLOSE, 0, 0); }
}

unsafe extern "system" fn wnd_proc(hwnd: Ptr, message: u32, w: usize, l: isize) -> isize {
    if message == WM_CLOSE { DestroyWindow(hwnd); return 0; }
    if message == WM_DESTROY { PostQuitMessage(0); return 0; }
    if message == WM_COMMAND {
        let id = w & 0xffff;
        if id == ID_CANCEL { DestroyWindow(hwnd); return 0; }
        if id == ID_ONCE || id == ID_ALWAYS {
            let selected = UI.with(|cell| {
                let state = cell.borrow();
                let Some(state) = state.as_ref() else { return None; };
                let selected = SendMessageW(state.list, LB_GETCURSEL, 0, 0);
                if selected < 0 { return None; }
                let provider = state.providers.get(selected as usize)?;
                let pending = state.pending.0;
                let target = provider.0;
                let pvt = *(pending as *const *const UnknownVt);
                let tvt = *(target as *const *const UnknownVt);
                ((*pvt).add)(pending);
                ((*tvt).add)(target);
                Some((Com(pending), Com(target)))
            });
            if let Some((pending, provider)) = selected {
                let vt = *(pending.0 as *const *const Pending2Vt);
                let mut operation = null_mut();
                let hr = ((*vt).launch)(pending.0, provider.0, &mut operation);
                if hr >= 0 && wait_launch(operation) >= 0 {
                    UI.with(|cell| {
                        if let Some(state) = cell.borrow_mut().as_mut() { state.result = S_OK; }
                    });
                    if id == ID_ALWAYS {
                        let uri = wide("ms-settings:defaultapps");
                        let _ = ShellExecuteW(hwnd, std::ptr::null(), uri.as_ptr(), std::ptr::null(), std::ptr::null(), 1);
                    }
                    DestroyWindow(hwnd);
                } else if hr < 0 { drop(Com(operation));
                }
            }
            return 0;
        }
    }
    DefWindowProcW(hwnd, message, w, l)
}

unsafe fn choose(pending: Com) -> Hr {
    let vt = *(pending.0 as *const *const Pending2Vt);
    let mut raw = null_mut();
    let hr = ((*vt).providers)(pending.0, &mut raw);
    if hr < 0 { return hr; }
    if raw.is_null() { return E_POINTER; }
    let vector = Com(raw);
    let vt = *(vector.0 as *const *const VectorVt);
    let mut count = 0;
    let hr = ((*vt).size)(vector.0, &mut count);
    if hr < 0 { return hr; }
    let mut providers = Vec::new();
    let mut names = Vec::new();
    for index in 0..count.min(256) {
        let mut raw = null_mut();
        if ((*vt).get_at)(vector.0, index, &mut raw) < 0 || raw.is_null() { continue; }
        let value = Com(raw);
        let Ok(extension) = value.query(&IID_EXTENSION) else { continue; };
        let ev = *(extension.0 as *const *const ExtensionVt);
        let mut name = null_mut();
        let mut hr = ((*ev).application_name)(extension.0, &mut name);
        if hr < 0 || name.is_null() { hr = ((*ev).display_name)(extension.0, &mut name); }
        let label = if hr < 0 { String::new() } else { string(name) };
        if label.is_empty() { continue; }
        names.push(label);
        providers.push(value);
    }
    if providers.is_empty() { return E_FAIL; }
    let class = wide("RustyLinkChooser");
    let title = wide("Choose an app for this link");
    let instance = GetModuleHandleW(std::ptr::null());
    let wc = WndClass { style: 0, wnd_proc, cls_extra: 0, wnd_extra: 0, instance, icon: null_mut(),
        cursor: null_mut(), background: 6usize as Ptr, menu_name: std::ptr::null(), class_name: class.as_ptr() };
    let _ = RegisterClassW(&wc);
    let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW, 200, 160, 440, 350,
        null_mut(), null_mut(), instance, null_mut());
    if hwnd.is_null() { return E_FAIL; }
    let list_class = wide("LISTBOX");
    let button_class = wide("BUTTON");
    let list = CreateWindowExW(0, list_class.as_ptr(), std::ptr::null(), WS_CHILD | WS_VISIBLE | LBS_NOTIFY,
        16, 16, 390, 230, hwnd, ID_LIST as Ptr, instance, null_mut());
    if list.is_null() { DestroyWindow(hwnd); return E_FAIL; }
    for name in names { let label = wide(&name); SendMessageW(list, LB_ADDSTRING, 0, label.as_ptr() as isize); }
    for (id, label, x) in [(ID_ONCE, "Just once", 16), (ID_ALWAYS, "Always...", 148), (ID_CANCEL, "Cancel", 280)] {
        let value = wide(label);
        CreateWindowExW(0, button_class.as_ptr(), value.as_ptr(), WS_CHILD | WS_VISIBLE, x, 260, 120, 30,
            hwnd, id as Ptr, instance, null_mut());
    }
    UI.with(|cell| *cell.borrow_mut() = Some(UiState { pending, providers, list, result: CANCELLED }));
    ShowWindow(hwnd, 1);
    UpdateWindow(hwnd);
    let mut msg = Msg { hwnd: null_mut(), message: 0, wparam: 0, lparam: 0, time: 0, point: [0; 2], private: 0 };
    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 { TranslateMessage(&msg); DispatchMessageW(&msg); }
    UI.with(|cell| cell.borrow_mut().take().map_or(E_FAIL, |state| state.result))
}

unsafe extern "system" fn query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_CHOOSER && *iid != IID_AGILE { return E_NOINTERFACE; }
    add(this); *out = this; S_OK
}
unsafe extern "system" fn add(this: Ptr) -> u32 {
    let b = &*(this as *const Chooser);
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(this: Ptr) -> u32 {
    let b = &*(this as *const Chooser);
    let old = b.refs.fetch_sub(1, Ordering::Release);
    if old == 1 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this as *mut Chooser)); }
    old - 1
}
unsafe extern "system" fn show(_this: Ptr, pending: Ptr) -> Hr {
    if pending.is_null() { return E_POINTER; }
    if let Some(callback) = CUSTOM.get() { return callback(pending); }
    let borrowed = Com(pending);
    let value = borrowed.query(&IID_PENDING2);
    std::mem::forget(borrowed);
    let value = match value { Ok(value) => value, Err(hr) => return hr };
    let mut stream = null_mut();
    let hr = CoMarshalInterThreadInterfaceInStream(&IID_PENDING2, value.0, &mut stream);
    if hr < 0 { return hr; }
    if stream.is_null() { return E_POINTER; }
    let stream = stream as usize;
    let worker = std::thread::Builder::new().name("rusty-link-chooser".into()).spawn(move || {
        unsafe {
            let init = CoInitializeEx(null_mut(), 2);
            if init < 0 {
                let vt = *(stream as *const *const UnknownVt);
                ((*vt).release)(stream as Ptr);
                return init;
            }
            let mut raw = null_mut();
            let hr = CoGetInterfaceAndReleaseStream(stream as Ptr, &IID_PENDING2, &mut raw);
            let result = if hr < 0 { hr } else if raw.is_null() { E_POINTER } else { choose(Com(raw)) };
            CoUninitialize();
            result
        }
    });
    match worker { Ok(worker) => {
        let handle = worker.as_raw_handle() as Ptr;
        let mut index = 0;
        let hr = CoWaitForMultipleHandles(8, u32::MAX, 1, &handle, &mut index);
        if hr < 0 { return hr; }
        worker.join().unwrap_or(E_FAIL)
    }, Err(_) => {
        let vt = *(stream as *const *const UnknownVt);
        ((*vt).release)(stream as Ptr);
        E_FAIL
    } }
}
static VT: ChooserVt = ChooserVt { base: UnknownVt { query, add, release }, show };

pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut Ptr) -> Option<Hr> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    if *(sid as *const Guid) != SID { return None; }
    *out = null_mut();
    if *(iid as *const Guid) != IID_CHOOSER && *(iid as *const Guid) != IID_UNKNOWN { return Some(E_NOINTERFACE); }
    if !known_build() { return Some(E_NOTIMPL); }
    let object = Box::new(Chooser { vt: &VT, refs: AtomicU32::new(1) });
    *out = Box::into_raw(object) as Ptr;
    Some(S_OK)
}

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() { return Err("usage: disambig (read-only inventory)".into()); }
    println!("link chooser ABI: {}", if known_build() { "build 26200 recognized" } else { "unknown build" });
    Ok(())
}
