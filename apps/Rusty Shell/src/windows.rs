//! Virtual desktop model and a build-gated foreign-window cloak trial.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::c_void;
use std::mem::zeroed;
use std::ptr::null;

type Hwnd = isize;
type Hmonitor = isize;
type Bool = i32;

const DWMWA_CLOAK: u32 = 13;
const DWMWA_CLOAKED: u32 = 14;
const WM_CLOSE: u32 = 0x0010;
const WM_TIMER: u32 = 0x0113;
const SM_CMONITORS: i32 = 80;
const WS_OVERLAPPEDWINDOW: u32 = 0x00cf0000;
const SW_SHOW: i32 = 5;
const MONITOR_DEFAULTTONEAREST: u32 = 2;
const WCA_CLOAK: u32 = 17;
const GW_OWNER: u32 = 4;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: u32 = 0x80;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const PROCESS_SYNCHRONIZE: u32 = 0x0010_0000;
const HANDLE_FLAG_INHERIT: u32 = 1;
const INFINITE: u32 = 0xffff_ffff;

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
struct WcaData {
    attribute: u32,
    data: *const c_void,
    size: usize,
}

#[repr(C)]
struct StartupInfo {
    size: u32,
    reserved: *mut u16,
    desktop: *mut u16,
    title: *mut u16,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    x_chars: u32,
    y_chars: u32,
    fill: u32,
    flags: u32,
    show: u16,
    reserved2_size: u16,
    reserved2: *mut u8,
    stdin: isize,
    stdout: isize,
    stderr: isize,
}

#[repr(C)]
struct ProcessInfo {
    process: isize,
    thread: isize,
    pid: u32,
    tid: u32,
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
    fn EnumWindows(callback: unsafe extern "system" fn(Hwnd, isize) -> Bool, param: isize) -> Bool;
    fn GetSystemMetrics(index: i32) -> i32;
    fn IsWindowVisible(hwnd: Hwnd) -> Bool;
    fn RegisterClassW(class: *const WndClass) -> u16;
    fn UnregisterClassW(name: *const u16, instance: isize) -> Bool;
    fn CreateWindowExW(
        ex: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: isize,
        instance: isize,
        param: *const c_void,
    ) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> Bool;
    fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    fn ShowWindow(hwnd: Hwnd, command: i32) -> Bool;
    fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, first: u32, last: u32) -> Bool;
    fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, first: u32, last: u32, remove: u32) -> Bool;
    fn TranslateMessage(msg: *const Msg) -> Bool;
    fn DispatchMessageW(msg: *const Msg) -> isize;
    fn PostQuitMessage(exit_code: i32);
    fn SetTimer(hwnd: Hwnd, id: usize, delay_ms: u32, callback: Option<unsafe extern "system" fn(Hwnd, u32, usize, u32)>) -> usize;
    fn KillTimer(hwnd: Hwnd, id: usize) -> Bool;
    fn MonitorFromWindow(hwnd: Hwnd, flags: u32) -> Hmonitor;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn GetShellWindow() -> Hwnd;
    fn SetShellWindow(hwnd: Hwnd) -> Bool;
    fn GetWindow(hwnd: Hwnd, command: u32) -> Hwnd;
    fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetCurrentProcessId() -> u32;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn GetModuleFileNameW(module: isize, path: *mut u16, size: u32) -> u32;
    fn OpenProcess(access: u32, inherit: Bool, pid: u32) -> isize;
    fn SetHandleInformation(handle: isize, mask: u32, flags: u32) -> Bool;
    fn CloseHandle(handle: isize) -> Bool;
    fn WaitForSingleObject(handle: isize, millis: u32) -> u32;
    fn CreateProcessW(
        app: *const u16,
        command: *mut u16,
        process_attrs: *const c_void,
        thread_attrs: *const c_void,
        inherit: Bool,
        flags: u32,
        environment: *const c_void,
        directory: *const u16,
        startup: *const StartupInfo,
        info: *mut ProcessInfo,
    ) -> Bool;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetVersion(version: *mut OsVersion) -> i32;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    fn DwmGetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *mut c_void, size: u32) -> i32;
    fn DwmSetWindowAttribute(hwnd: Hwnd, attribute: u32, value: *const c_void, size: u32) -> i32;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Placement {
    Desktop(u64),
    All,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub monitor: isize,
    pub placement: Placement,
    pub owner: Option<isize>,
}

