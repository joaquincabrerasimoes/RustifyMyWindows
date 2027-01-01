//! Text-input service faces for the shell trial.

use std::ffi::c_void;
use std::collections::VecDeque;
use std::collections::HashMap;
use std::cell::RefCell;
use std::ptr::null_mut;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

type Hwnd = isize;
const S_OK: i32 = 0;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_NOTIMPL: i32 = 0x8000_4001u32 as i32;
const WM_APP_CLIPBOARD: u32 = 0x8000 + 81;
const WM_APP_IME_MODE: u32 = 0x8000 + 82;
const WM_APP_INPUT_READY: u32 = 0x8000 + 83;
const WM_APP_INPUT_EVENT: u32 = 0x8000 + 84;
const WM_APP_IME_MENU: u32 = 0x8000 + 85;
const WM_APP_IME_DISMISS: u32 = 0x8000 + 86;
const WM_TIMER: u32 = 0x0113;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_INSPECTABLE: Guid = Guid(0xaf86e2e0, 0xb12d, 0x4c6a, [0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90]);
const SID_INPUT_HOST: Guid = Guid(0xe42fa914, 0x60b0, 0x4745, [0x87, 0xeb, 0xeb, 0x5b, 0xba, 0x7a, 0x0e, 0x56]);
const IID_INPUT_HOST: Guid = Guid(0x260b6f30, 0xf9bc, 0x452d, [0xbe, 0x7e, 0xd8, 0xbd, 0xc0, 0xea, 0x3a, 0x0a]);
const IID_CLIPBOARD_LAUNCHER: Guid = Guid(0xc9969d8d, 0xc814, 0x50fd, [0x9f, 0x55, 0x84, 0xa5, 0x4e, 0x94, 0x53, 0xfc]);
const SID_SYSTEM_UI: Guid = Guid(0xc91fa253, 0xe03a, 0x45c3, [0x81, 0x23, 0x15, 0xe3, 0x48, 0xa6, 0x2f, 0x8d]);
const SID_INPUT_PANE: Guid = Guid(0x958e2b85, 0xb035, 0x4590, [0x9b, 0xc5, 0xef, 0x01, 0x77, 0x9b, 0x45, 0xdc]);
const IID_INPUT_PANE: Guid = Guid(0x87482e5d, 0x0157, 0x459a, [0xbd, 0x7c, 0xcb, 0x18, 0x08, 0x5b, 0xe8, 0x0f]);
const SID_APP_FRAME: Guid = Guid(0xc2fba8b8, 0x334c, 0x4141, [0xaa, 0x15, 0xee, 0x79, 0xc1, 0xf1, 0xc6, 0xdd]);
const IID_APP_FRAME: Guid = Guid(0xfb45dabf, 0x22c2, 0x43b2, [0xb8, 0x87, 0xaf, 0x34, 0xb3, 0xa8, 0x57, 0xf1]);
const IID_KEYBOARD_STATICS: Guid = Guid(0x4781e102, 0x173f, 0x40ee, [0xb9, 0x85, 0x68, 0x5f, 0x98, 0xa8, 0x66, 0xaa]);
const IID_APP_EXTENSION_STATICS: Guid = Guid(0x150a3c23, 0xa709, 0x5fa0, [0x96, 0xe2, 0x40, 0x62, 0x06, 0x54, 0xae, 0x81]);
const IID_APP_EXTENSION2: Guid = Guid(0x2e45d0bf, 0x729e, 0x5b44, [0x91, 0xd6, 0x5d, 0x9e, 0x53, 0x5b, 0xc5, 0x7d]);
const IID_CLIENT_REGISTERED_HANDLER: Guid = Guid(0x8dd6fddd, 0xa5b3, 0x56be, [0xb2, 0x4a, 0xdf, 0xb2, 0xa4, 0xb0, 0x84, 0x18]);
const IID_HIDE_HANDLER: Guid = Guid(0x2090217a, 0x664a, 0x5b17, [0x85, 0xe1, 0x24, 0x50, 0xe9, 0xc4, 0x04, 0x3a]);
const IID_RESIZE_HANDLER: Guid = Guid(0x60dcca79, 0x16d8, 0x5938, [0xb4, 0x9a, 0x5b, 0x43, 0x91, 0xf4, 0x25, 0x0d]);
const IID_EXPERIENCE_FACTORY: Guid = Guid(0x2e8fcb18, 0xa0ee, 0x41ad, [0x8e, 0xf8, 0x77, 0xfb, 0x3a, 0x37, 0x0c, 0xa5]);
const IID_IME_STATUS: Guid = Guid(0x08f4f43b, 0x7be0, 0x4a08, [0xb5, 0xdf, 0x24, 0x04, 0x4d, 0x7e, 0x8b, 0x72]);
const SID_IME_MENU: Guid = Guid(0x24e3dedc, 0x5e43, 0x4441, [0x86, 0xa9, 0x8e, 0x00, 0x8a, 0x4f, 0xc7, 0xd1]);
const IID_IME_MENU: Guid = Guid(0x36635843, 0x443e, 0x485a, [0x93, 0x7d, 0xa7, 0x4e, 0x1b, 0x83, 0x08, 0x9f]);
const CLSID_TF_LANGBAR_MGR: Guid = Guid(0xebb08c45, 0x6c4a, 0x4fdc, [0xae, 0x53, 0x4e, 0xb8, 0xc4, 0xc7, 0xdb, 0x8e]);
const IID_TF_LANGBAR_MGR: Guid = Guid(0x87955690, 0xe627, 0x11d2, [0x8d, 0xdb, 0x00, 0x10, 0x5a, 0x27, 0x99, 0xb5]);
const IID_TF_LANGBAR_BUTTON: Guid = Guid(0x28c7f1d0, 0xde25, 0x11d2, [0xaf, 0xdd, 0x00, 0x10, 0x5a, 0x27, 0x99, 0xb5]);
const IID_TF_MENU: Guid = Guid(0x6f8a98e4, 0xaaa0, 0x4f15, [0x8c, 0x5b, 0x07, 0xe0, 0xdf, 0x0a, 0x3d, 0xd8]);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Rect { left: i32, top: i32, right: i32, bottom: i32 }
#[derive(Clone, Copy)]
struct Occlusion { hwnd: Hwnd, rect: Rect, mode: u32 }
static OCCLUSION: Mutex<Option<Occlusion>> = Mutex::new(None);
static TARGET: AtomicIsize = AtomicIsize::new(0);
static CLIP_TARGET: AtomicIsize = AtomicIsize::new(0);
static IME_MODE: AtomicU32 = AtomicU32::new(0);
static IME_BADGE: AtomicIsize = AtomicIsize::new(0);
static APP_PID: AtomicU32 = AtomicU32::new(0);
static CLIENTS: OnceLock<Mutex<HashMap<u32, u32>>> = OnceLock::new();
fn clients() -> &'static Mutex<HashMap<u32, u32>> { CLIENTS.get_or_init(|| Mutex::new(HashMap::new())) }
#[derive(Clone, Copy)]
struct ViewEvent { view: u32, resize: Option<(f32, f32, bool, bool)> }
static EVENT_QUEUE: OnceLock<Mutex<VecDeque<ViewEvent>>> = OnceLock::new();
fn event_queue() -> &'static Mutex<VecDeque<ViewEvent>> { EVENT_QUEUE.get_or_init(|| Mutex::new(VecDeque::new())) }
pub type InputActivator = fn(&str, &str, u32) -> Result<u32, String>;
pub type InputResumer = fn(u32) -> Result<(), String>;
pub type ViewEventSink = fn(u32, Option<(f32, f32, bool, bool)>) -> Result<(), String>;
static ACTIVATOR: Mutex<Option<InputActivator>> = Mutex::new(None);
static RESUMER: Mutex<Option<InputResumer>> = Mutex::new(None);
static VIEW_SINK: Mutex<Option<ViewEventSink>> = Mutex::new(None);
static EXPERIENCE_ID: OnceLock<String> = OnceLock::new();
struct LaunchState {
    pending: Option<u32>, active: Option<u32>, failures: u32, retry_at: Option<Instant>, launched_at: Option<Instant>,
}
static LAUNCH: OnceLock<Mutex<LaunchState>> = OnceLock::new();
fn launch_state() -> &'static Mutex<LaunchState> {
    LAUNCH.get_or_init(|| Mutex::new(LaunchState {
        pending: None, active: None, failures: 0, retry_at: None, launched_at: None,
    }))
}
fn record_crash(pid: u32) {
    APP_PID.store(0, Ordering::Release);
    clients().lock().unwrap_or_else(|e| e.into_inner()).remove(&pid);
    let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
    if state.pending.is_none() { state.pending = state.active; }
    if state.launched_at.is_some_and(|start| start.elapsed() >= Duration::from_secs(60)) { state.failures = 0; }
    state.failures = state.failures.saturating_add(1);
    state.retry_at = Some(Instant::now() + Duration::from_secs(1u64 << state.failures.min(5)));
    state.launched_at = None;
}

