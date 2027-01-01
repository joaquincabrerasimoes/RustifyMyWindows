//! Scoped rights of the registered desktop shell. The private IAM path is gated to one verified build.

use std::cell::Cell;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::mem::{size_of, zeroed};
use std::ptr::null;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

pub type Hwnd = isize;
type Bool = i32;
type AcquireIam = unsafe extern "system" fn(*mut u64) -> Bool;
/// Takes the key itself, not its address.
type EnableIam = unsafe extern "system" fn(u64, Bool) -> Bool;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const E_ACCESSDENIED: i32 = 0x8007_0005u32 as i32;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IUNKNOWN: Guid = Guid { data1: 0, data2: 0, data3: 0, data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46] };
pub const IID_EMULATED_FULLSCREEN_MANAGER: Guid = Guid {
    data1: 0xBDD6_1328, data2: 0x14F8, data3: 0x4DFF,
    data4: [0x8B, 0x7B, 0x92, 0xBE, 0x62, 0x2A, 0xE3, 0x60],
};

#[repr(C)]
pub struct EmulatedFullScreenVtable {
    query_interface: unsafe extern "system" fn(*mut EmulatedFullScreen, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut EmulatedFullScreen) -> u32,
    release: unsafe extern "system" fn(*mut EmulatedFullScreen) -> u32,
    promote_visual_proxy_window: unsafe extern "system" fn(*mut EmulatedFullScreen, Hwnd) -> i32,
}

#[repr(C)]
pub struct EmulatedFullScreen {
    vtable: *const EmulatedFullScreenVtable,
    refs: AtomicU32,
}

static FULLSCREEN_VTABLE: EmulatedFullScreenVtable = EmulatedFullScreenVtable {
    query_interface: fullscreen_query_interface,
    add_ref: fullscreen_add_ref,
    release: fullscreen_release,
    promote_visual_proxy_window: fullscreen_promote,
};

/// The host proffers this under SID equal to the IID; the returned COM reference belongs to its caller.
pub fn emulated_fullscreen_service() -> Result<*mut c_void, String> {
    if !crate::known_build(version()?.0) {
        return Err("emulated-fullscreen interface has not been checked on this Windows revision".into());
    }
    Ok(Box::into_raw(Box::new(EmulatedFullScreen { vtable: &FULLSCREEN_VTABLE, refs: AtomicU32::new(1) })) as *mut c_void)
}

unsafe extern "system" fn fullscreen_query_interface(
    this: *mut EmulatedFullScreen, iid: *const Guid, out: *mut *mut c_void,
) -> i32 {
    if out.is_null() || iid.is_null() { return E_POINTER; }
    *out = std::ptr::null_mut();
    if *iid != IID_IUNKNOWN && *iid != IID_EMULATED_FULLSCREEN_MANAGER { return E_NOINTERFACE; }
    fullscreen_add_ref(this);
    *out = this as *mut c_void;
    0
}

unsafe extern "system" fn fullscreen_add_ref(this: *mut EmulatedFullScreen) -> u32 {
    let object = &*this;
    object.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn fullscreen_release(this: *mut EmulatedFullScreen) -> u32 {
    let object = &*this;
    let left = object.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 {
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(this));
    }
    left
}

unsafe extern "system" fn fullscreen_promote(_this: *mut EmulatedFullScreen, hwnd: Hwnd) -> i32 {
    if hwnd == 0 { return E_INVALIDARG; }
    // The requested immersive band is denied to an ordinary shell process; never report a false success to DXGI.
    E_ACCESSDENIED
}