#[derive(Default)]
pub struct Desktops {
    next_id: u64,
    desktops: Vec<u64>,
    active: BTreeMap<isize, u64>,
    windows: BTreeMap<isize, Window>,
}

impl Desktops {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_desktop(&mut self) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.desktops.push(id);
        id
    }

    pub fn set_active(&mut self, monitor: isize, desktop: u64) -> Result<(), String> {
        if !self.desktops.contains(&desktop) {
            return Err("unknown desktop".into());
        }
        self.active.insert(monitor, desktop);
        Ok(())
    }

    pub fn put(&mut self, hwnd: isize, window: Window) -> Result<(), String> {
        if let Placement::Desktop(id) = window.placement {
            if !self.desktops.contains(&id) {
                return Err("unknown desktop".into());
            }
        }
        if !self.active.contains_key(&window.monitor) {
            return Err("unknown monitor".into());
        }
        self.windows.insert(hwnd, window);
        Ok(())
    }

    pub fn move_to(&mut self, hwnd: isize, desktop: u64) -> Result<(), String> {
        if !self.desktops.contains(&desktop) {
            return Err("unknown desktop".into());
        }
        let Some(window) = self.windows.get_mut(&hwnd) else {
            return Err("unknown window".into());
        };
        window.placement = Placement::Desktop(desktop);
        Ok(())
    }

    pub fn pin(&mut self, hwnd: isize) -> Result<(), String> {
        let Some(window) = self.windows.get_mut(&hwnd) else {
            return Err("unknown window".into());
        };
        window.placement = Placement::All;
        Ok(())
    }

    pub fn remove(&mut self, hwnd: isize) {
        self.windows.remove(&hwnd);
    }

    pub fn visible(&self, hwnd: isize) -> bool {
        let mut current = hwnd;
        let mut visited = BTreeSet::new();
        loop {
            if !visited.insert(current) {
                return false;
            }
            let Some(w) = self.windows.get(&current) else {
                return false;
            };
            if let Some(owner) = w.owner {
                if self.windows.contains_key(&owner) {
                    current = owner;
                    continue;
                }
            }
            return match w.placement {
                Placement::All => true,
                Placement::Desktop(id) => self.active.get(&w.monitor) == Some(&id),
            };
        }
    }

    pub fn windows(&self) -> impl Iterator<Item = (&isize, &Window)> {
        self.windows.iter()
    }
}

struct OwnedWindows(Vec<Hwnd>);

impl Drop for OwnedWindows {
    fn drop(&mut self) {
        for &hwnd in &self.0 {
            let show: Bool = 0;
            unsafe {
                DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &show as *const _ as *const c_void, 4);
            }
        }
        for &hwnd in self.0.iter().rev() {
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    }
}

fn cloak_own(hwnd: Hwnd, hidden: bool) -> Result<(), String> {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    if pid != unsafe { GetCurrentProcessId() } {
        return Err("refusing to cloak a foreign window".into());
    }
    let value: Bool = if hidden { 1 } else { 0 };
    let hr = unsafe { DwmSetWindowAttribute(hwnd, DWMWA_CLOAK, &value as *const _ as *const c_void, 4) };
    if hr < 0 {
        return Err(format!("DwmSetWindowAttribute failed: 0x{:08x}", hr as u32));
    }
    Ok(())
}

