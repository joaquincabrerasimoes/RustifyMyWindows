//! Scoped keyboard registrations for an experimental shell desktop.

use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};

type Hwnd = isize;
type Hinstance = isize;
type Lresult = isize;

const WM_HOTKEY: u32 = 0x0312;
const WM_TIMER: u32 = 0x0113;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_TASKLIST: usize = 0xf130;
const HSHELL_TASKMAN: usize = 7;
const SHELLHOOK_INPUT_LANGUAGE: usize = 0x38; // Checked on builds 26200 and 26300.
const MOD_ALT: u32 = 1;
const MOD_CONTROL: u32 = 2;
const MOD_SHIFT: u32 = 4;
const MOD_WIN: u32 = 8;
const MOD_NOREPEAT: u32 = 0x4000;
const ERROR_HOTKEY_ALREADY_REGISTERED: u32 = 1409;
const ERROR_INVALID_HOTKEY: u32 = 1422;
const ACTION_START: usize = 100;
const S_OK: i32 = 0;
const E_POINTER: i32 = 0x8000_4003u32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_INPUT_SITE_STATICS: Guid = Guid(0x73f80911, 0x7a51, 0x5b0f, [0x90, 0x6b, 0xf6, 0x40, 0x2e, 0xa6, 0xc3, 0xcb]);
const IID_SHELL_GESTURE_STATICS: Guid = Guid(0x3780df43, 0xd5c9, 0x5c29, [0x84, 0xd9, 0xb0, 0x5a, 0x2f, 0x2c, 0x6e, 0x54]);
const IID_GLOBAL_ACTION_HANDLER: Guid = Guid(0xf4b6a0cb, 0x9366, 0x5602, [0xa5, 0xca, 0x3b, 0xbb, 0x83, 0x7b, 0x7e, 0xf0]);
const IID_AGILE: Guid = Guid(0x94ea2b94, 0xe9cc, 0x49e0, [0xc0, 0xff, 0xee, 0x64, 0xca, 0x8f, 0x5b, 0x90]);

pub unsafe fn answer_service(sid: *const c_void, iid: *const c_void, out: *mut *mut c_void) -> Option<i32> {
    super::textinput::answer_service(sid, iid, out)
}