const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_UI_ACCESS: u32 = 26;
const WM_TIMER: u32 = 0x0113;
const WM_CLOSE: u32 = 0x0010;
const WS_POPUP: u32 = 0x8000_0000;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Rect { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Size { pub cx: i32, pub cy: i32 }

#[repr(C, packed)]
struct ThumbnailProperties {
    flags: u32,
    destination: Rect,
    source: Rect,
    opacity: u8,
    visible: Bool,
    source_client_only: Bool,
}

/// An owned DWM registration. Set a destination before expecting any image to be drawn.
pub struct Thumbnail { handle: isize }

impl Thumbnail {
    pub fn new(destination: Hwnd, source: Hwnd) -> Result<Self, String> {
        if destination == 0 || source == 0 { return Err("thumbnail HWND is null".into()); }
        let mut handle = 0;
        let hr = unsafe { DwmRegisterThumbnail(destination, source, &mut handle) };
        if hr < 0 { return Err(format!("DwmRegisterThumbnail: 0x{:08x}", hr as u32)); }
        Ok(Self { handle })
    }

    pub fn source_size(&self) -> Result<Size, String> {
        let mut size = Size::default();
        let hr = unsafe { DwmQueryThumbnailSourceSize(self.handle, &mut size) };
        if hr < 0 { return Err(format!("DwmQueryThumbnailSourceSize: 0x{:08x}", hr as u32)); }
        Ok(size)
    }

    pub fn show(&self, destination: Rect) -> Result<(), String> {
        if destination.right <= destination.left || destination.bottom <= destination.top {
            return Err("thumbnail destination is empty".into());
        }
        let properties = ThumbnailProperties {
            flags: 0x1 | 0x4 | 0x8, destination, source: Rect::default(), opacity: 255,
            visible: 1, source_client_only: 0,
        };
        let hr = unsafe { DwmUpdateThumbnailProperties(self.handle, &properties) };
        if hr < 0 { return Err(format!("DwmUpdateThumbnailProperties: 0x{:08x}", hr as u32)); }
        Ok(())
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) { unsafe { DwmUnregisterThumbnail(self.handle) }; }
}

/// Private shared-visual binding is available only on the checked OS revision.
pub fn shared_thumbnail_export_available() -> bool {
    if !version().is_ok_and(|v| crate::known_build(v.0)) { return false; }
    let module = unsafe { GetModuleHandleW(wide("dwmapi.dll").as_ptr()) };
    module != 0 && !unsafe { GetProcAddress(module, 147usize as *const u8) }.is_null()
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt: Point,
    private: u32,
}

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
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    extra: [u16; 128],
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Hwnd;
    fn SetShellWindow(hwnd: Hwnd) -> Bool;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: isize) -> Bool;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, width: i32, height: i32,
        parent: Hwnd, menu: isize, instance: isize, param: *const c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> Bool;
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn SetTimer(hwnd: Hwnd, id: usize, delay: u32, callback: Option<unsafe extern "system" fn(Hwnd, u32, usize, u32)>) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> Bool;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, first: u32, last: u32) -> Bool;
    fn TranslateMessage(msg: *const Msg) -> Bool;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn SetWindowPos(hwnd: Hwnd, after: Hwnd, x: i32, y: i32, width: i32, height: i32, flags: u32) -> Bool;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> Bool;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn GetCurrentProcess() -> isize;
    fn GetCurrentProcessId() -> u32;
    fn CloseHandle(handle: isize) -> Bool;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn OpenProcessToken(process: isize, access: u32, token: *mut isize) -> Bool;
    fn GetTokenInformation(token: isize, class: u32, value: *mut c_void, size: u32, needed: *mut u32) -> Bool;
    fn RegGetValueW(key: isize, subkey: *const u16, name: *const u16, flags: u32, kind: *mut u32, data: *mut c_void,
        size: *mut u32) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetVersion(version: *mut OsVersion) -> i32;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmRegisterThumbnail(destination: Hwnd, source: Hwnd, thumbnail: *mut isize) -> i32;
    fn DwmQueryThumbnailSourceSize(thumbnail: isize, size: *mut Size) -> i32;
    fn DwmUpdateThumbnailProperties(thumbnail: isize, properties: *const ThumbnailProperties) -> i32;
    fn DwmUnregisterThumbnail(thumbnail: isize) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn version() -> Result<(u32, u32), String> {
    let mut v: OsVersion = unsafe { zeroed() };
    v.size = size_of::<OsVersion>() as u32;
    if unsafe { RtlGetVersion(&mut v) } < 0 {
        return Err("RtlGetVersion failed".into());
    }
    let mut ubr = 0u32;
    let mut size = size_of::<u32>() as u32;
    let mut kind = 0u32;
    // HKEY_LOCAL_MACHINE and RRF_RT_REG_DWORD; this reads only the OS revision.
    let status = unsafe {
        RegGetValueW(0x8000_0002u32 as isize, wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion").as_ptr(),
            wide("UBR").as_ptr(), 0x18, &mut kind, &mut ubr as *mut _ as *mut c_void, &mut size)
    };
    if status != 0 || kind != 4 || size != 4 || v.major != 10 {
        return Err(format!("could not read Windows revision (status {status})"));
    }
    Ok((v.build, ubr))
}