unsafe extern "system" fn window_proc(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize {
    if message == WM_CLOSE {
        PostQuitMessage(0); // The message loop owns teardown.
        return 0;
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

unsafe extern "system" fn count_window(hwnd: Hwnd, param: isize) -> Bool {
    let counts = &mut *(param as *mut [u32; 3]);
    counts[0] += 1;
    if IsWindowVisible(hwnd) != 0 {
        counts[1] += 1;
    }
    let mut reason = 0u32;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut reason as *mut _ as *mut c_void, 4) >= 0 && reason != 0 {
        counts[2] += 1;
    }
    1
}

fn inspect() -> Result<(), String> {
    let mut counts = [0u32; 3];
    if unsafe { EnumWindows(count_window, &mut counts as *mut _ as isize) } == 0 {
        return Err("EnumWindows failed".into());
    }
    println!(
        "monitors: {}; enumerated top-level windows: {}; visible: {}; DWM cloaked: {}",
        unsafe { GetSystemMetrics(SM_CMONITORS) },
        counts[0],
        counts[1],
        counts[2]
    );
    Ok(())
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

type AcquireIam = unsafe extern "system" fn(*mut u64) -> Bool;
/// Takes the key itself, not its address.
type EnableIam = unsafe extern "system" fn(u64, Bool) -> Bool;
type SetWca = unsafe extern "system" fn(Hwnd, *const WcaData) -> Bool;

struct ShellRights {
    hwnd: Hwnd,
    class: Vec<u16>,
    instance: isize,
    key: u64,
    enable: EnableIam,
    wca: SetWca,
    changed: Vec<(Hwnd, u32)>,
}

impl Drop for ShellRights {
    fn drop(&mut self) {
        for &(hwnd, pid) in self.changed.iter().rev() {
            if window_pid(hwnd) == pid {
                let _ = cloak(self.wca, hwnd, false);
            }
        }
        unsafe {
            (self.enable)(self.key, 0);
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), self.instance);
        }
    }
}

fn build_check() -> Result<(), String> {
    let mut v: OsVersion = unsafe { zeroed() };
    v.size = std::mem::size_of::<OsVersion>() as u32;
    let result = unsafe { RtlGetVersion(&mut v) };
    if result < 0 || v.major != 10 || !crate::known_build(v.build) {
        return Err(format!(
            "foreign-window trial requires Windows build 26200 (found {}.{}, status 0x{:08x})",
            v.major, v.build, result as u32
        ));
    }
    Ok(())
}

fn resolve<T: Copy>(name: &[u8]) -> Result<T, String> {
    let user32 = unsafe { GetModuleHandleW(wide("user32.dll").as_ptr()) };
    if user32 == 0 {
        return Err("user32.dll is unavailable".into());
    }
    let p = unsafe { GetProcAddress(user32, name.as_ptr()) };
    if p.is_null() {
        return Err(format!("user32 export {:?} is unavailable", name));
    }
    if std::mem::size_of::<T>() != std::mem::size_of::<*const c_void>() {
        return Err("export type has wrong size".into());
    }
    Ok(unsafe { std::mem::transmute_copy(&p) })
}

fn resolve_ordinal<T: Copy>(ordinal: u16) -> Result<T, String> {
    let user32 = unsafe { GetModuleHandleW(wide("user32.dll").as_ptr()) };
    if user32 == 0 {
        return Err("user32.dll is unavailable".into());
    }
    let p = unsafe { GetProcAddress(user32, ordinal as usize as *const u8) };
    if p.is_null() || std::mem::size_of::<T>() != std::mem::size_of::<*const c_void>() {
        return Err(format!("user32 ordinal {} is unavailable", ordinal));
    }
    Ok(unsafe { std::mem::transmute_copy(&p) })
}

fn window_pid(hwnd: Hwnd) -> u32 {
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    pid
}

fn cloak(set: SetWca, hwnd: Hwnd, hidden: bool) -> Result<(), String> {
    let value: Bool = i32::from(hidden);
    let data = WcaData {
        attribute: WCA_CLOAK,
        data: &value as *const _ as *const c_void,
        size: std::mem::size_of::<Bool>(),
    };
    if unsafe { set(hwnd, &data) } == 0 {
        return Err(format!("SetWindowCompositionAttribute failed for HWND 0x{:x}", hwnd));
    }
    Ok(())
}

fn shell_rights() -> Result<ShellRights, String> {
    build_check()?;
    if unsafe { GetShellWindow() } != 0 {
        return Err("another process owns the shell window; stop it in the VM before serve".into());
    }
    let acquire: AcquireIam = resolve_ordinal(2509)?;
    let enable: EnableIam = resolve_ordinal(2510)?;
    let wca: SetWca = resolve(b"SetWindowCompositionAttribute\0")?;
    let class = wide("RustyShellWindowsTrial");
    let instance = unsafe { GetModuleHandleW(null()) };
    let wc = WndClass {
        style: 0,
        proc: Some(window_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: 0,
        cursor: 0,
        background: 0,
        menu_name: null(),
        class_name: class.as_ptr(),
    };
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err("RegisterClassW failed".into());
    }
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            wide("Rusty shell trial").as_ptr(),
            0,
            0,
            0,
            1,
            1,
            0,
            0,
            instance,
            null(),
        )
    };
    if hwnd == 0 {
        unsafe {
            UnregisterClassW(class.as_ptr(), instance);
        }
        return Err("CreateWindowExW failed".into());
    }
    if unsafe { SetShellWindow(hwnd) } == 0 || unsafe { GetShellWindow() } != hwnd {
        unsafe {
            DestroyWindow(hwnd);
            UnregisterClassW(class.as_ptr(), instance);
        }
        return Err("SetShellWindow refused registration".into());
    }
    let mut rights = ShellRights {
        hwnd,
        class,
        instance,
        key: 0,
        enable,
        wca,
        changed: Vec::new(),
    };
    if unsafe { acquire(&mut rights.key) } == 0 || rights.key == 0 {
        return Err("NtUserAcquireIAMKey refused: shell registration or key unavailable".into());
    }
    if unsafe { (rights.enable)(rights.key, 1) } == 0 {
        return Err("EnableIAMAccess refused the shell key".into());
    }
    Ok(rights)
}

