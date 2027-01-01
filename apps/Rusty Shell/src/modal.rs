//! The modal window service. `Views` connects it to the shell's app-view owner.
#[path = "modalview.rs"]
pub mod modalview;
#[path = "disambig.rs"]
pub mod disambig;
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::mpsc::{channel, sync_channel, Sender};
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread;

pub type Ptr = *mut c_void;
pub type Hr = i32;
const S_OK: Hr = 0;
const E_POINTER: Hr = 0x8000_4003u32 as Hr;
const E_NOINTERFACE: Hr = 0x8000_4002u32 as Hr;
const E_NOTIMPL: Hr = 0x8000_4001u32 as Hr;
const E_FAIL: Hr = 0x8000_4005u32 as Hr;
const ERROR_NOT_FOUND: Hr = 0x8007_0490u32 as Hr;
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_INSPECTABLE: Guid = Guid(0xaf86e2e0, 0xb12d, 0x4c6a, [0x9c, 0x5a, 0xd7, 0xaa, 0x65, 0x10, 0x1e, 0x90]);
const IID_AGILE: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const IID_MODAL: Guid = Guid(0xfaacf24c, 0x7de0, 0x4ea3, [0x9d, 0x2a, 0x0d, 0xcc, 0x74, 0x75, 0xe2, 0x19]);
const IID_EVENT_ARGS: Guid = Guid(0x64ea1e5c, 0xe838, 0x43eb, [0xbd, 0xde, 0x09, 0xbc, 0x5a, 0xee, 0x78, 0xc0]);
const IID_EVENT_HANDLER: Guid = Guid(0xf6834c1c, 0x7fd2, 0x59bb, [0xbf, 0xa3, 0xf4, 0x8f, 0x7e, 0x1a, 0x6c, 0xc6]);
const CLSID_GIT: Guid = Guid(0x00000323, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_GIT: Guid = Guid(0x00000146, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> Hr,
    add: unsafe extern "system" fn(Ptr) -> u32,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct GitVt {
    unknown: UnknownVt,
    register: unsafe extern "system" fn(Ptr, Ptr, *const Guid, *mut u32) -> Hr,
    revoke: unsafe extern "system" fn(Ptr, u32) -> Hr,
    get: unsafe extern "system" fn(Ptr, u32, *const Guid, *mut Ptr) -> Hr,
}
#[repr(C)]
struct HandlerVt {
    unknown: UnknownVt,
    invoke: unsafe extern "system" fn(Ptr, Ptr, Ptr) -> Hr,
}
#[repr(C)]
struct ModalVt {
    unknown: UnknownVt,
    get_iids: unsafe extern "system" fn(Ptr, *mut u32, *mut *mut Guid) -> Hr,
    class_name: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    trust: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    show_launch: unsafe extern "system" fn(Ptr, Ptr, Ptr, Ptr, u32, Ptr, *mut i64) -> Hr,
    show_contract: unsafe extern "system" fn(Ptr, Ptr, Ptr, Ptr, Ptr, u32, Ptr, *mut i64) -> Hr,
    show_plugin: unsafe extern "system" fn(Ptr, Ptr, Ptr, Ptr, Guid, Ptr, Ptr, u32, Ptr, *mut i64) -> Hr,
    change: unsafe extern "system" fn(Ptr, i64, Ptr) -> Hr,
    unregister: unsafe extern "system" fn(Ptr, i64) -> Hr,
    dismiss: unsafe extern "system" fn(Ptr, i64) -> Hr,
    existing: unsafe extern "system" fn(Ptr, u32, *mut i64) -> Hr,
    show: unsafe extern "system" fn(Ptr, i64) -> Hr,
}
#[repr(C)]
struct ArgsVt {
    unknown: UnknownVt,
    get_iids: unsafe extern "system" fn(Ptr, *mut u32, *mut *mut Guid) -> Hr,
    class_name: unsafe extern "system" fn(Ptr, *mut Ptr) -> Hr,
    trust: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
    id: unsafe extern "system" fn(Ptr, *mut i64) -> Hr,
    owner: unsafe extern "system" fn(Ptr, *mut u32) -> Hr,
    state: unsafe extern "system" fn(Ptr, *mut i32) -> Hr,
}

// apps.rs/appviews.rs should call view_created(token, hwnd) after a view exists.
// `start` receives the exact HSTRING and IInspectable inputs of slots 6-8 and must
// put the token in the activation property set before starting the packaged view.
pub struct Views {
    pub start: unsafe fn(kind: u32, app: Ptr, contract: Ptr, plugin_id: Ptr, plugin: Guid,
        args: Ptr, token: i64, owner: u32, options: Ptr) -> Hr,
    pub place: unsafe fn(token: i64, owner: u32, hwnd: Ptr, options: Ptr) -> Hr,
    pub close: unsafe fn(token: i64, hwnd: Ptr) -> Hr,
}
static VIEWS: OnceLock<Views> = OnceLock::new();
pub fn install_views(views: Views) -> Result<(), Views> { VIEWS.set(views) }

struct Entry { owner: u32, cookie: u32, hwnd: usize, shown: bool }
#[repr(C)]
struct Modal { vt: *const ModalVt, refs: AtomicU32, git: Ptr, next: AtomicI64, entries: Mutex<HashMap<i64, Entry>> }
#[repr(C)]
struct EventArgs { vt: *const ArgsVt, refs: AtomicU32, id: i64, owner: u32, state: i32 }
static INSTANCE: OnceLock<usize> = OnceLock::new();
enum EventJob {
    Notify { object: usize, id: i64, owner: u32, state: i32, cookie: u32 },
    Revoke { git: usize, cookie: u32 },
}
static EVENTS: OnceLock<Sender<EventJob>> = OnceLock::new();

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoCreateInstance(clsid: *const Guid, outer: Ptr, context: u32, iid: *const Guid, out: *mut Ptr) -> Hr;
    fn CoTaskMemAlloc(size: usize) -> Ptr;
    fn CoInitializeEx(reserved: Ptr, model: u32) -> Hr;
    fn CoUninitialize();
}
#[link(name = "combase", kind = "raw-dylib")]
extern "system" { fn WindowsCreateString(text: *const u16, length: u32, out: *mut Ptr) -> Hr; }
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" { fn RtlGetVersion(version: *mut OsVersion) -> Hr; }
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Ptr;
    fn GetWindowThreadProcessId(hwnd: Ptr, process: *mut u32) -> u32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" { fn GetCurrentProcessId() -> u32; }
#[repr(C)]
struct OsVersion { size: u32, major: u32, minor: u32, build: u32, platform: u32, csd: [u16; 128] }
fn known_build() -> bool {
    unsafe {
        let mut version = OsVersion { size: std::mem::size_of::<OsVersion>() as u32,
            major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
        RtlGetVersion(&mut version) >= 0 && crate::known_build(version.build)
    }
}
fn owns_shell_window() -> bool {
    unsafe {
        let hwnd = GetShellWindow();
        let mut process = 0;
        !hwnd.is_null() && GetWindowThreadProcessId(hwnd, &mut process) != 0 && process == GetCurrentProcessId()
    }
}

unsafe fn release(ptr: Ptr) {
    if !ptr.is_null() { let vt = *(ptr as *const *const UnknownVt); ((*vt).release)(ptr); }
}
unsafe extern "system" fn query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_INSPECTABLE && *iid != IID_MODAL && *iid != IID_AGILE { return E_NOINTERFACE; }
    add(this); *out = this; S_OK
}
unsafe extern "system" fn add(this: Ptr) -> u32 {
    let b = &*(this as *const Modal); b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn drop_ref(this: Ptr) -> u32 {
    let b = &*(this as *const Modal);
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        let Ok(mut entries) = b.entries.lock() else { return 0; };
        let git = b.git;
        let vt = *(git as *const *const GitVt);
        for (_, entry) in entries.drain() { if entry.cookie != 0 { ((*vt).revoke)(git, entry.cookie); } }
        drop(entries);
        release(git);
        drop(Box::from_raw(this as *mut Modal));
    }
    left
}
unsafe extern "system" fn get_iids(_: Ptr, count: *mut u32, out: *mut *mut Guid) -> Hr {
    if count.is_null() || out.is_null() { return E_POINTER; }
    *count = 0; *out = null_mut();
    let p = CoTaskMemAlloc(std::mem::size_of::<Guid>()) as *mut Guid;
    if p.is_null() { return 0x8007_000eu32 as Hr; }
    *p = IID_MODAL; *count = 1; *out = p; S_OK
}
unsafe extern "system" fn class_name(_: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    let name: Vec<u16> = "Rustify.MyWindows.ModalManager".encode_utf16().collect();
    WindowsCreateString(name.as_ptr(), name.len() as u32, out)
}
unsafe extern "system" fn trust(_: Ptr, out: *mut i32) -> Hr {
    if out.is_null() { return E_POINTER; } *out = 2; S_OK
}
unsafe extern "system" fn args_class_name(_: Ptr, out: *mut Ptr) -> Hr {
    if out.is_null() { return E_POINTER; }
    let name: Vec<u16> = "Rustify.MyWindows.ModalEventArgs".encode_utf16().collect();
    WindowsCreateString(name.as_ptr(), name.len() as u32, out)
}
unsafe extern "system" fn args_query(this: Ptr, iid: *const Guid, out: *mut Ptr) -> Hr {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_INSPECTABLE && *iid != IID_EVENT_ARGS && *iid != IID_AGILE { return E_NOINTERFACE; }
    args_add(this); *out = this; S_OK
}
unsafe extern "system" fn args_add(this: Ptr) -> u32 {
    let b = &*(this as *const EventArgs); b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn args_release(this: Ptr) -> u32 {
    let b = &*(this as *const EventArgs); let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this as *mut EventArgs)); }
    left
}
unsafe extern "system" fn args_iids(_: Ptr, count: *mut u32, out: *mut *mut Guid) -> Hr {
    if count.is_null() || out.is_null() { return E_POINTER; }
    *count = 0; *out = null_mut();
    let p = CoTaskMemAlloc(std::mem::size_of::<Guid>()) as *mut Guid;
    if p.is_null() { return 0x8007_000eu32 as Hr; }
    *p = IID_EVENT_ARGS; *count = 1; *out = p; S_OK
}
unsafe extern "system" fn args_id(this: Ptr, out: *mut i64) -> Hr {
    if out.is_null() { return E_POINTER; } *out = (*(this as *const EventArgs)).id; S_OK
}
unsafe extern "system" fn args_owner(this: Ptr, out: *mut u32) -> Hr {
    if out.is_null() { return E_POINTER; } *out = (*(this as *const EventArgs)).owner; S_OK
}
unsafe extern "system" fn args_state(this: Ptr, out: *mut i32) -> Hr {
    if out.is_null() { return E_POINTER; } *out = (*(this as *const EventArgs)).state; S_OK
}
unsafe fn dispatch_event(this: Ptr, id: i64, owner: u32, state: i32, cookie: u32) -> Hr {
    let b = &*(this as *const Modal);
    let git_vt = *(b.git as *const *const GitVt);
    let mut handler = null_mut();
    let hr = ((*git_vt).get)(b.git, cookie, &IID_EVENT_HANDLER, &mut handler);
    if hr < 0 { return hr; }
    let args = Box::into_raw(Box::new(EventArgs { vt: &ARGS_VT, refs: AtomicU32::new(1), id, owner, state }));
    let vt = *(handler as *const *const HandlerVt);
    let hr = ((*vt).invoke)(handler, this, args.cast());
    args_release(args.cast()); release(handler); hr
}
fn event_worker() -> Result<&'static Sender<EventJob>, Hr> {
    if let Some(sender) = EVENTS.get() { return Ok(sender); }
    let (sender, receiver) = channel();
    let (ready_tx, ready_rx) = sync_channel(1);
    thread::Builder::new().name("modal-events".into()).spawn(move || {
        let hr = unsafe { CoInitializeEx(null_mut(), 0) };
        let _ = ready_tx.send(hr);
        if hr < 0 { return; }
        while let Ok(job) = receiver.recv() {
            unsafe {
                match job {
                    EventJob::Notify { object, id, owner, state, cookie } => {
                        let _ = dispatch_event(object as Ptr, id, owner, state, cookie);
                        release(object as Ptr);
                    }
                    EventJob::Revoke { git, cookie } => {
                        let vt = *(git as *const *const GitVt);
                        let _ = ((*vt).revoke)(git as Ptr, cookie);
                    }
                }
            }
        }
        unsafe { CoUninitialize(); }
    }).map_err(|_| E_FAIL)?;
    if ready_rx.recv().map_err(|_| E_FAIL)? < 0 { return Err(E_FAIL); }
    let _ = EVENTS.set(sender);
    EVENTS.get().ok_or(E_FAIL)
}
unsafe fn event(this: Ptr, id: i64, owner: u32, state: i32, cookie: u32) -> Hr {
    let sender = match event_worker() { Ok(sender) => sender, Err(hr) => return hr };
    add(this);
    if sender.send(EventJob::Notify { object: this as usize, id, owner, state, cookie }).is_err() {
        release(this);
        return E_FAIL;
    }
    S_OK
}
unsafe fn revoke_later(git: Ptr, cookie: u32) -> Hr {
    let sender = match event_worker() { Ok(sender) => sender, Err(hr) => return hr };
    sender.send(EventJob::Revoke { git: git as usize, cookie }).map_or(E_FAIL, |_| S_OK)
}
unsafe fn begin(this: Ptr, kind: u32, app: Ptr, contract: Ptr, plugin_id: Ptr, plugin: Guid,
    activation_args: Ptr, options: Ptr, owner: u32, handler: Ptr, out: *mut i64) -> Hr {
    if app.is_null() || handler.is_null() || out.is_null() { return E_POINTER; }
    *out = 0;
    let Some(views) = VIEWS.get() else { return E_NOTIMPL; };
    let b = &*(this as *const Modal);
    let git_vt = *(b.git as *const *const GitVt);
    let mut cookie = 0;
    let hr = ((*git_vt).register)(b.git, handler, &IID_EVENT_HANDLER, &mut cookie);
    if hr < 0 { return hr; }
    let id = b.next.fetch_add(1, Ordering::Relaxed);
    let Ok(mut entries) = b.entries.lock() else { ((*git_vt).revoke)(b.git, cookie); return E_FAIL; };
    entries.insert(id, Entry { owner, cookie, hwnd: 0, shown: false });
    drop(entries);
    *out = id;
    let hr = (views.start)(kind, app, contract, plugin_id, plugin, activation_args, id, owner, options);
    if hr < 0 {
        let _ = event(this, id, owner, 0, cookie);
        let _ = finish(this, id, false);
        *out = 0;
    }
    hr
}
unsafe extern "system" fn show_launch(this: Ptr, app: Ptr, args: Ptr, options: Ptr, owner: u32, handler: Ptr, out: *mut i64) -> Hr {
    begin(this, 0, app, args, null_mut(), Guid(0, 0, 0, [0; 8]), null_mut(), options, owner, handler, out)
}
unsafe extern "system" fn show_contract(this: Ptr, app: Ptr, contract: Ptr, args: Ptr, options: Ptr,
    owner: u32, handler: Ptr, out: *mut i64) -> Hr {
    begin(this, 1, app, contract, null_mut(), Guid(0, 0, 0, [0; 8]), args, options, owner, handler, out)
}
unsafe extern "system" fn show_plugin(this: Ptr, app: Ptr, contract: Ptr, plugin_id: Ptr, plugin: Guid, args: Ptr,
    options: Ptr, owner: u32, handler: Ptr, out: *mut i64) -> Hr {
    begin(this, 2, app, contract, plugin_id, plugin, args, options, owner, handler, out)
}
unsafe extern "system" fn change(this: Ptr, id: i64, options: Ptr) -> Hr {
    if options.is_null() { return E_POINTER; }
    let b = &*(this as *const Modal);
    let Ok(entries) = b.entries.lock() else { return E_FAIL; };
    let Some(entry) = entries.get(&id) else { return ERROR_NOT_FOUND; };
    let (owner, hwnd) = (entry.owner, entry.hwnd);
    drop(entries);
    if hwnd == 0 { return E_NOTIMPL; }
    let Some(views) = VIEWS.get() else { return E_NOTIMPL; };
    (views.place)(id, owner, hwnd as Ptr, options)
}
unsafe extern "system" fn unregister(this: Ptr, id: i64) -> Hr {
    let b = &*(this as *const Modal);
    let Ok(mut entries) = b.entries.lock() else { return E_FAIL; };
    let Some(entry) = entries.get_mut(&id) else { return ERROR_NOT_FOUND; };
    if entry.cookie == 0 { return S_OK; }
    let hr = revoke_later(b.git, entry.cookie);
    if hr >= 0 { entry.cookie = 0; }
    hr
}
unsafe fn finish(this: Ptr, id: i64, notify: bool) -> Hr {
    let b = &*(this as *const Modal);
    let Ok(mut entries) = b.entries.lock() else { return E_FAIL; };
    let Some(entry) = entries.remove(&id) else { return ERROR_NOT_FOUND; };
    drop(entries);
    if notify && entry.cookie != 0 { let _ = event(this, id, entry.owner, 3, entry.cookie); }
    if entry.cookie != 0 { let _ = revoke_later(b.git, entry.cookie); }
    if entry.hwnd != 0 { if let Some(views) = VIEWS.get() { let _ = (views.close)(id, entry.hwnd as Ptr); } }
    S_OK
}
unsafe extern "system" fn dismiss(this: Ptr, id: i64) -> Hr { finish(this, id, true) }
unsafe extern "system" fn existing(this: Ptr, owner: u32, out: *mut i64) -> Hr {
    if out.is_null() { return E_POINTER; } *out = 0;
    let b = &*(this as *const Modal);
    let Ok(entries) = b.entries.lock() else { return E_FAIL; };
    match entries.iter().find(|(_, entry)| entry.owner == owner) {
        Some((&id, _)) => { *out = id; S_OK }, None => ERROR_NOT_FOUND,
    }
}
unsafe extern "system" fn show(this: Ptr, id: i64) -> Hr {
    let b = &*(this as *const Modal);
    let Ok(entries) = b.entries.lock() else { return E_FAIL; };
    let Some(entry) = entries.get(&id) else { return ERROR_NOT_FOUND; };
    if entry.shown { return S_OK; }
    if entry.hwnd == 0 { return E_FAIL; }
    let (owner, cookie, hwnd) = (entry.owner, entry.cookie, entry.hwnd);
    drop(entries);
    let Some(views) = VIEWS.get() else { return E_NOTIMPL; };
    let hr = (views.place)(id, owner, hwnd as Ptr, null_mut());
    if hr < 0 { let _ = finish(this, id, true); return hr; }
    let Ok(mut entries) = b.entries.lock() else { return E_FAIL; };
    let Some(entry) = entries.get_mut(&id) else { return ERROR_NOT_FOUND; };
    entry.shown = true;
    drop(entries);
    if cookie != 0 { event(this, id, owner, 2, cookie) } else { S_OK }
}

