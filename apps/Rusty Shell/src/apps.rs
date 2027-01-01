//! Temporary one-process app lifecycle and frame trial for build 26200.
use std::ffi::c_void;
use std::mem::{size_of, transmute_copy, zeroed};
use std::ptr::{null, null_mut};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU32, Ordering};

type Hwnd = isize;
type Hr = i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_UWLM_STATICS: Guid = Guid(0x6c691047, 0x8db8, 0x5d6e, [0xa3, 0x82, 0xae, 0x35, 0xac, 0xda, 0x1d, 0xd5]);
const IID_IUNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IAGILE_OBJECT: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);
const IID_CONTEXT_EVENT: Guid = Guid(0xeabd8a28, 0x864a, 0x5a9b, [0xb5, 0x2a, 0x13, 0x8d, 0x7e, 0xe7, 0xb4, 0x6d]);

#[repr(C)]
struct WndClass {
    style: u32,
    proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    class_extra: i32,
    window_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
}
#[repr(C)]
struct OsVersion {
    size: u32, major: u32, minor: u32, build: u32, platform: u32,
    service_pack: [u16; 128], service_pack_major: u16, service_pack_minor: u16,
    suite_mask: u16, product_type: u8, reserved: u8,
}
#[repr(C)]
struct InspectableVt {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut Guid) -> Hr,
    get_runtime_class_name: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
    get_trust_level: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
}
#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct UwlmStaticsVt {
    base: InspectableVt,
    get_current: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
    create: unsafe extern "system" fn(*mut c_void) -> Hr,
}
#[repr(C)]
struct ManagerVt {
    base: InspectableVt,
    slots_6_to_14: [usize; 9],
    create_watcher: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hr,
}
#[repr(C)]
struct WatcherVt {
    base: InspectableVt,
    slots_6_to_9: [usize; 4],
    add_added: unsafe extern "system" fn(*mut c_void, *mut ContextHandler, *mut i64) -> Hr,
    remove_added: unsafe extern "system" fn(*mut c_void, i64) -> Hr,
    slots_12_to_19: [usize; 8],
    add_immersive: unsafe extern "system" fn(*mut c_void, *mut ContextHandler, *mut i64) -> Hr,
    remove_immersive: unsafe extern "system" fn(*mut c_void, i64) -> Hr,
    slots_22_to_23: [usize; 2],
    start: unsafe extern "system" fn(*mut c_void) -> Hr,
    stop: unsafe extern "system" fn(*mut c_void) -> Hr,
    get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> Hr,
}
#[repr(C)]
struct ContextHandlerVt {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hr,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    invoke: unsafe extern "system" fn(*mut ContextHandler, *mut c_void, i32) -> Hr,
}
#[repr(C)]
struct ContextHandler { vt: *const ContextHandlerVt, refs: AtomicU32, ids: Arc<Mutex<HashSet<i32>>> }
unsafe extern "system" fn context_query(this: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr {
    if iid.is_null() || out.is_null() { return 0x80004003u32 as i32; }
    *out = null_mut();
    let id = &*iid;
    if *id != IID_IUNKNOWN && *id != IID_IAGILE_OBJECT && *id != IID_CONTEXT_EVENT { return 0x80004002u32 as i32; }
    context_add_ref(this);
    *out = this;
    0
}
unsafe extern "system" fn context_add_ref(this: *mut c_void) -> u32 {
    let handler = &*(this as *mut ContextHandler);
    handler.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn context_release(this: *mut c_void) -> u32 {
    let handler = &*(this as *mut ContextHandler);
    let remaining = handler.refs.fetch_sub(1, Ordering::Release) - 1;
    if remaining == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this as *mut ContextHandler)); }
    remaining
}
unsafe extern "system" fn context_invoke(this: *mut ContextHandler, _: *mut c_void, id: i32) -> Hr {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let handler = &*this;
        if let Ok(mut ids) = handler.ids.lock() { ids.insert(id); }
        0
    })).unwrap_or(0x80004005u32 as i32)
}
static CONTEXT_HANDLER_VT: ContextHandlerVt = ContextHandlerVt {
    query: context_query,
    add_ref: context_add_ref,
    release: context_release,
    invoke: context_invoke,
};

static SHELL_HOOK_MESSAGE: AtomicU32 = AtomicU32::new(0);

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: isize) -> i32;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32,
        width: i32, height: i32, parent: Hwnd, menu: isize, instance: isize, parameter: *const c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn RegisterShellHookWindow(hwnd: Hwnd) -> i32;
    fn DeregisterShellHookWindow(hwnd: Hwnd) -> i32;
    fn GetShellWindow() -> Hwnd;
    fn SetShellWindow(hwnd: Hwnd) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}
#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" { fn RtlGetVersion(version: *mut OsVersion) -> i32; }
#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> Hr;
    fn RoUninitialize();
    fn RoGetActivationFactory(name: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> Hr;
    fn WindowsCreateString(text: *const u16, length: u32, out: *mut *mut c_void) -> Hr;
    fn WindowsDeleteString(value: *mut c_void) -> Hr;
}