unsafe extern "system" fn candidate_window(hwnd: Hwnd, param: isize) -> Bool {
    let list = &mut *(param as *mut Vec<(Hwnd, u32, Hmonitor)>);
    if list.len() >= 64 || IsWindowVisible(hwnd) == 0 || hwnd == GetShellWindow() || GetWindow(hwnd, GW_OWNER) != 0 {
        return 1;
    }
    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    if ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0 {
        return 1;
    }
    let pid = window_pid(hwnd);
    if pid == 0 || pid == GetCurrentProcessId() {
        return 1;
    }
    let mut reason = 0u32;
    if DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut reason as *mut _ as *mut c_void, 4) < 0 || reason != 0 {
        return 1;
    }
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if monitor != 0 {
        list.push((hwnd, pid, monitor));
    }
    1
}

fn candidates() -> Result<Vec<(Hwnd, u32, Hmonitor)>, String> {
    let mut list = Vec::new();
    if unsafe { EnumWindows(candidate_window, &mut list as *mut _ as isize) } == 0 {
        return Err("EnumWindows failed".into());
    }
    Ok(list)
}

fn watcher(list: &[(Hwnd, u32, Hmonitor)]) -> Result<(), String> {
    let parent = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, GetCurrentProcessId()) };
    if parent == 0 {
        return Err("OpenProcess for recovery failed".into());
    }
    let result = watcher_with_handle(parent, list);
    unsafe {
        SetHandleInformation(parent, HANDLE_FLAG_INHERIT, 0);
        CloseHandle(parent);
    }
    result
}