static MODAL_VT: ModalVt = ModalVt { unknown: UnknownVt { query, add, release: drop_ref }, get_iids, class_name, trust,
    show_launch, show_contract, show_plugin, change, unregister, dismiss, existing, show };
static ARGS_VT: ArgsVt = ArgsVt { unknown: UnknownVt { query: args_query, add: args_add, release: args_release },
    get_iids: args_iids, class_name: args_class_name, trust, id: args_id, owner: args_owner, state: args_state };

/// Called by the view owner after it has a real HWND. A later close/crash calls `view_closed`.
pub unsafe fn view_created(id: i64, hwnd: Ptr) -> Hr {
    if hwnd.is_null() { return E_POINTER; }
    let Some(&raw) = INSTANCE.get() else { return E_NOTIMPL; };
    if raw == 0 { return E_FAIL; }
    let this = raw as Ptr;
    let b = &*(this as *const Modal);
    let Ok(mut entries) = b.entries.lock() else { return E_FAIL; };
    let Some(entry) = entries.get_mut(&id) else { return ERROR_NOT_FOUND; };
    entry.hwnd = hwnd as usize;
    let (owner, cookie) = (entry.owner, entry.cookie);
    drop(entries);
    if cookie != 0 { let _ = event(this, id, owner, 1, cookie); }
    show(this, id)
}
pub unsafe fn view_closed(id: i64) -> Hr {
    let Some(&raw) = INSTANCE.get() else { return E_NOTIMPL; };
    if raw == 0 { return E_FAIL; }
    finish(raw as Ptr, id, true)
}