fn user32_export<T: Copy>(name: *const u8) -> Result<T, String> {
    let module = unsafe { GetModuleHandleW(wide("user32.dll").as_ptr()) };
    if module == 0 || size_of::<T>() != size_of::<*const c_void>() {
        return Err("user32 export setup failed".into());
    }
    let ptr = unsafe { GetProcAddress(module, name) };
    if ptr.is_null() {
        return Err("user32 IAM export missing".into());
    }
    Ok(unsafe { std::mem::transmute_copy(&ptr) })
}

fn iam_exports() -> Result<(AcquireIam, EnableIam), String> {
    if !crate::known_build(version()?.0) {
        return Err("private IAM binding has not been checked on this Windows revision".into());
    }
    let acquire = user32_export(2509usize as *const u8)?;
    let enable = user32_export(2510usize as *const u8)?;
    Ok((acquire, enable))
}

fn ui_access() -> Result<bool, String> {
    let mut token = 0;
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err("OpenProcessToken failed".into());
    }
    let mut value = 0u32;
    let mut needed = 0u32;
    let ok = unsafe { GetTokenInformation(token, TOKEN_UI_ACCESS, &mut value as *mut _ as *mut c_void, 4, &mut needed) };
    unsafe { CloseHandle(token) };
    if ok == 0 || needed != 4 {
        return Err("TokenUIAccess query failed".into());
    }
    Ok(value != 0)
}

/// Owns a shell HWND and its IAM key. Keep it on the creator thread.
pub struct ShellClaim {
    hwnd: Hwnd,
    class: Vec<u16>,
    instance: isize,
    key: u64,
    enable: EnableIam,
    _thread: PhantomData<Rc<()>>,
}

// The HWND stays on its creator thread; other threads only read the fixed key and enable their own IAM record.
unsafe impl Sync for ShellClaim {}

thread_local! { static IAM_ENTERED: Cell<bool> = const { Cell::new(false) }; }

impl ShellClaim {
    pub fn claim() -> Result<Self, String> {
        let (acquire, enable) = iam_exports()?;
        if unsafe { GetShellWindow() } != 0 {
            return Err("another shell window already exists".into());
        }
        let class = wide("RustyShellRightsTrial");
        let instance = unsafe { GetModuleHandleW(null()) };
        let wc = WndClass { style: 0, proc: Some(window_proc), class_extra: 0, window_extra: 0, instance, icon: 0,
            cursor: 0, background: 0, menu_name: null(), class_name: class.as_ptr() };
        if unsafe { RegisterClassW(&wc) } == 0 {
            return Err("RegisterClassW failed".into());
        }
        let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), wide("Rusty shell rights trial").as_ptr(), WS_POPUP, 0, 0,
            1, 1, 0, 0, instance, null()) };
        if hwnd == 0 {
            unsafe { UnregisterClassW(class.as_ptr(), instance) };
            return Err("CreateWindowExW failed".into());
        }
        let mut claim = Self { hwnd, class, instance, key: 0, enable, _thread: PhantomData };
        if unsafe { SetShellWindow(hwnd) } == 0 || unsafe { GetShellWindow() } != hwnd {
            return Err("SetShellWindow refused the claim".into());
        }
        if unsafe { acquire(&mut claim.key) } == 0 || claim.key == 0 {
            return Err("NtUserAcquireIAMKey refused the claim".into());
        }
        Ok(claim)
    }

    pub fn hwnd(&self) -> Hwnd { self.hwnd }

    /// The guard borrows the claim, so the shell HWND outlives this thread's grant.
    pub fn enter(&self) -> Result<IamThread<'_>, String> {
        if IAM_ENTERED.with(Cell::get) { return Err("IAM is already enabled on this thread".into()); }
        if unsafe { (self.enable)(self.key, 1) } == 0 {
            return Err("EnableIAMAccess refused this thread".into());
        }
        IAM_ENTERED.with(|entered| entered.set(true));
        Ok(IamThread { claim: self, _thread: PhantomData })
    }
}