fn watcher_with_handle(parent: isize, list: &[(Hwnd, u32, Hmonitor)]) -> Result<(), String> {
    if unsafe { SetHandleInformation(parent, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err("could not pass process handle to recovery".into());
    }
    let mut path = vec![0u16; 32768];
    let n = unsafe { GetModuleFileNameW(0, path.as_mut_ptr(), path.len() as u32) } as usize;
    if n == 0 || n >= path.len() {
        return Err("could not find recovery executable".into());
    }
    path.truncate(n);
    let exe = String::from_utf16(&path).map_err(|_| "invalid executable path")?;
    let mut command = format!("\"{}\" windows watch {}", exe, parent as usize);
    for &(hwnd, pid, _) in list {
        command.push_str(&format!(" {} {}", hwnd as usize, pid));
    }
    let mut cmd = wide(&command);
    let mut si: StartupInfo = unsafe { zeroed() };
    si.size = std::mem::size_of::<StartupInfo>() as u32;
    let mut pi: ProcessInfo = unsafe { zeroed() };
    if unsafe { CreateProcessW(path.as_ptr(), cmd.as_mut_ptr(), null(), null(), 1, 0, null(), null(), &si, &mut pi) } == 0 {
        return Err("could not start recovery process".into());
    }
    unsafe {
        CloseHandle(pi.thread);
        CloseHandle(pi.process);
    }
    Ok(())
}

fn recover(args: &[String]) -> Result<(), String> {
    build_check()?;
    if args.len() < 3 || args.len() % 2 == 0 {
        return Err("invalid recovery arguments".into());
    }
    let parent = args[0].parse::<usize>().map_err(|_| "invalid process handle")? as isize;
    let mut pairs = Vec::new();
    for pair in args[1..].chunks_exact(2) {
        let hwnd = pair[0].parse::<usize>().map_err(|_| "invalid HWND")? as isize;
        let pid = pair[1].parse::<u32>().map_err(|_| "invalid PID")?;
        pairs.push((hwnd, pid));
    }
    if unsafe { WaitForSingleObject(parent, INFINITE) } != 0 {
        unsafe {
            CloseHandle(parent);
        }
        return Err("recovery wait failed".into());
    }
    unsafe {
        CloseHandle(parent);
    }
    let mut pending = Vec::new();
    for &(hwnd, pid) in &pairs {
        if window_pid(hwnd) != pid {
            continue;
        }
        let mut reason = 0u32;
        if unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut reason as *mut _ as *mut c_void, 4) } >= 0 && reason & 2 != 0 {
            pending.push((hwnd, pid));
        }
    }
    if pending.is_empty() {
        return Ok(());
    }
    let rights = shell_rights()?;
    let mut failed = 0;
    for &(hwnd, pid) in &pending {
        if window_pid(hwnd) == pid && cloak(rights.wca, hwnd, false).is_err() {
            failed += 1;
        }
    }
    if failed != 0 {
        return Err(format!("recovery could not uncloak {} windows", failed));
    }
    Ok(())
}