/// Called by the app window owner when it has activation properties and a frame HWND.
pub unsafe fn view_created_from_properties(properties: Ptr, hwnd: Ptr) -> Hr {
    match modalview::token_from_properties(properties) {
        Ok(id) => view_created(id, hwnd),
        Err(hr) => hr,
    }
}

/// Called from the shell broker's IServiceProvider::QueryService on the checked image.
pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut Ptr) -> Option<Hr> {
    if let Some(answer) = disambig::answer_service(sid, iid, out) { return Some(answer); }
    if let Some(answer) = modalview::answer_service(sid, iid, out) { return Some(answer); }
    if sid.is_null() || iid.is_null() || out.is_null() { return Some(E_POINTER); }
    if *(sid as *const Guid) != IID_MODAL { return None; }
    *out = null_mut();
    if *(iid as *const Guid) != IID_MODAL && *(iid as *const Guid) != IID_UNKNOWN { return Some(E_NOINTERFACE); }
    if !known_build() || !owns_shell_window() { return Some(E_NOTIMPL); }
    let raw = INSTANCE.get_or_init(|| {
        let mut git = null_mut();
        if CoCreateInstance(&CLSID_GIT, null_mut(), 1, &IID_GIT, &mut git) < 0 { return 0; }
        Box::into_raw(Box::new(Modal { vt: &MODAL_VT, refs: AtomicU32::new(1), git,
            next: AtomicI64::new(1), entries: Mutex::new(HashMap::new()) })) as usize
    });
    if *raw == 0 { return Some(E_FAIL); }
    let object = *raw as Ptr;
    add(object); *out = object; Some(S_OK)
}

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() { return Err("usage: modal (read-only inventory)".into()); }
    println!("modal manager ABI: {}", if known_build() { "build 26200 recognized" } else { "unknown build" });
    println!("shell window: {}", if unsafe { GetShellWindow() }.is_null() { "absent" }
        else if owns_shell_window() { "owned by this process" } else { "owned by another process" });
    println!("view adapter: {}", if VIEWS.get().is_some() { "installed" } else { "absent" });
    Ok(())
}