impl Drop for ShellClaim {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), self.instance);
        }
    }
}

pub struct IamThread<'a> {
    claim: &'a ShellClaim,
    _thread: PhantomData<Rc<()>>,
}

impl Drop for IamThread<'_> {
    fn drop(&mut self) {
        unsafe { (self.claim.enable)(self.claim.key, 0) };
        IAM_ENTERED.with(|entered| entered.set(false));
    }
}

unsafe extern "system" fn window_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_TIMER || msg == WM_CLOSE { return 0; }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// A pure model for our own normal/topmost HWNDs. Never raises a window in response to a raise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderEvent { PanelOpened(Hwnd), PanelRaised(Hwnd), PanelClosed(Hwnd), BarRaised, FullScreen(bool) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrderAction { PlaceBelow { window: Hwnd, anchor: Hwnd }, HideBar, ShowBar }

#[derive(Default)]
pub struct OrderKeeper { bar: Hwnd, panels: Vec<Hwnd>, full_screen: bool }

impl OrderKeeper {
    pub fn new(bar: Hwnd) -> Self { Self { bar, ..Self::default() } }

    pub fn update(&mut self, event: OrderEvent) -> Vec<OrderAction> {
        match event {
            OrderEvent::PanelOpened(hwnd) => {
                if hwnd != 0 && hwnd != self.bar && !self.panels.contains(&hwnd) { self.panels.push(hwnd); }
                if self.full_screen {
                    Vec::new()
                } else {
                    self.panels.first().map(|&anchor| vec![OrderAction::PlaceBelow { window: self.bar, anchor }]).unwrap_or_default()
                }
            }
            OrderEvent::PanelRaised(hwnd) => {
                if let Some(index) = self.panels.iter().position(|&h| h == hwnd) {
                    self.panels.remove(index);
                    self.panels.push(hwnd);
                }
                Vec::new()
            }
            OrderEvent::PanelClosed(hwnd) => { self.panels.retain(|&h| h != hwnd); Vec::new() }
            OrderEvent::BarRaised => {
                if self.full_screen {
                    Vec::new()
                } else {
                    self.panels.first().map(|&anchor| vec![OrderAction::PlaceBelow { window: self.bar, anchor }]).unwrap_or_default()
                }
            }
            OrderEvent::FullScreen(on) if on != self.full_screen => {
                self.full_screen = on;
                vec![if on { OrderAction::HideBar } else { OrderAction::ShowBar }]
            }
            OrderEvent::FullScreen(_) => Vec::new(),
        }
    }

    /// Apply only actions for our own bar; callers issue these from its window thread.
    pub fn apply(&self, action: OrderAction) -> Result<(), String> {
        let mut pid = 0;
        if self.bar == 0 || unsafe { GetWindowThreadProcessId(self.bar, &mut pid) } == 0
            || pid != unsafe { GetCurrentProcessId() } {
            return Err("bar HWND is not owned by this process".into());
        }
        match action {
            OrderAction::PlaceBelow { window, anchor } => {
                if window != self.bar || anchor == 0 || anchor == self.bar {
                    return Err("invalid bar placement".into());
                }
                let flags = 0x0001 | 0x0002 | 0x0010 | 0x0200; // NOSIZE, NOMOVE, NOACTIVATE, NOOWNERZORDER.
                if unsafe { SetWindowPos(window, anchor, 0, 0, 0, 0, flags) } == 0 {
                    return Err("SetWindowPos failed".into());
                }
            }
            OrderAction::HideBar => { unsafe { ShowWindow(self.bar, 0) }; }
            OrderAction::ShowBar => { unsafe { ShowWindow(self.bar, 8) }; }
        }
        Ok(())
    }
}