fn serve(seconds: u32) -> Result<(), String> {
    if seconds == 0 || seconds > 300 {
        return Err("--seconds must be 1..300".into());
    }
    let mut rights = shell_rights()?;
    let list = candidates()?;
    if !list.is_empty() {
        watcher(&list)?;
    }
    let mut model = Desktops::new();
    let first = model.add_desktop();
    let second = model.add_desktop();
    for &(_, _, monitor) in &list {
        model.set_active(monitor, first)?;
    }
    for (i, &(hwnd, _, monitor)) in list.iter().enumerate() {
        model.put(
            hwnd,
            Window {
                monitor,
                owner: None,
                placement: Placement::Desktop(if i % 2 == 0 { first } else { second }),
            },
        )?;
    }
    println!(
        "VM trial: {} ordinary foreign windows, two desktops, {} seconds",
        list.len(),
        seconds
    );
    for tick in 0..seconds {
        if tick == seconds / 2 {
            if let Some(&(hwnd, _, _)) = list.first() {
                model.move_to(hwnd, second)?;
                println!("moved the first tracked window to desktop 2");
            }
        }
        for &(hwnd, pid, monitor) in &list {
            if window_pid(hwnd) != pid {
                continue;
            }
            model.set_active(monitor, if tick % 2 == 0 { first } else { second })?;
            let hide = !model.visible(hwnd);
            if hide && !rights.changed.iter().any(|&(h, p)| h == hwnd && p == pid) {
                rights.changed.push((hwnd, pid));
            }
            cloak(rights.wca, hwnd, hide)?;
        }
        // The shell window is ours: who sends it a message waits for the answer.
        for _ in 0..50 {
            let mut msg: Msg = unsafe { zeroed() };
            while unsafe { PeekMessageW(&mut msg, 0, 0, 0, 1) } != 0 {
                unsafe {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    Ok(())
}

fn demo() -> Result<(), String> {
    let class_name = wide("RustyShellVirtualDesktopTrial");
    let instance = unsafe { GetModuleHandleW(null()) };
    let class = WndClass {
        style: 0,
        proc: Some(window_proc),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: 0,
        cursor: 0,
        background: 0,
        menu_name: null(),
        class_name: class_name.as_ptr(),
    };
    if unsafe { RegisterClassW(&class) } == 0 {
        return Err("RegisterClassW failed".into());
    }
    let result = demo_registered(&class_name, instance);
    unsafe {
        UnregisterClassW(class_name.as_ptr(), instance);
    }
    result
}

fn demo_registered(class_name: &[u16], instance: isize) -> Result<(), String> {
    let mut owned = OwnedWindows(Vec::new());
    for (i, title) in ["Desktop 1", "Desktop 2", "On all desktops"].iter().enumerate() {
        let title = wide(title);
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW,
                100 + i as i32 * 70,
                100 + i as i32 * 70,
                420,
                240,
                0,
                0,
                instance,
                null(),
            )
        };
        if hwnd == 0 {
            return Err("CreateWindowExW failed".into());
        }
        owned.0.push(hwnd);
        unsafe {
            ShowWindow(hwnd, SW_SHOW);
        }
    }
    let monitor = unsafe { MonitorFromWindow(owned.0[0], MONITOR_DEFAULTTONEAREST) };
    if monitor == 0 {
        return Err("MonitorFromWindow failed".into());
    }
    let mut model = Desktops::new();
    let first = model.add_desktop();
    let second = model.add_desktop();
    model.set_active(monitor, first)?;
    for (hwnd, placement) in owned
        .0
        .iter()
        .copied()
        .zip([Placement::Desktop(first), Placement::Desktop(second), Placement::All])
    {
        model.put(
            hwnd,
            Window {
                monitor,
                placement,
                owner: None,
            },
        )?;
    }
    for (&hwnd, _) in model.windows() {
        cloak_own(hwnd, !model.visible(hwnd))?;
    }
    if unsafe { SetTimer(owned.0[0], 1, 1500, None) } == 0 {
        return Err("SetTimer failed".into());
    }
    println!("trial: two desktops and one pinned window; switching six times");
    let mut tick = 0;
    loop {
        let mut msg: Msg = unsafe { zeroed() };
        let status = unsafe { GetMessageW(&mut msg, 0, 0, 0) };
        if status < 0 {
            return Err("GetMessageW failed".into());
        }
        if status == 0 || msg.message == WM_CLOSE {
            break;
        }
        if msg.hwnd == owned.0[0] && msg.message == WM_TIMER && msg.wparam == 1 {
            tick += 1;
            if tick == 6 {
                break;
            }
            model.set_active(monitor, if tick % 2 == 0 { first } else { second })?;
            for (&hwnd, _) in model.windows() {
                cloak_own(hwnd, !model.visible(hwnd))?;
            }
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unsafe {
        KillTimer(owned.0[0], 1);
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    match args {
        [] => inspect(),
        [flag] if flag == "--demo" => demo(),
        [command, flag, seconds] if command == "serve" && flag == "--seconds" => serve(seconds.parse().map_err(|_| "invalid seconds")?),
        [command, rest @ ..] if command == "watch" => recover(rest),
        _ => Err("usage: rusty-shell windows [--demo | serve --seconds <1..300>]".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Desktops, Placement, Window};

    #[test]
    fn visibility_follows_monitor_owner_and_pin() {
        let mut m = Desktops::new();
        let a = m.add_desktop();
        let b = m.add_desktop();
        m.set_active(10, a).unwrap();
        m.set_active(20, b).unwrap();
        m.put(
            1,
            Window {
                monitor: 10,
                placement: Placement::Desktop(a),
                owner: None,
            },
        )
        .unwrap();
        m.put(
            2,
            Window {
                monitor: 10,
                placement: Placement::Desktop(b),
                owner: Some(1),
            },
        )
        .unwrap();
        m.put(
            3,
            Window {
                monitor: 20,
                placement: Placement::Desktop(b),
                owner: None,
            },
        )
        .unwrap();
        m.put(
            4,
            Window {
                monitor: 10,
                placement: Placement::All,
                owner: None,
            },
        )
        .unwrap();
        assert!(m.visible(1) && m.visible(2) && m.visible(3) && m.visible(4));
        m.set_active(10, b).unwrap();
        assert!(!m.visible(1) && !m.visible(2) && m.visible(3) && m.visible(4));
        m.move_to(1, b).unwrap();
        assert!(m.visible(1) && m.visible(2));
        m.pin(1).unwrap();
        m.set_active(10, a).unwrap();
        assert!(m.visible(1) && m.visible(2));
        m.remove(1);
        assert!(!m.visible(1) && !m.visible(2));
        assert!(m.move_to(3, 99).is_err());
    }
}