pub fn install_activator(activate: InputActivator, experience_id: String) -> Result<(), String> {
    if experience_id.is_empty() { return Err("input experience ID is empty".into()); }
    EXPERIENCE_ID.set(experience_id).map_err(|_| "input activator was already installed".to_string())?;
    *ACTIVATOR.lock().unwrap_or_else(|e| e.into_inner()) = Some(activate);
    Ok(())
}
pub fn install_resumer(resume: InputResumer) { *RESUMER.lock().unwrap_or_else(|e| e.into_inner()) = Some(resume); }
pub fn install_view_event_sink(sink: ViewEventSink) { *VIEW_SINK.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink); }

#[repr(C)]
struct Point { x: i32, y: i32 }
#[repr(C)]
struct GuiThreadInfo {
    size: u32,
    flags: u32,
    active: Hwnd,
    focus: Hwnd,
    capture: Hwnd,
    menu_owner: Hwnd,
    move_size: Hwnd,
    caret: Hwnd,
    caret_rect: Rect,
}

#[repr(C)]
struct UnknownVtable {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct SystemUiVtable {
    base: UnknownVtable,
    showing: unsafe extern "system" fn(*mut c_void, *const Rect, u32) -> i32,
    hiding: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}
#[repr(C)]
struct InputPaneVtable {
    base: UnknownVtable,
    unused: usize,
    showing: unsafe extern "system" fn(*mut c_void, Hwnd, *const Rect, u32) -> i32,
    hiding: unsafe extern "system" fn(*mut c_void, Hwnd, u32) -> i32,
}
#[repr(C)]
struct KeyboardStaticsVtable {
    base: [usize; 6],
    get_instance: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct KeyboardVtable {
    base: [usize; 72],
    shell_requested_show: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> i32,
}
#[repr(C)]
struct KeyboardEventsVtable {
    base: [usize; 8],
    add_registered: unsafe extern "system" fn(*mut c_void, *mut KeyboardEvent, *mut i64) -> i32,
    remove_registered: unsafe extern "system" fn(*mut c_void, i64) -> i32,
}
#[repr(C)]
struct KeyboardAppEventsVtable {
    base: [usize; 42],
    add_hide: unsafe extern "system" fn(*mut c_void, *mut AppEventHandler, *mut i64) -> i32,
    remove_hide: unsafe extern "system" fn(*mut c_void, i64) -> i32,
    add_resize: unsafe extern "system" fn(*mut c_void, *mut AppEventHandler, *mut i64) -> i32,
    remove_resize: unsafe extern "system" fn(*mut c_void, i64) -> i32,
}
#[repr(C)]
struct Size { width: f32, height: f32 }
#[repr(C)]
struct HideArgsVtable {
    base: [usize; 6],
    get_view_id: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_source: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}
#[repr(C)]
struct ResizeArgsVtable {
    base: [usize; 6],
    get_view_id: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_size: unsafe extern "system" fn(*mut c_void, *mut Size) -> i32,
    get_fixed: unsafe extern "system" fn(*mut c_void, *mut u8) -> i32,
    get_animation: unsafe extern "system" fn(*mut c_void, *mut u8) -> i32,
}
#[repr(C)]
struct AppEventVtable {
    query: unsafe extern "system" fn(*mut AppEventHandler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut AppEventHandler) -> u32,
    release: unsafe extern "system" fn(*mut AppEventHandler) -> u32,
    invoke: unsafe extern "system" fn(*mut AppEventHandler, *mut c_void, *mut c_void) -> i32,
}
#[repr(C)]
struct AppEventHandler { vt: *const AppEventVtable, refs: AtomicU32, kind: u32 }
unsafe extern "system" fn app_event_query(this: *mut AppEventHandler, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    let own = if (*this).kind == 1 { IID_HIDE_HANDLER } else { IID_RESIZE_HANDLER };
    if *iid != IID_UNKNOWN && *iid != own { return E_NOINTERFACE; }
    app_event_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn app_event_add_ref(this: *mut AppEventHandler) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn app_event_release(this: *mut AppEventHandler) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn app_event_invoke(this: *mut AppEventHandler, _: *mut c_void, args: *mut c_void) -> i32 {
    if args.is_null() { return E_POINTER; }
    let kind = (*this).kind;
    let mut view = 0;
    let resize = if kind == 1 {
        let vt = *(args as *mut *const HideArgsVtable);
        let hr = ((*vt).get_view_id)(args, &mut view);
        if hr < 0 { return hr; }
        None
    } else {
        let vt = *(args as *mut *const ResizeArgsVtable);
        let hr = ((*vt).get_view_id)(args, &mut view);
        if hr < 0 { return hr; }
        let mut size = Size { width: 0.0, height: 0.0 };
        let mut fixed = 0;
        let mut animation = 0;
        let hr = ((*vt).get_size)(args, &mut size);
        if hr < 0 { return hr; }
        let hr = ((*vt).get_fixed)(args, &mut fixed);
        if hr < 0 { return hr; }
        let hr = ((*vt).get_animation)(args, &mut animation);
        if hr < 0 { return hr; }
        Some((size.width, size.height, fixed != 0, animation != 0))
    };
    event_queue().lock().unwrap_or_else(|e| e.into_inner()).push_back(ViewEvent { view, resize });
    let target = TARGET.load(Ordering::Acquire);
    if target != 0 { let _ = PostMessageW(target, WM_APP_INPUT_EVENT, 0, 0); }
    S_OK
}
static APP_EVENT_VTABLE: AppEventVtable = AppEventVtable {
    query: app_event_query, add_ref: app_event_add_ref, release: app_event_release, invoke: app_event_invoke,
};
#[repr(C)]
struct ClientArgsVtable {
    base: [usize; 7],
    get_pid: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_mask: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}
#[repr(C)]
struct KeyboardEventVtable {
    query: unsafe extern "system" fn(*mut KeyboardEvent, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut KeyboardEvent) -> u32,
    release: unsafe extern "system" fn(*mut KeyboardEvent) -> u32,
    invoke: unsafe extern "system" fn(*mut KeyboardEvent, *mut c_void, *mut c_void) -> i32,
}
#[repr(C)]
struct KeyboardEvent { vt: *const KeyboardEventVtable, refs: AtomicU32 }
unsafe extern "system" fn keyboard_event_query(this: *mut KeyboardEvent, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_CLIENT_REGISTERED_HANDLER { return E_NOINTERFACE; }
    keyboard_event_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn keyboard_event_add_ref(this: *mut KeyboardEvent) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn keyboard_event_release(this: *mut KeyboardEvent) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn keyboard_event_invoke(_: *mut KeyboardEvent, _: *mut c_void, args: *mut c_void) -> i32 {
    if args.is_null() { return E_POINTER; }
    let vt = *(args as *mut *const ClientArgsVtable);
    let mut pid = 0;
    let mut mask = 0;
    let hr = ((*vt).get_pid)(args, &mut pid);
    if hr < 0 { return hr; }
    let hr = ((*vt).get_mask)(args, &mut mask);
    if hr < 0 { return hr; }
    let mut registered = clients().lock().unwrap_or_else(|e| e.into_inner());
    *registered.entry(pid).or_insert(0) |= mask;
    drop(registered);
    let target = TARGET.load(Ordering::Acquire);
    if target != 0 { let _ = PostMessageW(target, WM_APP_INPUT_READY, 0, 0); }
    S_OK
}
static KEYBOARD_EVENT_VTABLE: KeyboardEventVtable = KeyboardEventVtable {
    query: keyboard_event_query, add_ref: keyboard_event_add_ref, release: keyboard_event_release, invoke: keyboard_event_invoke,
};
pub struct KeyboardEvents {
    manager: *mut c_void,
    handler: *mut KeyboardEvent,
    token: i64,
    hide_handler: *mut AppEventHandler,
    hide_token: Option<i64>,
    resize_handler: *mut AppEventHandler,
    resize_token: Option<i64>,
}
impl Drop for KeyboardEvents {
    fn drop(&mut self) { unsafe {
        let vt = *(self.manager as *mut *const KeyboardAppEventsVtable);
        if let Some(token) = self.resize_token { let _ = ((*vt).remove_resize)(self.manager, token); }
        if let Some(token) = self.hide_token { let _ = ((*vt).remove_hide)(self.manager, token); }
        if !self.resize_handler.is_null() { app_event_release(self.resize_handler); }
        if !self.hide_handler.is_null() { app_event_release(self.hide_handler); }
        let vt = *(self.manager as *mut *const KeyboardEventsVtable);
        let _ = ((*vt).remove_registered)(self.manager, self.token);
        keyboard_event_release(self.handler);
        let vt = *(self.manager as *mut *const UnknownVtable);
        ((*vt).release)(self.manager);
        RoUninitialize();
    } }
}
pub fn start_keyboard_events() -> Result<KeyboardEvents, String> {
    if !super::input::verified_shell() { return Err("shell ownership or build 26200 required".into()); }
    unsafe {
        let hr = RoInitialize(0);
        if hr < 0 { return Err(format!("RoInitialize: {hr:#010x}")); }
        let name = wide("Windows.UI.Internal.Text.Core.CoreKeyboardManager");
        let mut class = null_mut();
        let hr = WindowsCreateString(name.as_ptr(), (name.len() - 1) as u32, &mut class);
        if hr < 0 { RoUninitialize(); return Err(format!("WindowsCreateString: {hr:#010x}")); }
        let mut factory = null_mut();
        let hr = RoGetActivationFactory(class, &IID_KEYBOARD_STATICS, &mut factory);
        WindowsDeleteString(class);
        if hr < 0 || factory.is_null() { RoUninitialize(); return Err(format!("CoreKeyboardManager factory: {hr:#010x}")); }
        let vt = *(factory as *mut *const KeyboardStaticsVtable);
        let mut manager = null_mut();
        let hr = ((*vt).get_instance)(factory, &mut manager);
        let vt = *(factory as *mut *const UnknownVtable);
        ((*vt).release)(factory);
        if hr < 0 || manager.is_null() { RoUninitialize(); return Err(format!("CoreKeyboardManager instance: {hr:#010x}")); }
        let handler = Box::into_raw(Box::new(KeyboardEvent { vt: &KEYBOARD_EVENT_VTABLE, refs: AtomicU32::new(1) }));
        let vt = *(manager as *mut *const KeyboardEventsVtable);
        let mut token = 0;
        let hr = ((*vt).add_registered)(manager, handler, &mut token);
        if hr < 0 {
            keyboard_event_release(handler);
            let vt = *(manager as *mut *const UnknownVtable);
            ((*vt).release)(manager);
            RoUninitialize();
            return Err(format!("CoreKeyboardClientRegistered: {hr:#010x}"));
        }
        let mut events = KeyboardEvents { manager, handler, token, hide_handler: null_mut(), hide_token: None,
            resize_handler: null_mut(), resize_token: None };
        events.hide_handler = Box::into_raw(Box::new(AppEventHandler {
            vt: &APP_EVENT_VTABLE, refs: AtomicU32::new(1), kind: 1,
        }));
        let vt = *(manager as *mut *const KeyboardAppEventsVtable);
        let mut hide_token = 0;
        let hr = ((*vt).add_hide)(manager, events.hide_handler, &mut hide_token);
        if hr < 0 { return Err(format!("InputAppRequestedHide: {hr:#010x}")); }
        events.hide_token = Some(hide_token);
        events.resize_handler = Box::into_raw(Box::new(AppEventHandler {
            vt: &APP_EVENT_VTABLE, refs: AtomicU32::new(1), kind: 2,
        }));
        let mut resize_token = 0;
        let hr = ((*vt).add_resize)(manager, events.resize_handler, &mut resize_token);
        if hr < 0 { return Err(format!("InputAppRequestedResize: {hr:#010x}")); }
        events.resize_token = Some(resize_token);
        Ok(events)
    }
}

#[repr(C)]
struct ComHead { vt: *const c_void, refs: AtomicU32 }
unsafe extern "system" fn com_add_ref(this: *mut ComHead) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn com_release(this: *mut ComHead) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe fn one_iid(iid: Guid, count: *mut u32, values: *mut *mut Guid) -> i32 {
    if count.is_null() || values.is_null() { return E_POINTER; }
    *count = 0;
    *values = null_mut();
    let p = CoTaskMemAlloc(std::mem::size_of::<Guid>()) as *mut Guid;
    if p.is_null() { return 0x8007_000eu32 as i32; }
    *p = iid;
    *count = 1;
    *values = p;
    S_OK
}
unsafe fn runtime_name(name: &str, output: *mut *mut c_void) -> i32 {
    if output.is_null() { return E_POINTER; }
    let value: Vec<u16> = name.encode_utf16().collect();
    WindowsCreateString(value.as_ptr(), value.len() as u32, output)
}
unsafe extern "system" fn trust(_: *mut ComHead, output: *mut i32) -> i32 {
    if output.is_null() { return E_POINTER; }
    *output = 0;
    S_OK
}
unsafe extern "system" fn factory_query(this: *mut ComHead, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_INSPECTABLE && *iid != IID_EXPERIENCE_FACTORY { return E_NOINTERFACE; }
    com_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn status_query(this: *mut ComHead, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_INSPECTABLE && *iid != IID_IME_STATUS { return E_NOINTERFACE; }
    com_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn factory_iids(_: *mut ComHead, count: *mut u32, values: *mut *mut Guid) -> i32 {
    one_iid(IID_EXPERIENCE_FACTORY, count, values)
}
unsafe extern "system" fn status_iids(_: *mut ComHead, count: *mut u32, values: *mut *mut Guid) -> i32 {
    one_iid(IID_IME_STATUS, count, values)
}
unsafe extern "system" fn factory_name(_: *mut ComHead, out: *mut *mut c_void) -> i32 {
    runtime_name("RustyShell.ExperienceFactory", out)
}
unsafe extern "system" fn status_name(_: *mut ComHead, out: *mut *mut c_void) -> i32 {
    runtime_name("Windows.Internal.ShellExperience.ImeStatusNotification", out)
}
unsafe extern "system" fn create_experience(_: *mut ComHead, name: *mut c_void, out: *mut *mut c_void) -> i32 {
    if out.is_null() { return E_POINTER; }
    *out = null_mut();
    if name.is_null() { return E_POINTER; }
    let mut length = 0;
    let chars = WindowsGetStringRawBuffer(name, &mut length);
    if chars.is_null() { return E_FAIL; }
    let value = std::slice::from_raw_parts(chars, length as usize);
    let requested: Vec<u16> = "Windows.Internal.ShellExperience.ImeStatusNotification".encode_utf16().collect();
    if value != requested { return E_NOINTERFACE; }
    *out = Box::into_raw(Box::new(ComHead { vt: (&STATUS_VTABLE as *const ImeStatusVtable).cast(), refs: AtomicU32::new(1) })).cast();
    S_OK
}
unsafe extern "system" fn set_mode(_: *mut ComHead, mode: u32) -> i32 {
    IME_MODE.store(mode, Ordering::Release);
    let target = TARGET.load(Ordering::Acquire);
    if target == 0 || PostMessageW(target, WM_APP_IME_MODE, 0, 0) == 0 { return E_FAIL; }
    S_OK
}
#[repr(C)]
struct ExperienceFactoryVtable {
    query: unsafe extern "system" fn(*mut ComHead, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ComHead) -> u32,
    release: unsafe extern "system" fn(*mut ComHead) -> u32,
    get_iids: unsafe extern "system" fn(*mut ComHead, *mut u32, *mut *mut Guid) -> i32,
    class_name: unsafe extern "system" fn(*mut ComHead, *mut *mut c_void) -> i32,
    trust: unsafe extern "system" fn(*mut ComHead, *mut i32) -> i32,
    create: unsafe extern "system" fn(*mut ComHead, *mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct ImeStatusVtable {
    query: unsafe extern "system" fn(*mut ComHead, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ComHead) -> u32,
    release: unsafe extern "system" fn(*mut ComHead) -> u32,
    get_iids: unsafe extern "system" fn(*mut ComHead, *mut u32, *mut *mut Guid) -> i32,
    class_name: unsafe extern "system" fn(*mut ComHead, *mut *mut c_void) -> i32,
    trust: unsafe extern "system" fn(*mut ComHead, *mut i32) -> i32,
    set_mode: unsafe extern "system" fn(*mut ComHead, u32) -> i32,
}
static EXPERIENCE_FACTORY_VTABLE: ExperienceFactoryVtable = ExperienceFactoryVtable {
    query: factory_query, add_ref: com_add_ref, release: com_release, get_iids: factory_iids,
    class_name: factory_name, trust, create: create_experience,
};
static STATUS_VTABLE: ImeStatusVtable = ImeStatusVtable {
    query: status_query, add_ref: com_add_ref, release: com_release, get_iids: status_iids,
    class_name: status_name, trust, set_mode,
};

#[repr(C)]
struct ImeMenuVtable {
    query: unsafe extern "system" fn(*mut ImeMenu, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ImeMenu) -> u32,
    release: unsafe extern "system" fn(*mut ImeMenu) -> u32,
    show: unsafe extern "system" fn(*mut ImeMenu) -> i32,
    dismiss: unsafe extern "system" fn(*mut ImeMenu) -> i32,
    set_callback: unsafe extern "system" fn(*mut ImeMenu, *mut c_void) -> i32,
}
#[repr(C)]
struct ImeMenu { vt: *const ImeMenuVtable, refs: AtomicU32, callback: Mutex<usize> }
unsafe extern "system" fn ime_menu_query(this: *mut ImeMenu, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_IME_MENU { return E_NOINTERFACE; }
    ime_menu_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn ime_menu_add_ref(this: *mut ImeMenu) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn ime_menu_release(this: *mut ImeMenu) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let old = *b.callback.lock().unwrap_or_else(|e| e.into_inner());
        if old != 0 { com_release_unknown(old as *mut c_void); }
        drop(Box::from_raw(this));
    }
    left
}
unsafe fn com_add_ref_unknown(object: *mut c_void) {
    let vt = *(object as *mut *const UnknownVtable);
    ((*vt).add_ref)(object);
}
unsafe fn com_release_unknown(object: *mut c_void) {
    let vt = *(object as *mut *const UnknownVtable);
    ((*vt).release)(object);
}
unsafe extern "system" fn ime_menu_show(this: *mut ImeMenu) -> i32 {
    let target = TARGET.load(Ordering::Acquire);
    if target == 0 { return E_FAIL; }
    ime_menu_add_ref(this);
    if PostMessageW(target, WM_APP_IME_MENU, 0, this as isize) == 0 { ime_menu_release(this); return E_FAIL; }
    S_OK
}
unsafe extern "system" fn ime_menu_dismiss(_: *mut ImeMenu) -> i32 {
    let target = TARGET.load(Ordering::Acquire);
    if target == 0 || PostMessageW(target, WM_APP_IME_DISMISS, 0, 0) == 0 { return E_FAIL; }
    S_OK
}
unsafe extern "system" fn ime_menu_set_callback(this: *mut ImeMenu, callback: *mut c_void) -> i32 {
    if !callback.is_null() { com_add_ref_unknown(callback); }
    let b = &*this;
    let mut stored = b.callback.lock().unwrap_or_else(|e| e.into_inner());
    let old = std::mem::replace(&mut *stored, callback as usize);
    drop(stored);
    if old != 0 { com_release_unknown(old as *mut c_void); }
    S_OK
}
static IME_MENU_VTABLE: ImeMenuVtable = ImeMenuVtable {
    query: ime_menu_query, add_ref: ime_menu_add_ref, release: ime_menu_release,
    show: ime_menu_show, dismiss: ime_menu_dismiss, set_callback: ime_menu_set_callback,
};
unsafe fn notify_ime_menu(menu: *mut ImeMenu, slot: usize) {
    let b = &*menu;
    let stored = b.callback.lock().unwrap_or_else(|e| e.into_inner());
    let callback = *stored as *mut c_void;
    if callback.is_null() { return; }
    com_add_ref_unknown(callback);
    drop(stored);
    let vt = *(callback as *mut *const usize);
    let call: unsafe extern "system" fn(*mut c_void) -> i32 = std::mem::transmute(*vt.add(slot));
    let _ = call(callback);
    com_release_unknown(callback);
}

#[repr(C)]
struct TfLangBarMgrVtable {
    base: [usize; 6],
    get_items_for_thread: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> i32,
}
#[repr(C)]
struct TfItemMgrVtable {
    base: [usize; 11],
    get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_items: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut TfItemInfo, *mut u32, *mut u32) -> i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct TfItemInfo { clsid: Guid, item: Guid, style: u32, sort: u32, description: [u16; 32] }
#[repr(C)]
struct TfButtonVtable {
    base: [usize; 8],
    init_menu: unsafe extern "system" fn(*mut c_void, *mut TfMenu) -> i32,
    on_menu_select: unsafe extern "system" fn(*mut c_void, u32) -> i32,
}
#[derive(Clone, Copy)]
struct MenuChoice { id: u32, original: u32, button: usize }
#[repr(C)]
struct TfMenuVtable {
    query: unsafe extern "system" fn(*mut TfMenu, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut TfMenu) -> u32,
    release: unsafe extern "system" fn(*mut TfMenu) -> u32,
    add_item: unsafe extern "system" fn(*mut TfMenu, u32, u32, isize, isize, *const u16, u32, *mut *mut TfMenu) -> i32,
}
#[repr(C)]
struct TfMenu { vt: *const TfMenuVtable, refs: AtomicU32, menu: isize, button: usize, choices: Rc<RefCell<Vec<MenuChoice>>> }
unsafe extern "system" fn tf_menu_query(this: *mut TfMenu, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_TF_MENU { return E_NOINTERFACE; }
    tf_menu_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn tf_menu_add_ref(this: *mut TfMenu) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn tf_menu_release(this: *mut TfMenu) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn tf_menu_add_item(this: *mut TfMenu, original: u32, flags: u32, _: isize, _: isize,
    caption: *const u16, length: u32, out: *mut *mut TfMenu) -> i32 {
    if !out.is_null() { *out = null_mut(); }
    if length > 1024 || (length != 0 && caption.is_null()) { return E_FAIL; }
    let b = &*this;
    let mut label = if caption.is_null() || length == 0 { Vec::new() }
        else { let text = &*std::ptr::slice_from_raw_parts(caption, length as usize); text.to_vec() };
    label.push(0);
    let mut choice = b.choices.borrow_mut();
    let id = choice.len() as u32 + 1;
    let submenu = if flags & 2 != 0 { CreatePopupMenu() } else { 0 };
    if flags & 2 != 0 && (submenu == 0 || out.is_null()) {
        if submenu != 0 { DestroyMenu(submenu); }
        return E_POINTER;
    }
    let mut win_flags = if flags & 4 != 0 { 0x800 } else if submenu != 0 { 0x10 } else { 0 };
    if flags & 1 != 0 || flags & 8 != 0 { win_flags |= 8; }
    if flags & 0x10 != 0 { win_flags |= 1; }
    let item = if submenu != 0 { submenu as usize } else { id as usize };
    if AppendMenuW(b.menu, win_flags, item, label.as_ptr()) == 0 {
        if submenu != 0 { DestroyMenu(submenu); }
        return E_FAIL;
    }
    if submenu != 0 {
        *out = Box::into_raw(Box::new(TfMenu { vt: &TF_MENU_VTABLE, refs: AtomicU32::new(1), menu: submenu,
            button: b.button, choices: Rc::clone(&b.choices) }));
    } else if flags & 4 == 0 { choice.push(MenuChoice { id, original, button: b.button }); }
    S_OK
}
static TF_MENU_VTABLE: TfMenuVtable = TfMenuVtable {
    query: tf_menu_query, add_ref: tf_menu_add_ref, release: tf_menu_release, add_item: tf_menu_add_item,
};

fn show_tsf_menu() -> Result<(), String> {
    unsafe {
        let root = CreatePopupMenu();
        if root == 0 { return Err("CreatePopupMenu failed".into()); }
        let result = (|| -> Result<(), String> {
            let mut langbar = null_mut();
            let hr = CoCreateInstance(&CLSID_TF_LANGBAR_MGR, null_mut(), 1, &IID_TF_LANGBAR_MGR, &mut langbar);
            if hr < 0 || langbar.is_null() { return Err(format!("TSF language bar: {hr:#010x}")); }
            let result = (|| -> Result<(), String> {
                let foreground = GetForegroundWindow();
                let thread = GetWindowThreadProcessId(foreground, null_mut());
                if thread == 0 { return Err("no focused input thread".into()); }
                let vt = *(langbar as *mut *const TfLangBarMgrVtable);
                let mut item_manager = null_mut();
                let mut actual_thread = 0;
                let hr = ((*vt).get_items_for_thread)(langbar, thread, &mut item_manager, &mut actual_thread);
                if hr < 0 || item_manager.is_null() { return Err(format!("TSF input items: {hr:#010x}")); }
                let result = (|| -> Result<(), String> {
                    let vt = *(item_manager as *mut *const TfItemMgrVtable);
                    let mut count = 0;
                    let hr = ((*vt).get_count)(item_manager, &mut count);
                    if hr < 0 { return Err(format!("TSF item count: {hr:#010x}")); }
                    count = count.min(64);
                    if count == 0 { return Err("focused thread has no TSF menu items".into()); }
                    let mut items = vec![null_mut(); count as usize];
                    let mut info: Vec<TfItemInfo> = vec![std::mem::zeroed(); count as usize];
                    let mut status = vec![0u32; count as usize];
                    let mut fetched = 0;
                    let hr = ((*vt).get_items)(item_manager, count, items.as_mut_ptr(), info.as_mut_ptr(),
                        status.as_mut_ptr(), &mut fetched);
                    if hr < 0 {
                        for item in items { if !item.is_null() { com_release_unknown(item); } }
                        return Err(format!("TSF GetItems: {hr:#010x}"));
                    }
                    let choices = Rc::new(RefCell::new(Vec::<MenuChoice>::new()));
                    let mut buttons = Vec::<*mut c_void>::new();
                    for index in 0..(fetched.min(count) as usize) {
                        let item = items[index];
                        if item.is_null() { continue; }
                        let item_vt = *(item as *mut *const UnknownVtable);
                        let mut button = null_mut();
                        let hr = ((*item_vt).query)(item, &IID_TF_LANGBAR_BUTTON, &mut button);
                        com_release_unknown(item);
                        if hr < 0 || button.is_null() { continue; }
                        let submenu = CreatePopupMenu();
                        if submenu == 0 { com_release_unknown(button); continue; }
                        let button_index = buttons.len();
                        let builder = Box::into_raw(Box::new(TfMenu { vt: &TF_MENU_VTABLE, refs: AtomicU32::new(1),
                            menu: submenu, button: button_index, choices: Rc::clone(&choices) }));
                        let button_vt = *(button as *mut *const TfButtonVtable);
                        let previous_choices = choices.borrow().len();
                        let hr = ((*button_vt).init_menu)(button, builder);
                        tf_menu_release(builder);
                        if hr < 0 || GetMenuItemCount(submenu) <= 0 {
                            choices.borrow_mut().truncate(previous_choices);
                            DestroyMenu(submenu);
                            com_release_unknown(button);
                            continue;
                        }
                        let len = info[index].description.iter().position(|&c| c == 0).unwrap_or(32);
                        let mut title = if len == 0 { wide(tr!("Input method")) } else { info[index].description[..len].to_vec() };
                        if title.last() != Some(&0) { title.push(0); }
                        if AppendMenuW(root, 0x10, submenu as usize, title.as_ptr()) == 0 {
                            choices.borrow_mut().truncate(previous_choices);
                            DestroyMenu(submenu);
                            com_release_unknown(button);
                            continue;
                        }
                        buttons.push(button);
                    }
                    for item in items.into_iter().skip(fetched.min(count) as usize) {
                        if !item.is_null() { com_release_unknown(item); }
                    }
                    if buttons.is_empty() { return Err("focused thread has no TSF menu buttons".into()); }
                    let mut point = Point { x: 0, y: 0 };
                    let _ = GetCursorPos(&mut point);
                    let selected = TrackPopupMenuEx(root, 0x102, point.x, point.y, TARGET.load(Ordering::Acquire), null_mut());
                    if selected != 0 {
                        let choice = choices.borrow().iter().find(|entry| entry.id == selected).copied();
                        if let Some(choice) = choice {
                            let button = buttons[choice.button];
                            let vt = *(button as *mut *const TfButtonVtable);
                            let hr = ((*vt).on_menu_select)(button, choice.original);
                            if hr < 0 { eprintln!("TSF menu selection: {hr:#010x}"); }
                        }
                    }
                    for button in buttons { com_release_unknown(button); }
                    Ok(())
                })();
                com_release_unknown(item_manager);
                result
            })();
            com_release_unknown(langbar);
            result
        })();
        DestroyMenu(root);
        result
    }
}

fn text_from_hstring(value: *mut c_void) -> Option<String> {
    if value.is_null() { return None; }
    unsafe {
        let mut len = 0;
        let chars = WindowsGetStringRawBuffer(value, &mut len);
        if chars.is_null() { return None; }
        let text = &*std::ptr::slice_from_raw_parts(chars, len as usize);
        String::from_utf16(text).ok()
    }
}
fn app_id() -> Result<String, String> {
    unsafe {
        let mut buffer = [0u16; 260];
        let mut bytes = std::mem::size_of_val(&buffer) as u32;
        let status = RegGetValueW(0x8000_0002usize as isize, wide("Software\\Microsoft\\Input").as_ptr(),
            wide("InputAppId").as_ptr(), 2, null_mut(), buffer.as_mut_ptr().cast(), &mut bytes);
        if status == 0 {
            let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            if len != 0 { return String::from_utf16(&buffer[..len]).map_err(|_| "InputAppId is invalid UTF-16".into()); }
        }
        let name = wide("WindowsUdk.ApplicationModel.AppExtensions.AppExtension");
        let mut class = null_mut();
        let hr = WindowsCreateString(name.as_ptr(), (name.len() - 1) as u32, &mut class);
        if hr < 0 { return Err(format!("AppExtension class HSTRING: {hr:#010x}")); }
        let mut statics = null_mut();
        let hr = RoGetActivationFactory(class, &IID_APP_EXTENSION_STATICS, &mut statics);
        WindowsDeleteString(class);
        if hr < 0 || statics.is_null() { return Err(format!("AppExtension factory: {hr:#010x}")); }
        let extension_name = wide("com.microsoft.windows.app.textinput");
        let mut extension_id = null_mut();
        let hr = WindowsCreateString(extension_name.as_ptr(), (extension_name.len() - 1) as u32, &mut extension_id);
        if hr < 0 {
            let vt = *(statics as *mut *const UnknownVtable);
            ((*vt).release)(statics);
            return Err(format!("AppExtension name HSTRING: {hr:#010x}"));
        }
        let vt = *(statics as *mut *const AppExtensionStaticsVtable);
        let mut extension = null_mut();
        let hr = ((*vt).find)(statics, extension_id, &mut extension);
        WindowsDeleteString(extension_id);
        let vt = *(statics as *mut *const UnknownVtable);
        ((*vt).release)(statics);
        if hr < 0 || extension.is_null() { return Err(format!("text input AppExtension: {hr:#010x}")); }
        let vt = *(extension as *mut *const UnknownVtable);
        let mut extension2 = null_mut();
        let qi = ((*vt).query)(extension, &IID_APP_EXTENSION2, &mut extension2);
        ((*vt).release)(extension);
        if qi < 0 || extension2.is_null() { return Err(format!("text input AppExtension2: {qi:#010x}")); }
        let vt = *(extension2 as *mut *const AppExtensionVtable);
        let mut family = null_mut();
        let hr = ((*vt).package_family_name)(extension2, &mut family);
        let vt = *(extension2 as *mut *const UnknownVtable);
        ((*vt).release)(extension2);
        if hr < 0 {
            if !family.is_null() { WindowsDeleteString(family); }
            return Err(format!("text input package family: {hr:#010x}"));
        }
        let result = text_from_hstring(family).filter(|s| !s.is_empty());
        WindowsDeleteString(family);
        result.ok_or_else(|| "text input extension has no package family".into())
    }
}
#[repr(C)]
struct AppExtensionStaticsVtable {
    base: [usize; 9],
    find: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct AppExtensionVtable {
    base: [usize; 6],
    package_family_name: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
fn app_alive(pid: u32) -> bool {
    if pid == 0 { return false; }
    unsafe {
        let process = OpenProcess(0x0010_0000, 0, pid);
        if process == 0 { return true; }
        let status = WaitForSingleObject(process, 0);
        CloseHandle(process);
        status != 0
    }
}
fn send_view(view_type: u32, pid: u32) -> Result<(), String> {
    unsafe {
        let initialized = RoInitialize(0);
        if initialized < 0 { return Err(format!("RoInitialize: {initialized:#010x}")); }
        let name = wide("Windows.UI.Internal.Text.Core.CoreKeyboardManager");
        let mut class = null_mut();
        let hr = WindowsCreateString(name.as_ptr(), (name.len() - 1) as u32, &mut class);
        if hr < 0 { RoUninitialize(); return Err(format!("CoreKeyboardManager HSTRING: {hr:#010x}")); }
        let mut factory = null_mut();
        let hr = RoGetActivationFactory(class, &IID_KEYBOARD_STATICS, &mut factory);
        WindowsDeleteString(class);
        if hr < 0 || factory.is_null() { RoUninitialize(); return Err(format!("CoreKeyboardManager factory: {hr:#010x}")); }
        let vt = *(factory as *mut *const KeyboardStaticsVtable);
        let mut manager = null_mut();
        let hr = ((*vt).get_instance)(factory, &mut manager);
        let vt = *(factory as *mut *const UnknownVtable);
        ((*vt).release)(factory);
        if hr < 0 || manager.is_null() { RoUninitialize(); return Err(format!("CoreKeyboardManager instance: {hr:#010x}")); }
        let vt = *(manager as *mut *const KeyboardVtable);
        let hr = ((*vt).shell_requested_show)(manager, null_mut(), 4, view_type, pid);
        let vt = *(manager as *mut *const UnknownVtable);
        ((*vt).release)(manager);
        RoUninitialize();
        if hr < 0 { Err(format!("ShellRequestedShow: {hr:#010x}")) } else { Ok(()) }
    }
}
pub fn request_view(view_type: u32) -> Result<(), String> {
    if !super::input::verified_shell() { return Err("shell ownership or build 26200 required".into()); }
    if view_type != 0 && view_type != 2 && view_type != 4 { return Err("unsupported input view".into()); }
    {
        let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
        state.pending = Some(view_type);
    }
    let pid = APP_PID.load(Ordering::Acquire);
    if pid != 0 && !app_alive(pid) {
        record_crash(pid);
    }
    if APP_PID.load(Ordering::Acquire) == 0 {
        let activate = *ACTIVATOR.lock().unwrap_or_else(|e| e.into_inner());
        let activate = activate.ok_or("input view activator is not installed")?;
        {
            let state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
            if state.retry_at.is_some_and(|when| when > Instant::now()) { return Ok(()); }
        }
        let id = app_id()?;
        let experience = EXPERIENCE_ID.get().ok_or("input experience ID is not installed")?;
        let pid = match activate(&id, experience, 1) {
            Ok(pid) => pid,
            Err(error) => {
                let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
                state.failures = state.failures.saturating_add(1);
                state.retry_at = Some(Instant::now() + Duration::from_secs(1u64 << state.failures.min(5)));
                return Err(error);
            }
        };
        if pid == 0 {
            let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
            state.failures = state.failures.saturating_add(1);
            state.retry_at = Some(Instant::now() + Duration::from_secs(1u64 << state.failures.min(5)));
            return Err("input activation returned no PID".into());
        }
        APP_PID.store(pid, Ordering::Release);
        let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
        state.retry_at = None;
        state.launched_at = Some(Instant::now());
    }
    let pid = APP_PID.load(Ordering::Acquire);
    let resume = *RESUMER.lock().unwrap_or_else(|e| e.into_inner());
    let resume = resume.ok_or("input view resumer is not installed")?;
    resume(pid)?;
    flush_pending()
}
fn flush_pending() -> Result<(), String> {
    let pid = APP_PID.load(Ordering::Acquire);
    if pid == 0 { return Ok(()); }
    let mask = clients().lock().unwrap_or_else(|e| e.into_inner()).get(&pid).copied().unwrap_or(0);
    if mask == 0 { return Ok(()); }
    let view = launch_state().lock().unwrap_or_else(|e| e.into_inner()).pending;
    if let Some(view_type) = view {
        if mask & (1 << view_type) == 0 { return Err("input client does not support this view".into()); }
        send_view(view_type, pid)?;
        let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
        state.pending = None;
        state.active = Some(view_type);
    }
    Ok(())
}

fn notify_occlusion(hwnd: Hwnd, rect: Rect, mode: u32, showing: bool) {
    if !super::input::verified_shell() { return; }
    let _ = std::thread::Builder::new().name("input-occlusion".into()).spawn(move || unsafe {
        let hr = CoInitializeEx(std::ptr::null(), 0);
        if hr < 0 { return; }
        let module = LoadLibraryW(wide("twinapi.appcore.dll").as_ptr());
        if module != 0 {
            // Ordinal 7 is CoreQueryWindowService on build 26200.
            let address = GetProcAddress(module, 7usize as *const u8);
            if !address.is_null() {
                type Query = unsafe extern "system" fn(Hwnd, *const Guid, *const Guid, *mut *mut c_void) -> i32;
                let query: Query = std::mem::transmute(address);
                let mut system = null_mut();
                let mut pane = null_mut();
                let mut frame = null_mut();
                let _ = query(hwnd, &SID_SYSTEM_UI, &SID_SYSTEM_UI, &mut system);
                let _ = query(hwnd, &SID_INPUT_PANE, &IID_INPUT_PANE, &mut pane);
                let _ = query(hwnd, &SID_APP_FRAME, &IID_APP_FRAME, &mut frame);
                if !system.is_null() {
                    let vt = *(system as *mut *const SystemUiVtable);
                    if showing { ((*vt).showing)(system, &rect, mode); }
                    else { ((*vt).hiding)(system, mode); }
                } else if !pane.is_null() {
                    let vt = *(pane as *mut *const InputPaneVtable);
                    if showing { ((*vt).showing)(pane, hwnd, &rect, mode); }
                    else { ((*vt).hiding)(pane, hwnd, mode); }
                }
                for object in [system, pane, frame] {
                    if !object.is_null() {
                        let vt = *(object as *mut *const UnknownVtable);
                        ((*vt).release)(object);
                    }
                }
            }
            FreeLibrary(module);
        }
        CoUninitialize();
    });
}

#[repr(C)]
struct InputHostVtable {
    query: unsafe extern "system" fn(*mut InputHost, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut InputHost) -> u32,
    release: unsafe extern "system" fn(*mut InputHost) -> u32,
    showing: unsafe extern "system" fn(*mut InputHost, Hwnd, *const Rect, u32, *mut Rect, *mut Rect) -> i32,
    hiding: unsafe extern "system" fn(*mut InputHost, Hwnd, u32) -> i32,
}
#[repr(C)]
struct InputHost { vt: *const InputHostVtable, refs: AtomicU32 }
unsafe extern "system" fn input_query(this: *mut InputHost, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_INPUT_HOST { return E_NOINTERFACE; }
    input_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn input_add_ref(this: *mut InputHost) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn input_release(this: *mut InputHost) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn input_showing(_: *mut InputHost, hwnd: Hwnd, rect: *const Rect, mode: u32,
    result: *mut Rect, other: *mut Rect) -> i32 {
    if rect.is_null() || result.is_null() || other.is_null() { return E_POINTER; }
    let area = *rect;
    *result = Rect::default();
    *other = Rect::default();
    *OCCLUSION.lock().unwrap_or_else(|e| e.into_inner()) = Some(Occlusion { hwnd, rect: area, mode });
    notify_occlusion(hwnd, area, mode, true);
    S_OK
}
unsafe extern "system" fn input_hiding(_: *mut InputHost, hwnd: Hwnd, _: u32) -> i32 {
    let mut state = OCCLUSION.lock().unwrap_or_else(|e| e.into_inner());
    if state.as_ref().is_some_and(|old| old.hwnd == hwnd) { *state = None; }
    drop(state);
    notify_occlusion(hwnd, Rect::default(), 3, false);
    S_OK
}
static INPUT_HOST_VTABLE: InputHostVtable = InputHostVtable {
    query: input_query, add_ref: input_add_ref, release: input_release, showing: input_showing, hiding: input_hiding,
};

#[repr(C)]
struct ClipboardVtable {
    query: unsafe extern "system" fn(*mut ClipboardLauncher, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut ClipboardLauncher) -> u32,
    release: unsafe extern "system" fn(*mut ClipboardLauncher) -> u32,
    get_iids: unsafe extern "system" fn(*mut ClipboardLauncher, *mut u32, *mut *mut Guid) -> i32,
    class_name: unsafe extern "system" fn(*mut ClipboardLauncher, *mut *mut c_void) -> i32,
    trust: unsafe extern "system" fn(*mut ClipboardLauncher, *mut i32) -> i32,
    show: unsafe extern "system" fn(*mut ClipboardLauncher) -> i32,
}
#[repr(C)]
struct ClipboardLauncher { vt: *const ClipboardVtable, refs: AtomicU32 }
unsafe extern "system" fn clipboard_query(this: *mut ClipboardLauncher, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_INSPECTABLE && *iid != IID_CLIPBOARD_LAUNCHER { return E_NOINTERFACE; }
    clipboard_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn clipboard_add_ref(this: *mut ClipboardLauncher) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn clipboard_release(this: *mut ClipboardLauncher) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn clipboard_get_iids(_: *mut ClipboardLauncher, count: *mut u32, iids: *mut *mut Guid) -> i32 {
    if count.is_null() || iids.is_null() { return E_POINTER; }
    *count = 0;
    *iids = null_mut();
    let ptr = CoTaskMemAlloc(std::mem::size_of::<Guid>()) as *mut Guid;
    if ptr.is_null() { return 0x8007_000eu32 as i32; }
    *ptr = IID_CLIPBOARD_LAUNCHER;
    *iids = ptr;
    *count = 1;
    S_OK
}
unsafe extern "system" fn clipboard_class_name(_: *mut ClipboardLauncher, name: *mut *mut c_void) -> i32 {
    if name.is_null() { return E_POINTER; }
    let value: Vec<u16> = "RustyShell.ClipboardLauncher".encode_utf16().collect();
    WindowsCreateString(value.as_ptr(), value.len() as u32, name)
}
unsafe extern "system" fn clipboard_trust(_: *mut ClipboardLauncher, level: *mut i32) -> i32 {
    if level.is_null() { return E_POINTER; }
    *level = 0;
    S_OK
}
unsafe extern "system" fn clipboard_show(_: *mut ClipboardLauncher) -> i32 {
    if request_clipboard() { S_OK } else { E_FAIL }
}
static CLIPBOARD_VTABLE: ClipboardVtable = ClipboardVtable {
    query: clipboard_query, add_ref: clipboard_add_ref, release: clipboard_release,
    get_iids: clipboard_get_iids, class_name: clipboard_class_name, trust: clipboard_trust, show: clipboard_show,
};

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn PostMessageW(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> i32;
    fn GetForegroundWindow() -> Hwnd;
    fn GetWindowThreadProcessId(hwnd: Hwnd, process: *mut u32) -> u32;
    fn GetGUIThreadInfo(thread: u32, info: *mut GuiThreadInfo) -> i32;
    fn ClientToScreen(hwnd: Hwnd, point: *mut Point) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32,
        x: i32, y: i32, width: i32, height: i32, parent: Hwnd, menu: isize, instance: isize, param: *const c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn SetTimer(hwnd: Hwnd, id: usize, interval: u32, callback: *const c_void) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
    fn CreatePopupMenu() -> isize;
    fn DestroyMenu(menu: isize) -> i32;
    fn AppendMenuW(menu: isize, flags: u32, item: usize, title: *const u16) -> i32;
    fn GetMenuItemCount(menu: isize) -> i32;
    fn TrackPopupMenuEx(menu: isize, flags: u32, x: i32, y: i32, owner: Hwnd, params: *mut c_void) -> u32;
    fn EndMenu() -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn FreeLibrary(module: isize) -> i32;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> isize;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn CloseHandle(handle: isize) -> i32;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(key: isize, subkey: *const u16, value: *const u16, flags: u32,
        kind: *mut u32, data: *mut c_void, bytes: *mut u32) -> i32;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoTaskMemAlloc(bytes: usize) -> *mut c_void;
    fn CoInitializeEx(reserved: *const c_void, flags: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid,
        out: *mut *mut c_void) -> i32;
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn WindowsCreateString(text: *const u16, length: u32, result: *mut *mut c_void) -> i32;
    fn WindowsDeleteString(value: *mut c_void) -> i32;
    fn WindowsGetStringRawBuffer(value: *mut c_void, length: *mut u32) -> *const u16;
    fn RoInitialize(init_type: u32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(class: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32;
}
fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() }
pub fn bind_window(hwnd: Hwnd) { TARGET.store(hwnd, Ordering::Release); }
pub fn dismiss_menu() { unsafe { let _ = EndMenu(); } }
pub fn unbind_window(hwnd: Hwnd) {
    let _ = TARGET.compare_exchange(hwnd, 0, Ordering::AcqRel, Ordering::Acquire);
    let badge = IME_BADGE.swap(0, Ordering::AcqRel);
    if badge != 0 { unsafe { DestroyWindow(badge); } }
}
pub fn request_clipboard() -> bool {
    let target = TARGET.load(Ordering::Acquire);
    CLIP_TARGET.store(unsafe { GetForegroundWindow() }, Ordering::Release);
    target != 0 && unsafe { PostMessageW(target, WM_APP_CLIPBOARD, 0, 0) != 0 }
}
pub fn handle_message(message: u32, wp: usize, lp: isize) -> bool {
    if message == WM_APP_IME_MENU {
        let menu = lp as *mut ImeMenu;
        if !menu.is_null() { unsafe {
            notify_ime_menu(menu, 3);
            if let Err(error) = show_tsf_menu() { eprintln!("IME menu: {error}"); }
            notify_ime_menu(menu, 4);
            ime_menu_release(menu);
        } }
        return true;
    }
    if message == WM_APP_IME_DISMISS { unsafe { let _ = EndMenu(); } return true; }
    if message == WM_APP_INPUT_EVENT {
        let sink = *VIEW_SINK.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let event = event_queue().lock().unwrap_or_else(|e| e.into_inner()).pop_front();
            let Some(event) = event else { break; };
            if event.resize.is_none() {
                let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
                state.active = None;
                state.pending = None;
            }
            if let Some(sink) = sink {
                if let Err(error) = sink(event.view, event.resize) { eprintln!("input view event: {error}"); }
            }
        }
        return true;
    }
    if message == WM_APP_INPUT_READY {
        if let Err(error) = flush_pending() { eprintln!("input view: {error}"); }
        return true;
    }
    if message == WM_TIMER && wp == 3 {
        let pid = APP_PID.load(Ordering::Acquire);
        if pid != 0 {
            if !app_alive(pid) { record_crash(pid); }
            else {
                let mut state = launch_state().lock().unwrap_or_else(|e| e.into_inner());
                if state.launched_at.is_some_and(|start| start.elapsed() >= Duration::from_secs(60)) { state.failures = 0; }
            }
        }
        let pending = launch_state().lock().unwrap_or_else(|e| e.into_inner()).pending;
        let has_activator = ACTIVATOR.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        if let Some(view) = pending.filter(|_| has_activator) {
            if let Err(error) = request_view(view) { eprintln!("input view: {error}"); }
        }
        return true;
    }
    if message == WM_APP_CLIPBOARD {
        let target = CLIP_TARGET.swap(0, Ordering::AcqRel);
        crate::clip::open(target);
        return true;
    }
    if message == WM_APP_IME_MODE {
        unsafe {
            let old = IME_BADGE.swap(0, Ordering::AcqRel);
            if old != 0 { DestroyWindow(old); }
            let mode = IME_MODE.load(Ordering::Acquire);
            if mode != 1 && mode != 2 { return true; }
            let focused = GetForegroundWindow();
            let mut point = Point { x: 0, y: 0 };
            let mut info = GuiThreadInfo { size: std::mem::size_of::<GuiThreadInfo>() as u32,
                flags: 0, active: 0, focus: 0, capture: 0, menu_owner: 0, move_size: 0, caret: 0,
                caret_rect: Rect::default() };
            let thread = GetWindowThreadProcessId(focused, null_mut());
            if thread != 0 && GetGUIThreadInfo(thread, &mut info) != 0 && info.focus != 0 {
                point.x = info.caret_rect.left;
                point.y = info.caret_rect.bottom;
                let _ = ClientToScreen(info.focus, &mut point);
            } else { let _ = GetCursorPos(&mut point); }
            let label = if mode == 1 { "A" } else { "あ" };
            let badge = CreateWindowExW(0x0800_0088, wide("STATIC").as_ptr(), wide(label).as_ptr(),
                0x9000_0000, point.x, point.y, 36, 28, TARGET.load(Ordering::Acquire), 0, 0, std::ptr::null());
            if badge != 0 {
                IME_BADGE.store(badge, Ordering::Release);
                let _ = SetTimer(TARGET.load(Ordering::Acquire), 2, 1000, std::ptr::null());
            }
        }
        return true;
    }
    if message == WM_TIMER && wp == 2 {
        unsafe { let _ = KillTimer(TARGET.load(Ordering::Acquire), 2); }
        let badge = IME_BADGE.swap(0, Ordering::AcqRel);
        if badge != 0 { unsafe { DestroyWindow(badge); } }
        return true;
    }
    false
}

pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut *mut c_void) -> Option<i32> {
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    let service = &*(sid as *const Guid);
    if *service != SID_INPUT_HOST && *service != IID_CLIPBOARD_LAUNCHER && *service != IID_EXPERIENCE_FACTORY
        && *service != SID_IME_MENU { return None; }
    *out = null_mut();
    if !super::input::verified_shell() { return Some(E_NOTIMPL); }
    let requested = &*(iid as *const Guid);
    if *service == SID_INPUT_HOST {
        if *requested != IID_INPUT_HOST && *requested != IID_UNKNOWN { return Some(E_NOINTERFACE); }
        *out = Box::into_raw(Box::new(InputHost { vt: &INPUT_HOST_VTABLE, refs: AtomicU32::new(1) })).cast();
    } else if *service == SID_IME_MENU {
        if *requested != IID_IME_MENU && *requested != IID_UNKNOWN { return Some(E_NOINTERFACE); }
        *out = Box::into_raw(Box::new(ImeMenu { vt: &IME_MENU_VTABLE, refs: AtomicU32::new(1),
            callback: Mutex::new(0) })).cast();
    } else if *service == IID_EXPERIENCE_FACTORY {
        if *requested != IID_EXPERIENCE_FACTORY && *requested != IID_INSPECTABLE && *requested != IID_UNKNOWN {
            return Some(E_NOINTERFACE);
        }
        *out = Box::into_raw(Box::new(ComHead { vt: (&EXPERIENCE_FACTORY_VTABLE as *const ExperienceFactoryVtable).cast(),
            refs: AtomicU32::new(1) })).cast();
    } else {
        if *requested != IID_CLIPBOARD_LAUNCHER && *requested != IID_INSPECTABLE && *requested != IID_UNKNOWN {
            return Some(E_NOINTERFACE);
        }
        *out = Box::into_raw(Box::new(ClipboardLauncher { vt: &CLIPBOARD_VTABLE, refs: AtomicU32::new(1) })).cast();
    }
    Some(S_OK)
}