pub(super) fn os_build() -> Option<u32> {
    unsafe {
        let mut version: OsVersion = zeroed();
        version.size = std::mem::size_of::<OsVersion>() as u32;
        if RtlGetVersion(&mut version) != 0 { return None; }
        Some(version.build)
    }
}
pub(super) fn verified_shell() -> bool {
    let (hwnd, owner) = shell_owner();
    hwnd != 0 && owner == unsafe { GetCurrentProcessId() } && os_build().is_some_and(crate::known_build)
}
#[repr(C)]
struct UnknownVtable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
#[repr(C)]
struct InputSiteStaticsVtable {
    base: [usize; 11],
    get_for_current_process: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct GestureStaticsVtable {
    base: [usize; 6],
    create_for_input_site: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct GestureVtable {
    base: [usize; 9],
    put_touchpad_enabled: unsafe extern "system" fn(*mut c_void, u8) -> i32,
    get_mask: usize,
    put_mask: unsafe extern "system" fn(*mut c_void, u32) -> i32,
    pointer_events: [usize; 6],
    add_global_action: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> i32,
    remove_global_action: unsafe extern "system" fn(*mut c_void, i64) -> i32,
}
#[repr(C)]
struct ActionArgsVtable {
    base: [usize; 6],
    get_action: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}
#[repr(C)]
struct HandlerVtable {
    query_interface: unsafe extern "system" fn(*mut Handler, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut Handler) -> u32,
    release: unsafe extern "system" fn(*mut Handler) -> u32,
    invoke: unsafe extern "system" fn(*mut Handler, *mut c_void, *mut c_void) -> i32,
}
#[repr(C)]
struct Handler { vtable: *const HandlerVtable, refs: AtomicU32 }
unsafe extern "system" fn handler_query(this: *mut Handler, iid: *const Guid, out: *mut *mut c_void) -> i32 {
    if iid.is_null() || out.is_null() { return E_POINTER; }
    *out = null_mut();
    if *iid != IID_UNKNOWN && *iid != IID_GLOBAL_ACTION_HANDLER && *iid != IID_AGILE { return E_NOINTERFACE; }
    handler_add_ref(this);
    *out = this.cast();
    S_OK
}
unsafe extern "system" fn handler_add_ref(this: *mut Handler) -> u32 {
    let b = &*this;
    b.refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn handler_release(this: *mut Handler) -> u32 {
    let b = &*this;
    let left = b.refs.fetch_sub(1, Ordering::Release) - 1;
    if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(this)); }
    left
}
unsafe extern "system" fn handler_invoke(_: *mut Handler, _: *mut c_void, args: *mut c_void) -> i32 {
    if args.is_null() { return E_POINTER; }
    let vt = *(args as *mut *const ActionArgsVtable);
    let mut action = 0u32;
    let hr = ((*vt).get_action)(args, &mut action);
    if hr >= 0 { println!("touchpad global action {action}"); }
    hr
}
static HANDLER_VTABLE: HandlerVtable = HandlerVtable {
    query_interface: handler_query, add_ref: handler_add_ref, release: handler_release, invoke: handler_invoke,
};

struct GestureTrial { site_factory: *mut c_void, gesture_factory: *mut c_void, site: *mut c_void,
    controller: *mut c_void, handler: *mut Handler, token: i64, subscribed: bool, enabled: bool, ro_initialized: bool }
impl Drop for GestureTrial {
    fn drop(&mut self) {
        unsafe {
            if self.subscribed {
                let vt = *(self.controller as *mut *const GestureVtable);
                ((*vt).remove_global_action)(self.controller, self.token);
            }
            if self.enabled {
                let vt = *(self.controller as *mut *const GestureVtable);
                ((*vt).put_touchpad_enabled)(self.controller, 0);
            }
            if !self.handler.is_null() { handler_release(self.handler); }
            for ptr in [self.controller, self.site, self.gesture_factory, self.site_factory] {
                if !ptr.is_null() {
                    let vt = *(ptr as *mut *const UnknownVtable);
                    ((*vt).release)(ptr);
                }
            }
            if self.ro_initialized { RoUninitialize(); }
        }
    }
}

fn start_gestures() -> Result<GestureTrial, String> {
    if !os_build().is_some_and(crate::known_build) { return Err("gesture ABI is unverified on this build".into()); }
    unsafe {
        let mut trial = GestureTrial { site_factory: null_mut(), gesture_factory: null_mut(), site: null_mut(),
            controller: null_mut(), handler: null_mut(), token: 0, subscribed: false, enabled: false, ro_initialized: false };
        let hr = RoInitialize(0);
        if hr < 0 { return Err(format!("RoInitialize: {hr:#x}")); }
        trial.ro_initialized = true;
        let site_name = winrt_string("Windows.UI.Internal.Input.InputSite")?;
        let hr = RoGetActivationFactory(site_name, &IID_INPUT_SITE_STATICS, &mut trial.site_factory);
        WindowsDeleteString(site_name);
        if hr < 0 { return Err(format!("InputSite factory: {hr:#x}")); }
        let vt = *(trial.site_factory as *mut *const InputSiteStaticsVtable);
        let hr = ((*vt).get_for_current_process)(trial.site_factory, &mut trial.site);
        if hr < 0 { return Err(format!("InputSite: {hr:#x}")); }
        let gesture_name = winrt_string("Windows.UI.Internal.Input.ShellGesturesController")?;
        let hr = RoGetActivationFactory(gesture_name, &IID_SHELL_GESTURE_STATICS, &mut trial.gesture_factory);
        WindowsDeleteString(gesture_name);
        if hr < 0 { return Err(format!("gesture factory: {hr:#x}")); }
        let vt = *(trial.gesture_factory as *mut *const GestureStaticsVtable);
        let hr = ((*vt).create_for_input_site)(trial.gesture_factory, trial.site, &mut trial.controller);
        if hr < 0 { return Err(format!("gesture controller: {hr:#x}")); }
        let vt = *(trial.controller as *mut *const GestureVtable);
        let hr = ((*vt).put_touchpad_enabled)(trial.controller, 1);
        if hr < 0 { return Err(format!("touchpad enable: {hr:#x}")); }
        trial.enabled = true;
        let hr = ((*vt).put_mask)(trial.controller, 0x18);
        if hr < 0 { return Err(format!("touchpad mask: {hr:#x}")); }
        trial.handler = Box::into_raw(Box::new(Handler { vtable: &HANDLER_VTABLE, refs: AtomicU32::new(1) }));
        let hr = ((*vt).add_global_action)(trial.controller, trial.handler.cast(), &mut trial.token);
        if hr < 0 { return Err(format!("touchpad subscription: {hr:#x}")); }
        trial.subscribed = true;
        Ok(trial)
    }
}

unsafe fn winrt_string(value: &str) -> Result<*mut c_void, String> {
    let utf16 = wide(value);
    let mut hstring = null_mut();
    let hr = WindowsCreateString(utf16.as_ptr(), (utf16.len() - 1) as u32, &mut hstring);
    if hr < 0 { Err(format!("WindowsCreateString: {hr:#x}")) } else { Ok(hstring) }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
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
    pt: Point,
    private: u32,
}

#[repr(C)]
struct OsVersion {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    service_pack: [u16; 128],
}

#[repr(C)]
struct WndClass {
    style: u32,
    proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> Lresult>,
    class_extra: i32,
    window_extra: i32,
    instance: Hinstance,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetShellWindow() -> Hwnd;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: Hinstance) -> i32;
    fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, width: i32,
        height: i32, parent: Hwnd, menu: isize, instance: Hinstance, param: *const c_void) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> Lresult;
    fn RegisterHotKey(hwnd: Hwnd, id: i32, modifiers: u32, vk: u32) -> i32;
    fn UnregisterHotKey(hwnd: Hwnd, id: i32) -> i32;
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn RegisterShellHookWindow(hwnd: Hwnd) -> i32;
    fn DeregisterShellHookWindow(hwnd: Hwnd) -> i32;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    fn TranslateMessage(msg: *const Msg) -> i32;
    fn DispatchMessageW(msg: *const Msg) -> Lresult;
    fn PostQuitMessage(code: i32);
    fn PostMessageW(hwnd: Hwnd, message: u32, wp: usize, lp: isize) -> i32;
    fn SetTimer(hwnd: Hwnd, id: usize, milliseconds: u32, callback: *const c_void) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
}

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn WindowsCreateString(source: *const u16, length: u32, result: *mut *mut c_void) -> i32;
    fn WindowsDeleteString(value: *mut c_void) -> i32;
    fn RoInitialize(init_type: u32) -> i32;
    fn RoUninitialize();
    fn RoGetActivationFactory(class: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetVersion(version: *mut OsVersion) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(root: isize, subkey: *const u16, value: *const u16, flags: u32, kind: *mut u32,
        data: *mut c_void, bytes: *mut u32) -> u32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn GetModuleHandleW(name: *const u16) -> Hinstance;
    fn GetProcAddress(module: Hinstance, name: *const u8) -> *const c_void;
    fn GetLastError() -> u32;
}