type AcquireIam = unsafe extern "system" fn(*mut u64) -> i32;
/// Takes the key itself, not its address.
type EnableIam = unsafe extern "system" fn(u64, i32) -> i32;

fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(Some(0)).collect() }
unsafe extern "system" fn window_proc(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize {
    if message == SHELL_HOOK_MESSAGE.load(Ordering::Relaxed) {
        super::appviews::readiness_event(wparam as u32, lparam);
        return 0;
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

fn checked_build() -> Result<(), String> {
    let mut version: OsVersion = unsafe { zeroed() };
    version.size = size_of::<OsVersion>() as u32;
    let status = unsafe { RtlGetVersion(&mut version) };
    if status < 0 || version.major != 10 || !crate::known_build(version.build) {
        return Err("this build of Windows was not reviewed".into());
    }
    Ok(())
}

fn user32_export<T: Copy>(name: *const u8) -> Result<T, String> {
    let module = unsafe { GetModuleHandleW(wide("user32.dll").as_ptr()) };
    if module == 0 { return Err("user32 is unavailable".into()); }
    let address = unsafe { GetProcAddress(module, name) };
    if address.is_null() || size_of::<T>() != size_of::<*const c_void>() { return Err("required IAM export is unavailable".into()); }
    Ok(unsafe { transmute_copy(&address) })
}

struct ShellWindow {
    hwnd: Hwnd,
    class: Vec<u16>,
    instance: isize,
    key: u64,
    enable: EnableIam,
    enabled: bool,
    hook_registered: bool,
}
impl ShellWindow {
    fn new() -> Result<Self, String> {
        let together = crate::serve::together();
        if !together && unsafe { GetShellWindow() } != 0 { return Err("another shell owns this desktop".into()); }
        let acquire: AcquireIam = user32_export(2509usize as *const u8)?;
        let enable: EnableIam = user32_export(2510usize as *const u8)?;
        let class = wide("RustyShellAppsTrial");
        let instance = unsafe { GetModuleHandleW(null()) };
        let wc = WndClass { style: 0, proc: Some(window_proc), class_extra: 0, window_extra: 0, instance,
            icon: 0, cursor: 0, background: 0, menu_name: null(), class_name: class.as_ptr() };
        if unsafe { RegisterClassW(&wc) } == 0 { return Err("RegisterClassW failed".into()); }
        let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 1, 1, 0, 0, instance, null()) };
        if hwnd == 0 {
            unsafe { UnregisterClassW(class.as_ptr(), instance); }
            return Err("CreateWindowExW failed".into());
        }
        let mut shell = Self { hwnd, class, instance, key: 0, enable, enabled: false, hook_registered: false };
        if !together && (unsafe { SetShellWindow(hwnd) } == 0 || unsafe { GetShellWindow() } != hwnd) {
            return Err("SetShellWindow refused ownership".into());
        }
        if together { shell.key = crate::serve::key(); }
        else if unsafe { acquire(&mut shell.key) } == 0 || shell.key == 0 { return Err("IAM key unavailable".into()); }
        if unsafe { (enable)(shell.key, 1) } == 0 { return Err("EnableIAMAccess refused key".into()); }
        shell.enabled = true;
        let message = unsafe { RegisterWindowMessageW(wide("SHELLHOOK").as_ptr()) };
        if message == 0 { return Err("RegisterWindowMessageW(SHELLHOOK) failed".into()); }
        SHELL_HOOK_MESSAGE.store(message, Ordering::Release);
        if unsafe { RegisterShellHookWindow(hwnd) } == 0 { return Err("RegisterShellHookWindow failed".into()); }
        shell.hook_registered = true;
        Ok(shell)
    }
}
impl Drop for ShellWindow {
    fn drop(&mut self) {
        unsafe {
            if self.enabled { (self.enable)(self.key, 0); }
            if self.hook_registered { DeregisterShellHookWindow(self.hwnd); }
            SHELL_HOOK_MESSAGE.store(0, Ordering::Release);
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), self.instance);
        }
    }
}

struct WinRt;
impl WinRt {
    fn new() -> Result<Self, String> {
        let hr = unsafe { RoInitialize(1) }; // MTA matches the window-model client.
        if hr < 0 { Err(format!("RoInitialize: {hr:#010x}")) } else { Ok(Self) }
    }
}
impl Drop for WinRt { fn drop(&mut self) { unsafe { RoUninitialize(); } } }
struct Com(*mut c_void);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() { unsafe { let vt = *(self.0 as *mut *const UnknownVt); ((*vt).release)(self.0); } }
    }
}