fn inspect() -> Result<(), String> {
    let (build, ubr) = version()?;
    let shell = unsafe { GetShellWindow() };
    let mut pid = 0u32;
    if shell != 0 { unsafe { GetWindowThreadProcessId(shell, &mut pid) }; }
    println!("Windows {build}.{ubr}; shell HWND 0x{shell:x}, owner PID {pid}");
    println!("This PID {}; TokenUIAccess: {}", unsafe { GetCurrentProcessId() }, ui_access()?);
    println!("IAM binding verified here: {}", iam_exports().is_ok());
    println!("DWM shared-thumbnail export verified here: {}", shared_thumbnail_export_available());
    Ok(())
}

fn serve(seconds: u32) -> Result<(), String> {
    if !(1..=300).contains(&seconds) { return Err("--seconds must be 1..300".into()); }
    let claim = ShellClaim::claim()?;
    let _iam = claim.enter()?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(u64::from(seconds));
    if unsafe { SetTimer(claim.hwnd(), 1, 250, None) } == 0 { return Err("SetTimer failed".into()); }
    println!("claimed shell HWND 0x{:x} for {seconds} seconds; IAM enabled on this thread", claim.hwnd());
    let mut msg: Msg = unsafe { zeroed() };
    loop {
        let result = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if result == -1 { unsafe { KillTimer(claim.hwnd(), 1) }; return Err("GetMessageW failed".into()); }
        if result == 0 || (msg.hwnd == claim.hwnd() && msg.message == WM_CLOSE) { break; }
        if msg.hwnd == claim.hwnd() && msg.message == WM_TIMER {
            if unsafe { GetShellWindow() } != claim.hwnd() { println!("shell window ownership changed; ending trial"); break; }
            if std::time::Instant::now() >= until { break; }
            continue;
        }
        unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
    }
    unsafe { KillTimer(claim.hwnd(), 1) };
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => inspect(),
        [command, flag, seconds] if command == "serve" && flag == "--seconds" =>
            serve(seconds.parse().map_err(|_| "invalid seconds")?),
        _ => Err("usage: rusty-shell rights [serve --seconds <1..300>]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{OrderAction, OrderEvent, OrderKeeper};

    #[test]
    fn ordering_is_finite_and_fullscreen_is_idempotent() {
        let mut keeper = OrderKeeper::new(10);
        assert_eq!(
            keeper.update(OrderEvent::PanelOpened(20)),
            vec![OrderAction::PlaceBelow { window: 10, anchor: 20 }]
        );
        keeper.update(OrderEvent::PanelOpened(30));
        assert_eq!(keeper.update(OrderEvent::PanelRaised(20)), Vec::new());
        assert_eq!(keeper.update(OrderEvent::BarRaised), vec![OrderAction::PlaceBelow { window: 10, anchor: 30 }]);
        keeper.update(OrderEvent::PanelClosed(30));
        assert_eq!(keeper.update(OrderEvent::FullScreen(true)), vec![OrderAction::HideBar]);
        assert!(keeper.update(OrderEvent::BarRaised).is_empty());
        assert!(keeper.update(OrderEvent::FullScreen(true)).is_empty());
        assert_eq!(keeper.update(OrderEvent::FullScreen(false)), vec![OrderAction::ShowBar]);
        assert_eq!(
            keeper.update(OrderEvent::BarRaised),
            vec![OrderAction::PlaceBelow { window: 10, anchor: 20 }]
        );
    }
}