struct Key {
    name: &'static str,
    action: &'static str,
    vk: u32,
    modifiers: u32,
}

// These are actions our shell needs; registration failures keep the existing owner.
const KEYS: [Key; 35] = [
    Key { name: "Win+E", action: "file manager", vk: b'E' as u32, modifiers: MOD_WIN },
    Key { name: "Win+R", action: "Run", vk: b'R' as u32, modifiers: MOD_WIN },
    Key { name: "Win+D", action: "desktop", vk: b'D' as u32, modifiers: MOD_WIN },
    Key { name: "Win+A", action: "quick settings", vk: b'A' as u32, modifiers: MOD_WIN },
    Key { name: "Win+N", action: "notification center", vk: b'N' as u32, modifiers: MOD_WIN },
    Key { name: "Win+H", action: "dictation", vk: b'H' as u32, modifiers: MOD_WIN },
    Key { name: "Win+V", action: "clipboard history", vk: b'V' as u32, modifiers: MOD_WIN },
    Key { name: "Win+.", action: "emoji", vk: 0xbe, modifiers: MOD_WIN },
    Key { name: "Win+Space", action: "input language", vk: 0x20, modifiers: MOD_WIN },
    Key { name: "Win+X", action: "quick menu", vk: b'X' as u32, modifiers: MOD_WIN },
    Key { name: "Win+B", action: "notification area focus", vk: b'B' as u32, modifiers: MOD_WIN },
    Key { name: "Win+C", action: "assistant", vk: b'C' as u32, modifiers: MOD_WIN },
    Key { name: "Win+F", action: "search", vk: b'F' as u32, modifiers: MOD_WIN },
    Key { name: "Win+J", action: "device panel", vk: b'J' as u32, modifiers: MOD_WIN },
    Key { name: "Win+P", action: "project", vk: b'P' as u32, modifiers: MOD_WIN },
    Key { name: "Win+K", action: "cast", vk: b'K' as u32, modifiers: MOD_WIN },
    Key { name: "Win+I", action: "settings", vk: b'I' as u32, modifiers: MOD_WIN },
    Key { name: "Win+Z", action: "snap layouts", vk: b'Z' as u32, modifiers: MOD_WIN },
    Key { name: "Win+;", action: "emoji", vk: 0xba, modifiers: MOD_WIN },
    Key { name: "Win+Q", action: "search", vk: b'Q' as u32, modifiers: MOD_WIN },
    Key { name: "Win+S", action: "search", vk: b'S' as u32, modifiers: MOD_WIN },
    Key { name: "Win+W", action: "widgets", vk: b'W' as u32, modifiers: MOD_WIN },
    Key { name: "Win+Tab", action: "task view", vk: 0x09, modifiers: MOD_WIN },
    Key { name: "Win+Left", action: "arrange left", vk: 0x25, modifiers: MOD_WIN },
    Key { name: "Win+Right", action: "arrange right", vk: 0x27, modifiers: MOD_WIN },
    Key { name: "Win+Up", action: "arrange up", vk: 0x26, modifiers: MOD_WIN },
    Key { name: "Win+Down", action: "arrange down", vk: 0x28, modifiers: MOD_WIN },
    Key { name: "Ctrl+Win+D", action: "new desktop", vk: b'D' as u32, modifiers: MOD_WIN | MOD_CONTROL },
    Key { name: "Ctrl+Win+F4", action: "close desktop", vk: 0x73, modifiers: MOD_WIN | MOD_CONTROL },
    Key { name: "Ctrl+Win+Left", action: "previous desktop", vk: 0x25, modifiers: MOD_WIN | MOD_CONTROL },
    Key { name: "Ctrl+Win+Right", action: "next desktop", vk: 0x27, modifiers: MOD_WIN | MOD_CONTROL },
    Key { name: "Win+Shift+S", action: "screen capture", vk: b'S' as u32, modifiers: MOD_WIN | MOD_SHIFT },
    Key { name: "Win+Alt+R", action: "screen recording", vk: b'R' as u32, modifiers: MOD_WIN | MOD_ALT },
    Key { name: "Win+G", action: "game bar", vk: b'G' as u32, modifiers: MOD_WIN },
    Key { name: "PrtSc", action: "screen capture", vk: 0x2c, modifiers: 0 },
];