fn start_manager() -> Result<Com, String> {
    let class: Vec<u16> = "Windows.Internal.Shell.UwpWindowLifecycleManagement.UwpWindowLifecycleManager".encode_utf16().collect();
    let mut name = null_mut();
    let hr = unsafe { WindowsCreateString(class.as_ptr(), class.len() as u32, &mut name) };
    if hr < 0 { return Err(format!("WindowsCreateString: {hr:#010x}")); }
    let mut factory = null_mut();
    let hr = unsafe { RoGetActivationFactory(name, &IID_UWLM_STATICS, &mut factory) };
    unsafe { WindowsDeleteString(name); }
    let factory = Com(factory);
    if hr < 0 || factory.0.is_null() { return Err(format!("UWLM factory: {hr:#010x}")); }
    let vt = unsafe { *(factory.0 as *mut *const UwlmStaticsVt) };
    let mut current = null_mut();
    let hr = unsafe { ((*vt).get_current)(factory.0, &mut current) };
    let current = Com(current);
    if hr < 0 || current.0.is_null() { return Err(format!("UWLM get_Current: {hr:#010x}")); }
    Ok(current)
}

struct ContextSubscription {
    watcher: Com,
    handler: Com,
    added: Option<i64>,
    immersive: Option<i64>,
    started: bool,
    ids: Arc<Mutex<HashSet<i32>>>,
}
impl ContextSubscription {
    fn new(manager: &Com) -> Result<Self, String> {
        let vt = unsafe { *(manager.0 as *mut *const ManagerVt) };
        let mut watcher = null_mut();
        let hr = unsafe { ((*vt).create_watcher)(manager.0, &mut watcher) };
        let watcher = Com(watcher);
        if hr < 0 || watcher.0.is_null() { return Err(format!("UWLM CreateWatcher: {hr:#010x}")); }
        let ids = Arc::new(Mutex::new(HashSet::new()));
        let handler = Box::into_raw(Box::new(ContextHandler {
            vt: &CONTEXT_HANDLER_VT, refs: AtomicU32::new(1), ids: ids.clone(),
        }));
        let mut subscription = Self { watcher, handler: Com(handler.cast()),
            added: None, immersive: None, started: false, ids };
        let vt = unsafe { *(subscription.watcher.0 as *mut *const WatcherVt) };
        let mut token = 0;
        let hr = unsafe { ((*vt).add_added)(subscription.watcher.0, handler, &mut token) };
        if hr < 0 { return Err(format!("UWLM add_Added: {hr:#010x}")); }
        subscription.added = Some(token);
        let hr = unsafe { ((*vt).add_immersive)(subscription.watcher.0, handler, &mut token) };
        if hr < 0 { return Err(format!("UWLM add_ImmersiveWindowCreated: {hr:#010x}")); }
        subscription.immersive = Some(token);
        let hr = unsafe { ((*vt).start)(subscription.watcher.0) };
        if hr < 0 { return Err(format!("UWLM watcher Start: {hr:#010x}")); }
        subscription.started = true;
        Ok(subscription)
    }
}
impl Drop for ContextSubscription {
    fn drop(&mut self) {
        unsafe {
            let vt = *(self.watcher.0 as *mut *const WatcherVt);
            if self.started { ((*vt).stop)(self.watcher.0); }
            if let Some(token) = self.immersive.take() { ((*vt).remove_immersive)(self.watcher.0, token); }
            if let Some(token) = self.added.take() { ((*vt).remove_added)(self.watcher.0, token); }
        }
    }
}

/// The apps part of `serve`. `ready`: from here on an app can start.
pub fn host(ready: std::sync::mpsc::Sender<()>) -> Result<(), String> {
    let _winrt = WinRt::new()?;
    let _shell = ShellWindow::new()?;
    let _activation = super::activation::start_manager()?;
    let manager = start_manager()?;
    let subscription = ContextSubscription::new(&manager)?;
    let _ = ready.send(());
    let result = super::appviews::run_with_shell(10 * 365 * 24 * 3600, manager.0, &subscription.ids);
    drop(subscription);
    result
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        let owner = unsafe { GetShellWindow() };
        println!("shell window present: {}; frames: {}", owner != 0, super::appviews::count_frames());
        return Ok(());
    }
    let [command, flag, seconds] = args else { return Err("usage: apps [serve --seconds 1..120]".into()); };
    if command != "serve" || flag != "--seconds" { return Err("usage: apps [serve --seconds 1..120]".into()); }
    let seconds = seconds.parse::<u64>().map_err(|_| "invalid seconds")?;
    if !(1..=120).contains(&seconds) { return Err("--seconds must be 1..120".into()); }
    checked_build()?;
    let _winrt = WinRt::new()?;
    let _shell = ShellWindow::new()?;
    // This also opens CoreMessaging before the in-process lifecycle class is created.
    let _activation = super::activation::start_manager()?;
    let manager = start_manager()?;
    let subscription = ContextSubscription::new(&manager)?;
    let result = super::appviews::run_with_shell(seconds, manager.0, &subscription.ids);
    drop(subscription);
    result
}