static SHELL_HOOK_MESSAGE: AtomicU32 = AtomicU32::new(0);
static PRIVATE_HOOK_BUILD: AtomicU32 = AtomicU32::new(0);

fn action(id: usize) {
    if id == ACTION_START {
        println!("Start");
    } else if let Some(key) = KEYS.get(id) {
        if key.name == "Win+V" { let _ = super::textinput::request_clipboard(); }
        else if key.name == "Win+." || key.name == "Win+;" {
            if let Err(error) = super::textinput::request_view(2) { eprintln!("emoji: {error}"); }
        }
        else if key.name == "Win+H" {
            if let Err(error) = super::textinput::request_view(4) { eprintln!("dictation: {error}"); }
        }
        else { println!("{}", key.action); }
    }
}

unsafe extern "system" fn window_proc(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> Lresult {
    if super::textinput::handle_message(msg, wp, lp) { return 0; }
    if msg == WM_TIMER && wp == 1 { super::textinput::dismiss_menu(); PostQuitMessage(0); return 0; }
    if msg == WM_SYSCOMMAND && wp & 0xfff0 == SC_TASKLIST {
        action(ACTION_START);
        return 0;
    }
    let shell_hook = SHELL_HOOK_MESSAGE.load(Ordering::Relaxed);
    if shell_hook != 0 && msg == shell_hook && wp == HSHELL_TASKMAN {
        action(ACTION_START);
        return 0;
    }
    if shell_hook != 0 && msg == shell_hook && wp == SHELLHOOK_INPUT_LANGUAGE && crate::known_build(PRIVATE_HOOK_BUILD.load(Ordering::Relaxed)) {
        if lp == 8 { action(8); }
        else if matches!(lp, 10 | 12 | 14) { println!("input language variant {lp}"); }
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn shell_owner() -> (Hwnd, u32) {
    unsafe {
        let hwnd = GetShellWindow();
        let mut pid = 0;
        if hwnd != 0 {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        (hwnd, pid)
    }
}

fn report() {
    let (hwnd, pid) = shell_owner();
    println!("shell window: {}; owner PID: {pid}", if hwnd == 0 { "absent" } else { "present" });
    println!("private input ABI: {}", if os_build().is_some_and(crate::known_build) { "verified build" } else { "unknown build" });
    unsafe {
        let mut input_app = [0u16; 260];
        let mut bytes = std::mem::size_of_val(&input_app) as u32;
        let key = wide("SOFTWARE\\Microsoft\\Input");
        let name = wide("InputAppId");
        let present = RegGetValueW(0x8000_0002usize as isize, key.as_ptr(), name.as_ptr(), 2, null_mut(),
            input_app.as_mut_ptr().cast(), &mut bytes) == 0;
        println!("InputApp ID registry override: {}", if present { "present" } else { "absent or unavailable" });
    }
    println!("{} candidate chords; 'probe' checks temporary availability", KEYS.len());
}

struct Trial {
    hwnd: Hwnd,
    instance: Hinstance,
    class_name: Vec<u16>,
    registered: [bool; KEYS.len()],
    shell_hook: bool,
    timer: bool,
    keyboard: Option<super::textinput::KeyboardEvents>,
}

impl Drop for Trial {
    fn drop(&mut self) {
        unsafe {
            self.keyboard.take();
            super::textinput::unbind_window(self.hwnd);
            if self.timer { KillTimer(self.hwnd, 1); }
            if self.timer { KillTimer(self.hwnd, 3); }
            for (id, yes) in self.registered.iter().enumerate() {
                if *yes { UnregisterHotKey(self.hwnd, id as i32); }
            }
            if self.shell_hook { DeregisterShellHookWindow(self.hwnd); }
            SHELL_HOOK_MESSAGE.store(0, Ordering::Relaxed);
            PRIVATE_HOOK_BUILD.store(0, Ordering::Relaxed);
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class_name.as_ptr(), self.instance);
        }
    }
}

static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// The input part of `serve`: the clipboard history (Win+V), and what the input methods ask of the shell.
pub fn host() -> Result<(), String> { serve(0, false) }
/// It looks again whether it has to end.
pub fn wake() { let hwnd = WINDOW.load(Ordering::Acquire); if hwnd != 0 { unsafe { PostMessageW(hwnd, 0, 0, 0) }; } }

fn serve(seconds: u32, probe: bool) -> Result<(), String> {
    unsafe {
        let (shell, owner) = shell_owner();
        if !probe && shell != 0 && owner != GetCurrentProcessId() {
            return Err("serve requires an empty desktop or this process's shell window".into());
        }
        let instance = GetModuleHandleW(null());
        if instance == 0 { return Err(format!("GetModuleHandleW: {}", GetLastError())); }
        let class_name = wide("RustyShellInputTrial");
        let class = WndClass { style: 0, proc: Some(window_proc), class_extra: 0, window_extra: 0, instance, icon: 0,
            cursor: 0, background: 0, menu_name: null(), class_name: class_name.as_ptr() };
        if RegisterClassW(&class) == 0 { return Err(format!("RegisterClassW: {}", GetLastError())); }
        let hwnd = CreateWindowExW(0, class_name.as_ptr(), class_name.as_ptr(), 0, 0, 0, 0, 0, 0, 0, instance, null());
        if hwnd == 0 {
            let err = GetLastError();
            UnregisterClassW(class_name.as_ptr(), instance);
            return Err(format!("CreateWindowExW: {err}"));
        }
        let mut trial = Trial { hwnd, instance, class_name, registered: [false; KEYS.len()], shell_hook: false, timer: false,
            keyboard: None };
        super::textinput::bind_window(hwnd);
        if !probe && shell == 0 {
            let user32 = GetModuleHandleW(wide("user32.dll").as_ptr());
            let address = if user32 != 0 { GetProcAddress(user32, b"SetShellWindow\0".as_ptr()) } else { null() };
            if address.is_null() { return Err("SetShellWindow export is absent".into()); }
            let set_shell: unsafe extern "system" fn(Hwnd) -> i32 = std::mem::transmute(address);
            if set_shell(hwnd) == 0 || GetShellWindow() != hwnd { return Err("SetShellWindow refused registration".into()); }
        }
        let message = RegisterWindowMessageW(wide("SHELLHOOK").as_ptr());
        // (beside Rusty Explorer, the Win key and the language are its own)
        let together = crate::serve::together();
        if !probe && !together && message != 0 && RegisterShellHookWindow(hwnd) != 0 {
            SHELL_HOOK_MESSAGE.store(message, Ordering::Relaxed);
            trial.shell_hook = true;
            let mut version: OsVersion = zeroed();
            version.size = std::mem::size_of::<OsVersion>() as u32;
            if RtlGetVersion(&mut version) == 0 && crate::known_build(version.build) {
                PRIVATE_HOOK_BUILD.store(version.build, Ordering::Relaxed);
            }
        }
        for (id, key) in KEYS.iter().enumerate() {
            if together && key.name != "Win+V" { continue; }
            if key.name == "Win+P" {
                println!("Win+P: Winlogon display-switch route");
                continue;
            }
            if key.name == "Win+Space" {
                println!("Win+Space: shell-hook language route");
                continue;
            }
            if matches!(key.name, "Win+Left" | "Win+Right" | "Win+Up" | "Win+Down") {
                println!("{}: window-manager arrangement callout", key.name);
                continue;
            }
            if RegisterHotKey(hwnd, id as i32, key.modifiers | MOD_NOREPEAT, key.vk) != 0 {
                trial.registered[id] = true;
                if probe { println!("{}: free", key.name); }
            } else {
                let error = GetLastError();
                let status = match error {
                    ERROR_HOTKEY_ALREADY_REGISTERED => "taken",
                    ERROR_INVALID_HOTKEY => "reserved or invalid",
                    _ => "unavailable",
                };
                println!("{}: {status} ({error})", key.name);
            }
        }
        if probe { return Ok(()); }
        trial.keyboard = match super::textinput::start_keyboard_events() {
            Ok(events) => Some(events),
            Err(error) if together => { eprintln!("keyboard events: {error}"); None }
            Err(error) => return Err(error),
        };
        // (nothing uses the gestures yet: taking them would only turn off what Windows does with them)
        let _gestures = match if together { Err("left to Windows".to_string()) } else { start_gestures() } {
            Ok(receiver) => { println!("touchpad global actions subscribed"); Some(receiver) }
            Err(error) => { println!("touchpad global actions unavailable: {error}"); None }
        };
        WINDOW.store(hwnd, Ordering::Release);
        if !together && SetTimer(hwnd, 1, seconds * 1000, null()) == 0 { return Err(format!("SetTimer: {}", GetLastError())); }
        if SetTimer(hwnd, 3, 1000, null()) == 0 { return Err(format!("SetTimer input health: {}", GetLastError())); }
        trial.timer = true;
        let mut msg: Msg = zeroed();
        loop {
            let status = GetMessageW(&mut msg, 0, 0, 0);
            if status == -1 { return Err(format!("GetMessageW: {}", GetLastError())); }
            if status == 0 || crate::serve::stopping() || (msg.hwnd == hwnd && msg.message == WM_TIMER && msg.wparam == 1) { break; }
            if msg.hwnd == hwnd && msg.message == WM_HOTKEY {
                action(msg.wparam);
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => { report(); Ok(()) }
        [arg] if arg == "probe" => serve(0, true),
        [arg, flag, value] if arg == "serve" && flag == "--seconds" => {
            let seconds = value.parse::<u32>().map_err(|_| "seconds must be a number".to_string())?;
            if !(1..=3600).contains(&seconds) { return Err("seconds must be 1..3600".into()); }
            serve(seconds, false)
        }
        _ => Err("input [probe | serve --seconds 1..3600]".into()),
    }
}
