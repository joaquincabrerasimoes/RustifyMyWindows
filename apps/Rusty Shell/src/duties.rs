//! Sign-in inventory, AppBar routing, and temporary folder automation.
#[path = "folderlist.rs"]
mod folderlist;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

type Hwnd = isize;
type Hkey = isize;
const HKCU: Hkey = 0x8000_0001u32 as i32 as isize;
const HKLM: Hkey = 0x8000_0002u32 as i32 as isize;
const KEY_READ: u32 = 0x20019;
const KEY_WOW64_32KEY: u32 = 0x0200;

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegOpenKeyExW(key: Hkey, path: *const u16, options: u32, access: u32, out: *mut Hkey) -> i32;
    fn RegEnumValueW(key: Hkey, index: u32, name: *mut u16, len: *mut u32, reserved: *mut u32,
        kind: *mut u32, data: *mut u8, data_len: *mut u32) -> i32;
    fn RegQueryValueExW(key: Hkey, name: *const u16, reserved: *mut u32, kind: *mut u32,
        data: *mut u8, data_len: *mut u32) -> i32;
    fn RegEnumKeyExW(key: Hkey, index: u32, name: *mut u16, len: *mut u32, reserved: *mut u32,
        class: *mut u16, class_len: *mut u32, written: *mut c_void) -> i32;
    fn RegCloseKey(key: Hkey) -> i32;
    fn RegCreateKeyExW(key: Hkey, path: *const u16, reserved: u32, class: *const u16, options: u32, access: u32,
        security: *mut c_void, out: *mut Hkey, disposition: *mut u32) -> i32;
    fn RegDeleteValueW(key: Hkey, name: *const u16) -> i32;
    fn RegDeleteKeyW(key: Hkey, path: *const u16) -> i32;
    fn RegSetValueExW(key: Hkey, name: *const u16, reserved: u32, kind: u32, data: *const u8, size: u32) -> i32;
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: isize, out: *mut *mut u16) -> i32;
    fn ShellExecuteExW(info: *mut ShellExecuteInfo) -> i32;
    fn IsUserAnAdmin() -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoTaskMemFree(ptr: *mut c_void);
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn IsWindow(hwnd: Hwnd) -> i32;
    fn PostMessageW(hwnd: Hwnd, msg: u32, wp: usize, lp: isize) -> i32;
    fn GetSystemMetrics(index: i32) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
    fn GetCurrentProcessId() -> u32;
    fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    fn ExpandEnvironmentStringsW(source: *const u16, out: *mut u16, size: u32) -> u32;
    fn CreateProcessW(application: *const u16, command: *mut u16, process: *mut c_void, thread: *mut c_void,
        inherit: i32, flags: u32, environment: *mut c_void, directory: *const u16,
        startup: *const StartupInfo, info: *mut ProcessInfo) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> i32;
}
#[link(name = "pdh", kind = "raw-dylib")]
extern "system" {
    fn PdhOpenQueryW(source: *const u16, data: usize, query: *mut isize) -> u32;
    fn PdhAddEnglishCounterW(query: isize, path: *const u16, data: usize, counter: *mut isize) -> u32;
    fn PdhCollectQueryData(query: isize) -> u32;
    fn PdhGetFormattedCounterValue(counter: isize, format: u32, kind: *mut u32, value: *mut PdhValue) -> u32;
    fn PdhCloseQuery(query: isize) -> u32;
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTime { low: u32, high: u32 }
impl FileTime { fn ticks(self) -> u64 { u64::from(self.low) | (u64::from(self.high) << 32) } }
#[repr(C)]
#[derive(Default)]
struct PdhValue { status: u32, padding: u32, value: f64 }

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    fn RtlGetVersion(info: *mut OsVersion) -> i32;
}

#[repr(C)]
struct OsVersion { size: u32, major: u32, minor: u32, build: u32, platform: u32, name: [u16; 128] }
fn known_packet_build() -> bool {
    let mut version = OsVersion { size: std::mem::size_of::<OsVersion>() as u32, major: 0, minor: 0,
        build: 0, platform: 0, name: [0; 128] };
    let status = unsafe { RtlGetVersion(&mut version) };
    status == 0 && version.major == 10 && crate::known_build(version.build)
        && cfg!(target_pointer_width = "64")
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid(u32, u16, u16, [u8; 8]);
const STARTUP: Guid = Guid(0xb97d20bb, 0xf46a, 0x4c97, [0xba, 0x10, 0x5e, 0x36, 0x08, 0x43, 0x08, 0x54]);
const COMMON_STARTUP: Guid = Guid(0x82a5ea35, 0xd9cd, 0x47c5, [0x96, 0x29, 0xe1, 0x5d, 0x2f, 0x71, 0x4e, 0x6e]);

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain([0]).collect() }

struct Key(Hkey);
impl Drop for Key { fn drop(&mut self) { unsafe { RegCloseKey(self.0); } } }
fn open(root: Hkey, path: &str, access: u32) -> Option<Key> {
    let mut key = 0;
    (unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, access, &mut key) } == 0).then_some(Key(key))
}
fn names(root: Hkey, path: &str, access: u32) -> Vec<String> {
    let Some(key) = open(root, path, access) else { return Vec::new() };
    let mut result = Vec::new();
    for index in 0..65536 {
        let mut name = [0u16; 16384];
        let mut len = name.len() as u32;
        let status = unsafe { RegEnumValueW(key.0, index, name.as_mut_ptr(), &mut len, null_mut(), null_mut(), null_mut(), null_mut()) };
        if status == 259 { break; }
        if status != 0 { break; }
        result.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    result
}
fn subkey_count(root: Hkey, path: &str, access: u32) -> usize {
    let Some(key) = open(root, path, access) else { return 0 };
    let mut count = 0;
    for index in 0..65536 {
        let mut name = [0u16; 256];
        let mut len = name.len() as u32;
        let status = unsafe { RegEnumKeyExW(key.0, index, name.as_mut_ptr(), &mut len, null_mut(),
            null_mut(), null_mut(), null_mut()) };
        if status != 0 { break; }
        count += 1;
    }
    count
}
fn enabled(root: Hkey, sub: &str, name: &str) -> bool {
    let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{sub}");
    let Some(key) = open(root, &path, KEY_READ) else { return true };
    let mut len = 0u32;
    let key_name = wide(name);
    if unsafe { RegQueryValueExW(key.0, key_name.as_ptr(), null_mut(), null_mut(), null_mut(), &mut len) } != 0 || len < 4 || len > 1024 {
        return true;
    }
    let mut data = vec![0u8; len as usize];
    let mut kind = 0u32;
    let status = unsafe { RegQueryValueExW(key.0, key_name.as_ptr(), null_mut(), &mut kind, data.as_mut_ptr(), &mut len) };
    status != 0 || kind != 3 || len < 4 || u32::from_le_bytes(data[..4].try_into().unwrap()) & 1 == 0
}
fn folder(id: &Guid) -> Option<std::path::PathBuf> {
    let mut ptr = null_mut();
    if unsafe { SHGetKnownFolderPath(id, 0, 0, &mut ptr) } < 0 || ptr.is_null() { return None; }
    let mut len = 0;
    while len < 32768 && unsafe { *ptr.add(len) } != 0 { len += 1; }
    if len == 32768 { unsafe { CoTaskMemFree(ptr.cast()); } return None; }
    let result = std::path::PathBuf::from(String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) }));
    unsafe { CoTaskMemFree(ptr.cast()); }
    Some(result)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { MachineOnce, UserOnce, MachineRun, MachineRun32, UserRun, UserStartup, CommonStartup }
const KINDS: [Kind; 7] = [Kind::MachineOnce, Kind::UserOnce, Kind::MachineRun, Kind::MachineRun32,
    Kind::UserRun, Kind::UserStartup, Kind::CommonStartup];
#[derive(Clone)]
struct Candidate { kind: Kind, approved: bool, safe_mode_once: bool }
#[derive(Clone, Copy)]
struct State { first_shell_in_session: bool, safe_mode: bool, is_admin: bool }
fn decide(items: &[Candidate], state: State) -> Vec<Kind> {
    if !state.first_shell_in_session { return Vec::new(); }
    items.iter().filter(|x| x.approved
        && (!state.safe_mode || (matches!(x.kind, Kind::MachineOnce | Kind::UserOnce) && x.safe_mode_once))
        && (x.kind != Kind::MachineOnce || state.is_admin)).map(|x| x.kind).collect()
}
fn inventory() -> Vec<Candidate> {
    let base = r"Software\Microsoft\Windows\CurrentVersion";
    let mut out = Vec::new();
    for (root, key, access, sub, kind) in [
        (HKLM, "RunOnce", KEY_READ, "RunOnce", Kind::MachineOnce),
        (HKCU, "RunOnce", KEY_READ, "RunOnce", Kind::UserOnce),
        (HKLM, "Run", KEY_READ, "Run", Kind::MachineRun),
        (HKLM, "Run", KEY_READ | KEY_WOW64_32KEY, "Run32", Kind::MachineRun32),
        (HKCU, "Run", KEY_READ, "Run", Kind::UserRun),
    ] {
        for name in names(root, &format!(r"{base}\{key}"), access) {
            let safe_mode_once = matches!(kind, Kind::MachineOnce | Kind::UserOnce) && name.starts_with('*');
            out.push(Candidate { kind, approved: enabled(HKCU, sub, &name) && enabled(HKLM, sub, &name), safe_mode_once });
        }
    }
    for (id, kind) in [(&STARTUP, Kind::UserStartup), (&COMMON_STARTUP, Kind::CommonStartup)] {
        if let Some(path) = folder(id) {
            if let Ok(dir) = std::fs::read_dir(path) {
                for entry in dir.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.eq_ignore_ascii_case("desktop.ini") { continue; }
                    out.push(Candidate { kind, approved: enabled(HKCU, "StartupFolder", &name)
                        && enabled(HKLM, "StartupFolder", &name), safe_mode_once: false });
                }
            }
        }
    }
    out
}

#[link(name = "combase", kind = "raw-dylib")]
extern "system" {
    fn RoInitialize(kind: u32) -> i32;
    fn RoUninitialize();
    fn RoActivateInstance(name: isize, out: *mut *mut c_void) -> i32;
    fn WindowsCreateString(source: *const u16, len: u32, out: *mut isize) -> i32;
    fn WindowsDeleteString(value: isize) -> i32;
    fn RoGetActivationFactory(name: isize, iid: *const Guid, out: *mut *mut c_void) -> i32;
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn Sleep(ms: u32);
}

const STARTUP_TASK_STATICS: Guid = Guid(0x9a3392ce, 0xbb67, 0x4d5d, [0xa1, 0x30, 0x59, 0xb6, 0xca, 0x9e, 0xe5, 0xa3]);
const ASYNC_INFO: Guid = Guid(0x00000036, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);

#[repr(C)]
struct UnknownVt {
    query: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}
struct Com(*mut c_void);
impl Drop for Com {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { let vt = &**(self.0 as *const *const UnknownVt); ((*vt).release)(self.0); }
        }
    }
}
impl Com {
    unsafe fn query(&self, id: &Guid) -> Result<Com, String> {
        let vt = &**(self.0 as *const *const UnknownVt);
        let mut out = null_mut();
        let hr = ((*vt).query)(self.0, id, &mut out);
        if hr < 0 || out.is_null() { Err(format!("QueryInterface: {hr:#x}")) } else { Ok(Com(out)) }
    }
}

#[repr(C)]
struct StartupStaticsVt {
    base: UnknownVt,
    get_iids: usize,
    get_name: usize,
    get_trust: usize,
    activate: usize,
    get_enabled: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct AsyncInfoVt {
    base: UnknownVt,
    get_iids: usize,
    get_name: usize,
    get_trust: usize,
    get_id: usize,
    get_status: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
    get_error: usize,
    cancel: usize,
    close: usize,
}
#[repr(C)]
struct AsyncTasksVt {
    base: UnknownVt,
    get_iids: usize,
    get_name: usize,
    get_trust: usize,
    put_completed: usize,
    get_completed: usize,
    get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32,
}
#[repr(C)]
struct TaskVectorVt {
    base: UnknownVt,
    get_iids: usize,
    get_name: usize,
    get_trust: usize,
    get_at: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32,
    get_size: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
}

#[repr(C)]
struct StartupInfo {
    size: u32, reserved: *mut u16, desktop: *mut u16, title: *mut u16, x: u32, y: u32, width: u32,
    height: u32, x_count: u32, y_count: u32, fill: u32, flags: u32, show: u16, reserved2: u16,
    reserved2_ptr: *mut u8, input: isize, output: isize, error: isize,
}
#[repr(C)]
struct ProcessInfo { process: isize, thread: isize, pid: u32, tid: u32 }
#[repr(C)]
struct ShellExecuteInfo {
    size: u32, mask: u32, hwnd: isize, verb: *const u16, file: *const u16, params: *const u16,
    directory: *const u16, show: i32, instance: isize, pidl: *mut c_void, class: *const u16,
    class_key: isize, hotkey: u32, icon: isize, process: isize,
}
const _: [(); 112] = [(); std::mem::size_of::<ShellExecuteInfo>()];

fn expanded(value: &str) -> Result<String, String> {
    let source = wide(value);
    let needed = unsafe { ExpandEnvironmentStringsW(source.as_ptr(), null_mut(), 0) };
    if needed == 0 || needed > 32768 { return Err("environment expansion failed".into()); }
    let mut out = vec![0u16; needed as usize];
    let written = unsafe { ExpandEnvironmentStringsW(source.as_ptr(), out.as_mut_ptr(), needed) };
    if written == 0 || written > needed { return Err("environment expansion changed size".into()); }
    Ok(String::from_utf16_lossy(&out[..written as usize - 1]))
}
fn start_command(command: &str) -> Result<(), String> {
    let expanded = expanded(command)?;
    let (file, rest) = split_command(&expanded);
    if file.is_empty() { return Err("empty startup command".into()); }
    let mut line = wide(&format!("\"{file}\" {rest}"));
    let application = wide(&file);
    let startup = StartupInfo { size: std::mem::size_of::<StartupInfo>() as u32, reserved: null_mut(), desktop: null_mut(),
        title: null_mut(), x: 0, y: 0, width: 0, height: 0, x_count: 0, y_count: 0, fill: 0, flags: 0, show: 0,
        reserved2: 0, reserved2_ptr: null_mut(), input: 0, output: 0, error: 0 };
    let mut info = ProcessInfo { process: 0, thread: 0, pid: 0, tid: 0 };
    let ok = unsafe { CreateProcessW(application.as_ptr(), line.as_mut_ptr(), null_mut(), null_mut(), 0, 0, null_mut(),
        std::ptr::null(), &startup, &mut info) };
    if ok == 0 { return open_command(&expanded); }
    unsafe { CloseHandle(info.thread); CloseHandle(info.process); }
    Ok(())
}
/// What CreateProcessW can't start: documents, App Paths names and programs that ask for administrator rights.
fn open_command(command: &str) -> Result<(), String> {
    let (file, rest) = split_command(command);
    if file.is_empty() { return Err("empty startup command".into()); }
    let (file, rest) = (wide(&file), wide(&rest));
    let mut info = ShellExecuteInfo { size: std::mem::size_of::<ShellExecuteInfo>() as u32, mask: 0x40, hwnd: 0,
        verb: std::ptr::null(), file: file.as_ptr(), params: rest.as_ptr(), directory: std::ptr::null(),
        show: 1, instance: 0, pidl: null_mut(), class: std::ptr::null(), class_key: 0, hotkey: 0, icon: 0, process: 0 };
    if unsafe { ShellExecuteExW(&mut info) } == 0 { return Err("ShellExecuteExW failed".into()); }
    if info.process != 0 { unsafe { CloseHandle(info.process); } }
    Ok(())
}
/// The program and its arguments. Without quotes, the first part up to a blank that is a file is the program.
fn split_command(command: &str) -> (String, String) {
    let command = command.trim();
    if let Some(quoted) = command.strip_prefix('"') {
        if let Some((file, rest)) = quoted.split_once('"') { return (file.into(), rest.trim().into()); }
        return (String::new(), command.into());
    }
    let ends = command.char_indices().filter(|(_, ch)| ch.is_whitespace()).map(|(index, _)| index).chain([command.len()]);
    for end in ends {
        let (file, rest) = (&command[..end], command[end..].trim());
        if std::path::Path::new(file).is_file() { return (file.into(), rest.into()); }
        let with_exe = format!("{file}.exe");
        if file.contains('\\') && std::path::Path::new(&with_exe).is_file() { return (with_exe, rest.into()); }
    }
    match command.find(char::is_whitespace) {
        Some(index) => (command[..index].into(), command[index..].trim().into()),
        None => (command.into(), String::new()),
    }
}
/// One entry that can't start must not keep the others from starting; its name isn't printed.
fn started(index: usize, result: Result<(), String>) -> usize {
    match result {
        Ok(()) => 1,
        Err(error) => { eprintln!("startup entry #{index} failed: {error}"); 0 }
    }
}

fn values(root: Hkey, path: &str, access: u32) -> Result<Vec<(String, String)>, String> {
    let mut handle = 0;
    let code = unsafe { RegOpenKeyExW(root, wide(path).as_ptr(), 0, access, &mut handle) };
    if code == 2 { return Ok(Vec::new()); }
    if code != 0 { return Err(format!("RegOpenKeyExW: {code}")); }
    let key = Key(handle);
    let mut out = Vec::new();
    for index in 0..65536 {
        let mut name = [0u16; 16384];
        let mut data = [0u8; 65536];
        let mut name_len = name.len() as u32;
        let mut data_len = data.len() as u32;
        let mut kind = 0u32;
        let code = unsafe { RegEnumValueW(key.0, index, name.as_mut_ptr(), &mut name_len, null_mut(), &mut kind,
            data.as_mut_ptr(), &mut data_len) };
        if code == 259 { break; }
        if code != 0 { return Err(format!("RegEnumValueW: {code}")); }
        if kind != 1 && kind != 2 { continue; }
        if data_len % 2 != 0 { return Err("odd UTF-16 registry value".into()); }
        let words: Vec<u16> = data[..data_len as usize].chunks_exact(2).map(|pair| u16::from_le_bytes([pair[0], pair[1]])).collect();
        let end = words.iter().position(|&c| c == 0).unwrap_or(words.len());
        out.push((String::from_utf16_lossy(&name[..name_len as usize]), String::from_utf16_lossy(&words[..end])));
    }
    Ok(out)
}
fn dword(root: Hkey, path: &str, name: &str) -> Option<u32> {
    let key = open(root, path, KEY_READ)?;
    let mut value = 0u32;
    let mut kind = 0u32;
    let mut size = 4u32;
    let status = unsafe { RegQueryValueExW(key.0, wide(name).as_ptr(), null_mut(), &mut kind,
        (&mut value as *mut u32).cast(), &mut size) };
    (status == 0 && kind == 4 && size == 4).then_some(value)
}
fn policy_blocks(name: &str) -> bool {
    let path = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    dword(HKCU, path, name).is_some_and(|v| v != 0) || dword(HKLM, path, name).is_some_and(|v| v != 0)
}
fn old_run_load() -> Result<usize, String> {
    if !known_packet_build() { return Err("legacy startup restriction needs Windows build 26200 x64".into()); }
    if unsafe { GetSystemMetrics(67) } != 0 { return Ok(0); }
    let module = unsafe { GetModuleHandleW(wide("shell32.dll").as_ptr()) };
    if module == 0 { return Err("shell32.dll unavailable".into()); }
    let export = unsafe { GetProcAddress(module, 100usize as *const u8) };
    if export.is_null() { return Err("shell restriction export unavailable".into()); }
    let restricted: unsafe extern "system" fn(u32) -> i32 = unsafe { std::mem::transmute(export) };
    if unsafe { restricted(0x4000_0047) } != 0 { return Ok(0); }
    let path = r"Software\Microsoft\Windows NT\CurrentVersion\Windows";
    let entries = values(HKCU, path, KEY_READ)?;
    let mut count = 0;
    for key in ["Load", "Run"] {
        if let Some((_, line)) = entries.iter().find(|(name, _)| name.eq_ignore_ascii_case(key)) {
            let mut part = String::new();
            let mut quoted = false;
            for ch in line.chars().chain([',']) {
                if ch == '"' { quoted = !quoted; }
                if !quoted && (ch == ',' || ch.is_whitespace()) {
                    if !part.trim().is_empty() { count += started(count, start_command(part.trim())); }
                    part.clear();
                } else { part.push(ch); }
            }
        }
    }
    Ok(count)
}
fn startup_delay() {
    let path = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize";
    let ms = dword(HKCU, path, "StartupDelayInMSec").unwrap_or(10_000).min(3_600_000);
    if ms != 0 { unsafe { Sleep(ms); } }
}
fn wait_for_idle() {
    let path = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize";
    if dword(HKCU, path, "WaitforIdleState") == Some(0) { return; }
    let mut query = 0isize;
    let mut counter = 0isize;
    let disk = unsafe {
        PdhOpenQueryW(std::ptr::null(), 0, &mut query) == 0 &&
            PdhAddEnglishCounterW(query, wide(r"\PhysicalDisk(_Total)\Disk Bytes/sec").as_ptr(), 0, &mut counter) == 0
    };
    if disk { unsafe { PdhCollectQueryData(query); } }
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut idle_seconds = 0;
    let mut previous = None;
    while Instant::now() < deadline {
        unsafe { Sleep(1000); }
        let (mut idle, mut kernel, mut user) = (FileTime::default(), FileTime::default(), FileTime::default());
        if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 { break; }
        let total = kernel.ticks().saturating_add(user.ticks());
        let cpu_idle = previous.map(|(old_idle, old_total): (u64, u64)| {
            let elapsed = total.saturating_sub(old_total);
            elapsed != 0 && idle.ticks().saturating_sub(old_idle).saturating_mul(100) / elapsed >= 90
        }).unwrap_or(false);
        previous = Some((idle.ticks(), total));
        let disk_idle = if disk {
            let mut value = PdhValue::default();
            unsafe { PdhCollectQueryData(query) == 0 &&
                PdhGetFormattedCounterValue(counter, 0x200, null_mut(), &mut value) == 0 &&
                value.status == 0 && value.value < 1_048_576.0 }
        } else { true };
        if cpu_idle && disk_idle { idle_seconds += 1; } else { idle_seconds = 0; }
        if idle_seconds >= 2 { break; }
    }
    if query != 0 { unsafe { PdhCloseQuery(query); } }
}
fn session_path() -> Result<String, String> {
    let mut id = 0u32;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut id) } == 0 { return Err("ProcessIdToSessionId failed".into()); }
    Ok(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{id}"))
}
fn marked(base: &str, name: &str) -> bool { open(HKCU, &format!(r"{base}\{name}"), KEY_READ).is_some() }
fn mark(base: &str, name: &str) -> Result<(), String> {
    let mut key = 0;
    let code = unsafe { RegCreateKeyExW(HKCU, wide(&format!(r"{base}\{name}")).as_ptr(), 0, std::ptr::null(),
        1, 0x20006, null_mut(), &mut key, null_mut()) };
    if code != 0 { return Err(format!("mark {name}: {code}")); }
    unsafe { RegCloseKey(key); }
    Ok(())
}
fn run_full_key(root: Hkey, path: &str, access: u32, approved_sub: &str, once: bool) -> Result<usize, String> {
    let entries = values(root, &path, access)?;
    let mut count = 0;
    for (index, (name, command)) in entries.into_iter().enumerate() {
        if !once && !(enabled(HKCU, approved_sub, &name) && enabled(HKLM, approved_sub, &name)) { continue; }
        if once && unsafe { GetSystemMetrics(67) } != 0 && !name.starts_with('*') { continue; }
        if once {
            let delay_delete = name.trim_start_matches('*').starts_with('!');
            let Some(key) = open(root, &path, access | 2) else { return Err("RunOnce key is not writable".into()); };
            if !delay_delete {
                let code = unsafe { RegDeleteValueW(key.0, wide(&name).as_ptr()) };
                if code != 0 { return Err(format!("RunOnce delete: {code}")); }
            }
            count += started(index, start_command(&command));
            if delay_delete {
                let code = unsafe { RegDeleteValueW(key.0, wide(&name).as_ptr()) };
                if code != 0 { return Err(format!("RunOnce delete: {code}")); }
            }
        } else { count += started(index, start_command(&command)); }
    }
    Ok(count)
}
fn run_key(root: Hkey, sub: &str, access: u32, once: bool) -> Result<usize, String> {
    let path = format!(r"Software\Microsoft\Windows\CurrentVersion\{sub}");
    let approved = if access & KEY_WOW64_32KEY != 0 { "Run32" } else { sub };
    run_full_key(root, &path, access, approved, once)
}
fn policy_run(root: Hkey) -> Result<usize, String> {
    run_full_key(root, r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer\Run", KEY_READ, "Run", false)
}

fn machine_run_once() -> Result<usize, String> {
    if unsafe { IsUserAnAdmin() } == 0 { return Ok(0); }
    let mut system = [0u16; 32768];
    let length = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) };
    if length == 0 || length as usize >= system.len() { return Err("GetSystemDirectoryW failed".into()); }
    let executable = format!(r"{}\runonce.exe", String::from_utf16_lossy(&system[..length as usize]));
    let executable_w = wide(&executable);
    let mut command = wide(&format!("\"{executable}\" /Explorer"));
    let startup = StartupInfo { size: std::mem::size_of::<StartupInfo>() as u32, reserved: null_mut(), desktop: null_mut(),
        title: null_mut(), x: 0, y: 0, width: 0, height: 0, x_count: 0, y_count: 0, fill: 0, flags: 0, show: 0,
        reserved2: 0, reserved2_ptr: null_mut(), input: 0, output: 0, error: 0 };
    let mut info = ProcessInfo { process: 0, thread: 0, pid: 0, tid: 0 };
    if unsafe { CreateProcessW(executable_w.as_ptr(), command.as_mut_ptr(), null_mut(), null_mut(), 0, 0, null_mut(),
        std::ptr::null(), &startup, &mut info) } == 0 { return Err("runonce.exe /Explorer failed to start".into()); }
    let waited = unsafe { WaitForSingleObject(info.process, 600_000) };
    unsafe { CloseHandle(info.thread); CloseHandle(info.process); }
    if waited != 0 { return Err(format!("runonce.exe did not finish: {waited}")); }
    Ok(1)
}
fn run_startup_folder(id: &Guid) -> Result<usize, String> {
    let Some(dir) = folder(id) else { return Err("Startup known folder unavailable".into()); };
    let entries = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;
    let mut count = 0;
    for (index, entry) in entries.enumerate() {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.eq_ignore_ascii_case("desktop.ini")
            || !(enabled(HKCU, "StartupFolder", &name) && enabled(HKLM, "StartupFolder", &name)) { continue; }
        let file = wide(&entry.path().to_string_lossy());
        let directory = wide(&dir.to_string_lossy());
        let mut info = ShellExecuteInfo { size: std::mem::size_of::<ShellExecuteInfo>() as u32, mask: 0x40, hwnd: 0,
            verb: std::ptr::null(), file: file.as_ptr(), params: std::ptr::null(), directory: directory.as_ptr(),
            show: 1, instance: 0, pidl: null_mut(), class: std::ptr::null(), class_key: 0, hotkey: 0, icon: 0, process: 0 };
        let launched = unsafe { ShellExecuteExW(&mut info) } != 0;
        if info.process != 0 { unsafe { CloseHandle(info.process); } }
        count += started(index, if launched { Ok(()) } else { Err("ShellExecuteExW failed".into()) });
    }
    Ok(count)
}

#[repr(C)]
struct StartupActivatorVt {
    base: UnknownVt, get_iids: usize, get_name: usize, get_trust: usize,
    activate: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> i32,
}
const STARTUP_ACTIVATOR: Guid = Guid(0x104ba70f, 0x4eed, 0x4a8e, [0xa5, 0xb5, 0xcf, 0x4a, 0x5b, 0x86, 0xc2, 0x18]);
fn packaged_activate() -> Result<usize, String> {
    if !known_packet_build() { return Err("packaged startup needs Windows build 26200 x64".into()); }
    unsafe {
        let init = RoInitialize(1);
        if init < 0 { return Err(format!("RoInitialize: {init:#x}")); }
        struct Uninit;
        impl Drop for Uninit { fn drop(&mut self) { unsafe { RoUninitialize(); } } }
        let _uninit = Uninit;
        let make_string = |name: &str| -> Result<isize, String> {
            let utf16: Vec<u16> = name.encode_utf16().collect();
            let mut value = 0isize;
            let hr = WindowsCreateString(utf16.as_ptr(), utf16.len() as u32, &mut value);
            if hr < 0 { Err(format!("WindowsCreateString: {hr:#x}")) } else { Ok(value) }
        };
        struct HString(isize);
        impl Drop for HString { fn drop(&mut self) { unsafe { WindowsDeleteString(self.0); } } }
        let name = HString(make_string("Windows.ApplicationModel.Internal.StartupTaskInternal")?);
        let mut factory = null_mut();
        let hr = RoGetActivationFactory(name.0, &STARTUP_TASK_STATICS, &mut factory);
        if hr < 0 || factory.is_null() { return Err(format!("StartupTaskInternal factory: {hr:#x}")); }
        let factory = Com(factory);
        let vt = &**(factory.0 as *const *const StartupStaticsVt);
        let mut operation = null_mut();
        let hr = ((*vt).get_enabled)(factory.0, &mut operation);
        if hr < 0 || operation.is_null() { return Err(format!("GetEnabledUserStartupTasksAsync: {hr:#x}")); }
        let operation = Com(operation);
        let info = operation.query(&ASYNC_INFO)?;
        let vt = &**(info.0 as *const *const AsyncInfoVt);
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let mut status = 0;
            let hr = ((*vt).get_status)(info.0, &mut status);
            if hr < 0 { return Err(format!("startup task status: {hr:#x}")); }
            if status == 1 { break; }
            if status != 0 { return Err(format!("startup task status: {status}")); }
            if Instant::now() >= deadline { return Err("startup task query timed out".into()); }
            Sleep(20);
        }
        let vt = &**(operation.0 as *const *const AsyncTasksVt);
        let mut vector = null_mut();
        let hr = ((*vt).get_results)(operation.0, &mut vector);
        if hr < 0 || vector.is_null() { return Err(format!("startup task results: {hr:#x}")); }
        let vector = Com(vector);
        let vt = &**(vector.0 as *const *const TaskVectorVt);
        let mut size = 0;
        let hr = ((*vt).get_size)(vector.0, &mut size);
        if hr < 0 { return Err(format!("startup task count: {hr:#x}")); }
        let activator_name = HString(make_string("Windows.ApplicationModel.Internal.StartupTaskActivator")?);
        let mut instance = null_mut();
        let hr = RoActivateInstance(activator_name.0, &mut instance);
        if hr < 0 || instance.is_null() { return Err(format!("StartupTaskActivator instance: {hr:#x}")); }
        let instance = Com(instance);
        let activator = instance.query(&STARTUP_ACTIVATOR)?;
        let av = &**(activator.0 as *const *const StartupActivatorVt);
        let mut count = 0;
        for index in 0..size {
            let mut task = null_mut();
            let hr = ((*vt).get_at)(vector.0, index, &mut task);
            if hr < 0 || task.is_null() { eprintln!("startup task {index}: {hr:#x}"); continue; }
            let task = Com(task);
            let mut pid = 0;
            let hr = ((*av).activate)(activator.0, task.0, &mut pid);
            count += started(index as usize, if hr < 0 { Err(format!("activate startup task: {hr:#x}")) } else { Ok(()) });
        }
        Ok(count)
    }
}
#[repr(C)]
struct ActivationStaticsVt {
    before_aumid: [usize; 11],
    activate_by_aumid: unsafe extern "system" fn(*mut c_void, *mut c_void, isize, isize, *mut c_void, *mut *mut c_void) -> i32,
}
fn restart_saved_apps() -> Result<usize, String> {
    let path = r"Software\Microsoft\Windows\CurrentVersion\Explorer\SavedApps";
    let apps = names(HKCU, path, KEY_READ);
    if apps.is_empty() { return Ok(0); }
    if dword(HKCU, r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", "RestartApps") == Some(0) {
        return Ok(0);
    }
    if !known_packet_build() { return Err("saved-app activation needs Windows build 26200 x64".into()); }
    let hr = unsafe { RoInitialize(0) };
    if hr < 0 { return Err(format!("RoInitialize: {hr:#x}")); }
    struct Uninit;
    impl Drop for Uninit { fn drop(&mut self) { unsafe { RoUninitialize(); } } }
    let _uninit = Uninit;
    const IID: Guid = Guid(0x193d1b8e, 0xe23f, 0x4e26, [0xb4, 0x0f, 0x3b, 0x91, 0xa9, 0x9b, 0x38, 0x3f]);
    let class_name: Vec<u16> = "Windows.ApplicationModel.Activation.Private.ApplicationActivation".encode_utf16().collect();
    let mut class = 0isize;
    let hr = unsafe { WindowsCreateString(class_name.as_ptr(), class_name.len() as u32, &mut class) };
    if hr < 0 { return Err(format!("WindowsCreateString: {hr:#x}")); }
    struct HString(isize);
    impl Drop for HString { fn drop(&mut self) { unsafe { WindowsDeleteString(self.0); } } }
    let class = HString(class);
    let mut object = null_mut();
    let hr = unsafe { RoGetActivationFactory(class.0, &IID, &mut object) };
    if hr < 0 || object.is_null() { return Err(format!("ApplicationActivation statics: {hr:#x}")); }
    let object = Com(object);
    let vt = unsafe { &**(object.0 as *const *const ActivationStaticsVt) };
    let Some(key) = open(HKCU, path, KEY_READ | 2) else { return Err("SavedApps key not writable".into()); };
    let mut count = 0;
    for (index, app) in apps.iter().enumerate() {
        let name: Vec<u16> = app.encode_utf16().collect();
        let mut aumid = 0isize;
        let created = unsafe { WindowsCreateString(name.as_ptr(), name.len() as u32, &mut aumid) };
        if created < 0 { started(index, Err(format!("saved app string: {created:#x}"))); continue; }
        let aumid = HString(aumid);
        let mut result = null_mut();
        let hr = unsafe { ((*vt).activate_by_aumid)(object.0, null_mut(), aumid.0, 0, null_mut(), &mut result) };
        if !result.is_null() { drop(Com(result)); }
        if hr < 0 { started(index, Err(format!("saved app activation: {hr:#x}"))); continue; }
        count += 1;
        let code = unsafe { RegDeleteValueW(key.0, wide(app).as_ptr()) };
        if code != 0 { return Err(format!("saved app delete: {code}")); }
    }
    Ok(count)
}
/// Called by the shell's WM_QUERYENDSESSION handler with its current UWP AUMIDs.
pub fn save_apps(ids: &[String]) -> Result<(), String> {
    let path = r"Software\Microsoft\Windows\CurrentVersion\Explorer\SavedApps";
    let code = unsafe { RegDeleteKeyW(HKCU, wide(path).as_ptr()) };
    if code != 0 && code != 2 { return Err(format!("delete SavedApps: {code}")); }
    if dword(HKCU, r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", "RestartApps") == Some(0) { return Ok(()); }
    let mut sorted: Vec<&str> = ids.iter().map(String::as_str).filter(|id| !id.is_empty()).collect();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted.is_empty() { return Ok(()); }
    let mut key = 0;
    let code = unsafe { RegCreateKeyExW(HKCU, wide(path).as_ptr(), 0, std::ptr::null(), 0, 0x20006,
        null_mut(), &mut key, null_mut()) };
    if code != 0 { return Err(format!("create SavedApps: {code}")); }
    let key = Key(key);
    for id in sorted {
        let code = unsafe { RegSetValueExW(key.0, wide(id).as_ptr(), 0, 0, std::ptr::null(), 0) };
        if code != 0 { return Err(format!("write SavedApps: {code}")); }
    }
    Ok(())
}
fn startup_run() -> Result<(), String> {
    let safe_mode = unsafe { GetSystemMetrics(67) } != 0;
    let base = session_path()?;
    if marked(&base, "RunStuffHasBeenRun") || marked(&base, "StartupHasBeenRun") {
        return Err("another shell already marked startup complete in this session".into());
    }
    let groups: [(&str, fn() -> Result<usize, String>); 10] = [
        ("RustyMachineRunOnce", || if policy_blocks("DisableLocalMachineRunOnce") { Ok(0) } else { machine_run_once() }),
        ("RustyUserRunOnce", || if policy_blocks("DisableCurrentUserRunOnce") { Ok(0) }
            else { run_key(HKCU, "RunOnce", KEY_READ, true) }),
        ("RustyOldRunLoad", old_run_load),
        ("RustyActiveSetup", active_setup),
        ("RustyMachineRun", || if policy_blocks("DisableLocalMachineRun") { Ok(0) }
            else { run_key(HKLM, "Run", KEY_READ, false) }),
        ("RustyUserRun", || if policy_blocks("DisableCurrentUserRun") { Ok(0) }
            else { run_key(HKCU, "Run", KEY_READ, false) }),
        ("RustyMachinePolicyRun", || policy_run(HKLM)),
        ("RustyUserPolicyRun", || policy_run(HKCU)),
        ("RustyPackaged", packaged_activate),
        ("RustyMachineRun32", || run_key(HKLM, "Run", KEY_READ | KEY_WOW64_32KEY, false)),
    ];
    for (index, (name, run)) in groups.into_iter().enumerate() {
        if safe_mode && index > 1 { continue; }
        if index == 4 { startup_delay(); wait_for_idle(); }
        if marked(&base, name) { continue; }
        let count = run()?;
        mark(&base, name)?;
        println!("{name}: {count} started");
    }
    if safe_mode { return Ok(()); }
    mark(&base, "RunStuffHasBeenRun")?;
    for (name, id) in [("RustyUserStartup", &STARTUP), ("RustyCommonStartup", &COMMON_STARTUP)] {
        if marked(&base, name) { continue; }
        let count = run_startup_folder(id)?;
        mark(&base, name)?;
        println!("{name}: {count} started");
    }
    println!("RustySavedApps: {} restarted", restart_saved_apps()?);
    mark(&base, "StartupHasBeenRun")?;
    Ok(())
}
fn active_setup() -> Result<usize, String> {
    if !known_packet_build() { return Err("Active Setup needs Windows build 26200 x64".into()); }
    let module = unsafe { GetModuleHandleW(wide("shell32.dll").as_ptr()) };
    if module == 0 { return Err("shell32.dll unavailable".into()); }
    let proc = unsafe { GetProcAddress(module, 885usize as *const u8) };
    if proc.is_null() { return Err("RunInstallUninstallStubs export unavailable".into()); }
    let call: unsafe extern "system" fn(*const u16) = unsafe { std::mem::transmute(proc) };
    unsafe { call(std::ptr::null()); }
    Ok(0)
}

fn packaged_count() -> Result<u32, String> {
    if !known_packet_build() { return Err("private startup-task interface requires Windows build 26200 x64".into()); }
    unsafe {
        let init = RoInitialize(1);
        if init < 0 { return Err(format!("RoInitialize: {init:#x}")); }
        struct Uninit;
        impl Drop for Uninit { fn drop(&mut self) { unsafe { RoUninitialize(); } } }
        let _uninit = Uninit;
        let name: Vec<u16> = "Windows.ApplicationModel.Internal.StartupTaskInternal".encode_utf16().collect();
        let mut hstring = 0isize;
        let hr = WindowsCreateString(name.as_ptr(), name.len() as u32, &mut hstring);
        if hr < 0 { return Err(format!("WindowsCreateString: {hr:#x}")); }
        struct HString(isize);
        impl Drop for HString { fn drop(&mut self) { unsafe { WindowsDeleteString(self.0); } } }
        let name = HString(hstring);
        let mut factory = null_mut();
        let hr = RoGetActivationFactory(name.0, &STARTUP_TASK_STATICS, &mut factory);
        if hr < 0 || factory.is_null() { return Err(format!("StartupTaskInternal factory: {hr:#x}")); }
        let factory = Com(factory);
        let vt = &**(factory.0 as *const *const StartupStaticsVt);
        let mut operation = null_mut();
        let hr = ((*vt).get_enabled)(factory.0, &mut operation);
        if hr < 0 || operation.is_null() { return Err(format!("GetEnabledUserStartupTasksAsync: {hr:#x}")); }
        let operation = Com(operation);
        let info = operation.query(&ASYNC_INFO)?;
        let vt = &**(info.0 as *const *const AsyncInfoVt);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut status = 0u32;
            let hr = ((*vt).get_status)(info.0, &mut status);
            if hr < 0 { return Err(format!("startup task status: {hr:#x}")); }
            if status == 1 { break; }
            if status != 0 { return Err(format!("startup task status: {status}")); }
            if Instant::now() >= deadline { return Err("startup task query timed out".into()); }
            Sleep(20);
        }
        let vt = &**(operation.0 as *const *const AsyncTasksVt);
        let mut vector = null_mut();
        let hr = ((*vt).get_results)(operation.0, &mut vector);
        if hr < 0 || vector.is_null() { return Err(format!("startup task results: {hr:#x}")); }
        let vector = Com(vector);
        let vt = &**(vector.0 as *const *const TaskVectorVt);
        let mut count = 0;
        let hr = ((*vt).get_size)(vector.0, &mut count);
        if hr < 0 { Err(format!("startup task count: {hr:#x}")) } else { Ok(count) }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Rect { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }
impl Rect {
    fn valid(self) -> bool { self.left < self.right && self.top < self.bottom }
    fn intersects(self, b: Self) -> bool { self.left < b.right && b.left < self.right && self.top < b.bottom && b.top < self.bottom }
}
#[derive(Clone, Copy)]
pub struct Monitor { pub id: usize, pub bounds: Rect, pub work: Rect }
#[derive(Clone, Copy)]
struct Bar { hwnd: Hwnd, callback: u32, edge: u32, rect: Rect, monitor: usize, autohide: bool }
pub struct Notification { pub hwnd: Hwnd, pub message: u32, pub event: usize, pub detail: isize }
pub struct AppBarServer { monitors: Vec<Monitor>, bars: Vec<Bar>, taskbar: Hwnd, taskbar_edge: u32,
    taskbar_rect: Rect, taskbar_autohide: bool, notifications: Vec<Notification> }
const ABN_STATECHANGE: usize = 0;
const ABN_POSCHANGED: usize = 1;
const ABN_FULLSCREENAPP: usize = 2;
const ABN_WINDOWARRANGE: usize = 3;
impl AppBarServer {
    pub fn new(monitors: Vec<Monitor>, taskbar: Hwnd, edge: u32, rect: Rect) -> Self {
        Self { monitors, bars: Vec::new(), taskbar, taskbar_edge: edge, taskbar_rect: rect,
            taskbar_autohide: false, notifications: Vec::new() }
    }
    fn monitor(&self, r: Rect) -> Option<Monitor> {
        self.monitors.iter().copied().find(|m| m.bounds.intersects(r)).or_else(|| self.monitors.first().copied())
    }
    fn notify(&mut self, event: usize, detail: isize, except: Hwnd) {
        for b in &self.bars {
            if b.hwnd != except && b.callback != 0 {
                self.notifications.push(Notification { hwnd: b.hwnd, message: b.callback, event, detail });
            }
        }
    }
    pub fn take_notifications(&mut self) -> Vec<Notification> { std::mem::take(&mut self.notifications) }
    pub fn work_areas(&self) -> Vec<(usize, Rect)> {
        self.monitors.iter().map(|m| {
            let mut r = m.work;
            for b in self.bars.iter().filter(|b| b.monitor == m.id && !b.autohide) {
                match b.edge { 0 => r.left = r.left.max(b.rect.right), 1 => r.top = r.top.max(b.rect.bottom),
                    2 => r.right = r.right.min(b.rect.left), 3 => r.bottom = r.bottom.min(b.rect.top), _ => {} }
            }
            (m.id, if r.valid() { r } else { m.bounds })
        }).collect()
    }
    pub fn window_gone(&mut self, hwnd: Hwnd) {
        let old = self.bars.len();
        self.bars.retain(|b| b.hwnd != hwnd);
        if old != self.bars.len() { self.notify(ABN_POSCHANGED, 0, hwnd); }
    }
    pub fn fullscreen(&mut self, entering: bool) { self.notify(ABN_FULLSCREENAPP, entering as isize, 0); }
    pub fn arrange(&mut self, beginning: bool) { self.notify(ABN_WINDOWARRANGE, beginning as isize, 0); }
    pub fn set_taskbar_autohide(&mut self, on: bool) {
        if self.taskbar_autohide != on { self.taskbar_autohide = on; self.notify(ABN_STATECHANGE, 0, 0); }
    }
    fn process(&mut self, msg: u32, data: &mut AppBarData) -> isize {
        let hwnd = data.hwnd as i32 as isize;
        let mon = self.monitor(data.rect);
        match msg {
            0 => { // ABM_NEW
                if hwnd == 0 || self.bars.iter().any(|b| b.hwnd == hwnd) { return 0; }
                let Some(mon) = mon else { return 0 };
                self.bars.push(Bar { hwnd, callback: data.callback, edge: data.edge, rect: data.rect, monitor: mon.id, autohide: false });
                self.notify(ABN_POSCHANGED, 0, hwnd);
                1
            }
            1 => { let before = self.bars.len(); self.bars.retain(|b| b.hwnd != hwnd);
                if before != self.bars.len() { self.notify(ABN_POSCHANGED, 0, hwnd); 1 } else { 0 } }
            2 | 3 => { // ABM_QUERYPOS / ABM_SETPOS
                let Some(mon) = mon else { return 0 };
                if data.edge > 3 { return 0; }
                let r = &mut data.rect;
                r.left = r.left.max(mon.bounds.left); r.right = r.right.min(mon.bounds.right);
                r.top = r.top.max(mon.bounds.top); r.bottom = r.bottom.min(mon.bounds.bottom);
                for b in self.bars.iter().filter(|b| b.monitor == mon.id && b.hwnd != hwnd && !b.autohide) {
                    match b.edge { 0 => r.left = r.left.max(b.rect.right), 1 => r.top = r.top.max(b.rect.bottom),
                        2 => r.right = r.right.min(b.rect.left), 3 => r.bottom = r.bottom.min(b.rect.top), _ => {} }
                }
                if !r.valid() { return 0; }
                if msg == 3 {
                    let Some(b) = self.bars.iter_mut().find(|b| b.hwnd == hwnd) else { return 0 };
                    b.rect = *r; b.edge = data.edge; b.monitor = mon.id;
                    self.notify(ABN_POSCHANGED, 0, hwnd);
                }
                1
            }
            4 => (if self.taskbar_autohide { 1 } else { 0 }) | 2, // ABM_GETSTATE
            5 => { data.edge = self.taskbar_edge; data.rect = self.taskbar_rect; 1 } // ABM_GETTASKBARPOS
            6 | 9 => 1, // ABM_ACTIVATE / ABM_WINDOWPOSCHANGED
            7 | 11 => { // ABM_GETAUTOHIDEBAR / EX
                let Some(mon) = (if msg == 7 { self.monitors.first().copied() } else { mon }) else { return 0 };
                self.bars.iter().find(|b| b.monitor == mon.id && b.edge == data.edge && b.autohide)
                    .map(|b| b.hwnd).unwrap_or(if self.taskbar_autohide && data.edge == self.taskbar_edge
                        && self.monitors.first().is_some_and(|m| m.id == mon.id) { self.taskbar } else { 0 })
            }
            8 | 12 => { // ABM_SETAUTOHIDEBAR / EX
                let Some(mon) = (if msg == 8 { self.monitors.first().copied() } else { mon }) else { return 0 };
                let register = data.param != 0;
                let occupied = self.bars.iter().any(|b| b.hwnd != hwnd && b.monitor == mon.id && b.edge == data.edge && b.autohide);
                let taskbar_occupied = self.taskbar_autohide && data.edge == self.taskbar_edge
                    && self.monitors.first().is_some_and(|m| m.id == mon.id);
                if register && (occupied || taskbar_occupied) { return 0; }
                let Some(b) = self.bars.iter_mut().find(|b| b.hwnd == hwnd) else { return 0 };
                b.autohide = register; b.monitor = mon.id; b.edge = data.edge;
                self.notify(ABN_POSCHANGED, 0, hwnd);
                1
            }
            10 => { // ABM_SETSTATE: only ABS_AUTOHIDE and ABS_ALWAYSONTOP are defined
                if data.param & !3 != 0 { return 0; }
                self.set_taskbar_autohide(data.param & 1 != 0); 1
            }
            _ => 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct AppBarData { size: u32, hwnd: u32, callback: u32, edge: u32, rect: Rect, param: u64 }
fn read_u32(b: &[u8], at: usize) -> u32 { u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) }
fn read_u64(b: &[u8], at: usize) -> u64 { u64::from_le_bytes(b[at..at + 8].try_into().unwrap()) }
fn put_u32(b: &mut [u8], at: usize, x: u32) { b[at..at + 4].copy_from_slice(&x.to_le_bytes()); }
pub fn handle_packet(server: &mut AppBarServer, packet: &[u8], shared: &mut [u8]) -> isize {
    if packet.len() != 64 || shared.len() < 40 || read_u32(packet, 0) != 40 { return 0; }
    let msg = read_u32(packet, 40);
    if msg > 12 { return 0; }
    let mut data = AppBarData { size: read_u32(packet, 0), hwnd: read_u32(packet, 4), callback: read_u32(packet, 8),
        edge: read_u32(packet, 12), rect: Rect { left: read_u32(packet, 16) as i32, top: read_u32(packet, 20) as i32,
            right: read_u32(packet, 24) as i32, bottom: read_u32(packet, 28) as i32 }, param: read_u64(packet, 32) };
    let answer = server.process(msg, &mut data);
    if answer != 0 && matches!(msg, 2 | 3 | 5) {
        put_u32(shared, 12, data.edge);
        for (i, x) in [data.rect.left, data.rect.top, data.rect.right, data.rect.bottom].iter().enumerate() {
            put_u32(shared, 16 + i * 4, *x as u32);
        }
    }
    answer
}
#[repr(C)]
pub struct CopyData { pub kind: usize, pub len: u32, pub bytes: *const c_void }
type LockShared = unsafe extern "system" fn(isize, u32) -> *mut u8;
type UnlockShared = unsafe extern "system" fn(*mut u8) -> i32;

/// The taskbar's WM_COPYDATA entry; only the known wire build is accepted.
pub unsafe fn on_copydata(server: &mut AppBarServer, copy: *const CopyData) -> isize {
    if !known_packet_build() || copy.is_null() { return 0; }
    let copy = &*copy;
    if copy.kind != 0 || copy.len != 64 || copy.bytes.is_null() { return 0; }
    let packet = std::slice::from_raw_parts(copy.bytes.cast::<u8>(), 64);
    let operation = read_u32(packet, 40);
    if read_u32(packet, 0) != 40 || operation > 12 { return 0; }
    if matches!(operation, 0 | 3 | 8 | 12) && IsWindow(read_u32(packet, 4) as i32 as isize) == 0 { return 0; }
    // Explorer calls SHCORE ordinals 184 and 186 on build 26200.
    let module = GetModuleHandleW(wide("SHCORE.dll").as_ptr());
    if module == 0 { return 0; }
    let lock = GetProcAddress(module, 184usize as *const u8);
    let unlock = GetProcAddress(module, 186usize as *const u8);
    if lock.is_null() || unlock.is_null() { return 0; }
    let lock: LockShared = std::mem::transmute(lock);
    let unlock: UnlockShared = std::mem::transmute(unlock);
    let ptr = lock(read_u64(packet, 48) as isize, read_u32(packet, 56));
    if ptr.is_null() { return 0; }
    let shared = std::slice::from_raw_parts_mut(ptr, 40);
    let answer = handle_packet(server, packet, shared);
    unlock(ptr);
    answer
}
pub const TRAY_COPYDATA: [(usize, &str); 6] = [
    (0, "AppBar"),
    (1, "Shell_NotifyIcon"),
    (3, "Shell_NotifyIconGetRect"),
    (5, "JumpViewClose"),
    (6, "TaskListPrivate"),
    (7, "JumpViewEndTask"),
];
pub const TRAY_COMMANDS: [(u32, &str); 19] = [
    (0x191, "FileRun"), (0x193, "CascadeWindows"), (0x194, "TileVertically"),
    (0x195, "TileHorizontally"), (0x197, "ToggleDesktop"), (0x198, "SetTime"),
    (0x199, "Suspend"), (0x19a, "EjectPC"), (0x19b, "WindowSwitcher"),
    (0x19d, "TrayProperties"), (0x19f, "MinimizeAll"), (0x1a0, "UndoMinimizeALL"),
    (0x207, "SearchCommand"), (0x1f7, "Help"), (0x1fa, "ShutdownWindows"),
    (0x1389, "WindowsSecurity"), (0xa085, "FindFiles"), (0xa086, "FindComputer"),
    (0xa220, "RefreshMenu"),
];

pub fn tray_command_name(id: u32) -> Option<&'static str> {
    if !known_packet_build() { return None; }
    TRAY_COMMANDS.iter().find(|(value, _)| *value == id).map(|(_, name)| *name)
}

/// Routes the observed tray payload families to their owners.
pub unsafe fn dispatch_tray_copydata(
    server: &mut AppBarServer,
    copy: *const CopyData,
    on_icon: impl FnOnce(&[u8]) -> isize,
    on_icon_rect: impl FnOnce(&[u8]) -> isize,
    on_task_list: impl FnOnce(usize, &[u8]) -> isize,
) -> isize {
    if copy.is_null() { return 0; }
    let copy = &*copy;
    if !TRAY_COPYDATA.iter().any(|(kind, _)| *kind == copy.kind) { return 0; }
    if copy.kind == 0 { return on_copydata(server, copy); }
    if copy.bytes.is_null() || copy.len == 0 || copy.len > 8192 { return 0; }
    if copy.kind == 6 && copy.len != 0x410 { return 0; }
    let data = std::slice::from_raw_parts(copy.bytes.cast::<u8>(), copy.len as usize);
    match copy.kind {
        1 => on_icon(data),
        3 => on_icon_rect(data),
        5 | 6 | 7 => on_task_list(copy.kind, data),
        _ => 0,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderRequest {
    pub target: String,
    pub select: bool,
    pub separate_window: bool,
}

/// Parses Explorer-style arguments before forwarding to our file manager.
pub fn folder_request(args: &[String]) -> Option<FolderRequest> {
    let mut select = false;
    let mut separate_window = false;
    let mut target = None;
    for arg in args {
        let value = arg.trim();
        if value.eq_ignore_ascii_case("/e") || value.eq_ignore_ascii_case("/n") {
            separate_window = true;
        } else if value.eq_ignore_ascii_case("/select") || value.eq_ignore_ascii_case("/select,") {
            select = true;
        } else if value.get(..8).is_some_and(|head| head.eq_ignore_ascii_case("/select,")) {
            select = true;
            target = Some(value[8..].trim_matches('"').to_owned());
        } else if value.get(..6).is_some_and(|head| head.eq_ignore_ascii_case("/root,")) {
            target = Some(value[6..].trim_matches('"').to_owned());
        } else if !value.starts_with('/') && !value.starts_with('-') {
            target = Some(value.trim_matches('"').to_owned());
        }
    }
    target.filter(|s| !s.is_empty()).map(|target| FolderRequest { target, select, separate_window })
}
pub fn deliver_notifications(server: &mut AppBarServer) {
    for n in server.take_notifications() {
        if unsafe { IsWindow(n.hwnd) } != 0 { unsafe { PostMessageW(n.hwnd, n.message, n.event, n.detail); } }
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let embedding = args.last().is_some_and(|a| a.eq_ignore_ascii_case("-Embedding"));
    let args = if args.last().is_some_and(|a| a.eq_ignore_ascii_case("-Embedding")) {
        &args[..args.len() - 1]
    } else {
        args
    };
    if embedding && args.len() == 4 && args[0] == "folders" && args[1] == "own" {
        return folderlist::remove_orphaned_key();
    }
    if args.len() == 2 && args[0] == "startup" && args[1] == "--run" { return startup_run(); }
    if args.is_empty() || (args.len() == 1 && args[0] == "startup") {
        let items = inventory();
        let state = State { first_shell_in_session: true, safe_mode: false, is_admin: false };
        let plan = decide(&items, state);
        println!("Read-only startup inventory (assuming first shell, ordinary mode, non-admin; no commands or names shown):");
        for kind in KINDS {
            let found = items.iter().filter(|x| x.kind == kind).count();
            let eligible = plan.iter().filter(|&&x| x == kind).count();
            println!("{kind:?}: {eligible} eligible of {found} found");
        }
        match packaged_count() {
            Ok(count) => println!("Packaged: {} eligible of {count} enabled tasks found",
                if state.first_shell_in_session && !state.safe_mode { count } else { 0 }),
            Err(error) => println!("Packaged: query unavailable ({error})"),
        }
        let run_once_ex = r"Software\Microsoft\Windows\CurrentVersion\RunOnceEx";
        println!("Machine RunOnceEx: {} native-view and {} 32-bit-view subkeys found",
            subkey_count(HKLM, run_once_ex, KEY_READ), subkey_count(HKLM, run_once_ex, KEY_READ | KEY_WOW64_32KEY));
        println!("Restored apps are outside this startup inventory.");
        return Ok(());
    }
    if args.len() == 2 && args[0] == "sign-in" && args[1] == "plan" {
        for step in [
            "Prepare the desktop and tray, then announce their windows.",
            "For a new profile: request default associations and App Readiness phases from their services.",
            "Run Active Setup and RunOnce only when their one-time gates permit it.",
            "Run approved Run entries, enabled packaged startup tasks, and both Startup folders once per session.",
            "Ask the app-restoration service to resume saved apps when its policy permits.",
            "After readiness: signal shell startup and completion, publish the two logon WNF states, then notify BiPLM.",
        ] { println!("{step}"); }
        return Ok(());
    }
    if args.len() == 4 && args[0] == "folders" && (args[1] == "serve" || args[1] == "own") && args[2] == "--seconds" {
        let seconds = args[3].parse::<u32>().map_err(|_| "invalid seconds".to_string())?;
        let selected = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let launches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let opened = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let handler = folders::CountingFolders { opened: opened.clone(), selected: selected.clone(), launches: launches.clone() };
        folders::serve(seconds, std::sync::Arc::new(handler), args[1] == "own")?;
        println!("folder opens: {}", opened.load(std::sync::atomic::Ordering::Relaxed));
        println!("selection calls: {}; launch calls: {}", selected.load(std::sync::atomic::Ordering::Relaxed),
            launches.load(std::sync::atomic::Ordering::Relaxed));
        return Ok(());
    }
    Err("usage: rusty-shell duties [startup [--run] | sign-in plan | folders serve|own --seconds N]".into())
}

pub mod folders {
    use super::{wide, Guid};
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
    use std::sync::Arc;

    const CLSID_WINDOWS: Guid = Guid(0x9ba05972, 0xf6a8, 0x11cf, [0xa4, 0x42, 0, 0xa0, 0xc9, 0x0a, 0x8f, 0x39]);
    const IID_WINDOWS: Guid = Guid(0x85cb6900, 0x4d95, 0x11cf, [0x96, 0x0c, 0, 0x80, 0xc7, 0xf4, 0xee, 0x85]);
    const IID_UNKNOWN: Guid = Guid(0, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_DISPATCH: Guid = Guid(0x20400, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_WEB_APP: Guid = Guid(0x2df05, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_PROVIDER: Guid = Guid(0x6d5140c1, 0x7436, 0x11ce, [0x80, 0x34, 0, 0xaa, 0, 0x60, 0x09, 0xfa]);
    const SID_BROWSER: Guid = Guid(0x4c96be40, 0x915c, 0x11cf, [0x99, 0xd3, 0, 0xaa, 0, 0x4a, 0xe8, 0x37]);
    const IID_BROWSER: Guid = Guid(0x214e2, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_VIEW: Guid = Guid(0x214e3, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_FOLDER_VIEW: Guid = Guid(0xcde725b0, 0xccc9, 0x4519, [0x91, 0x7e, 0x32, 0x5d, 0x72, 0xfa, 0xb4, 0xce]);
    const IID_DUAL: Guid = Guid(0xe7a1af80, 0x4d96, 0x11cf, [0x96, 0x0c, 0, 0x80, 0xc7, 0xf4, 0xee, 0x85]);
    const IID_SHELL_DISPATCH2: Guid = Guid(0xa4c6892c, 0x3ba9, 0x11d2, [0x9d, 0xea, 0, 0xc0, 0x4f, 0xb1, 0x61, 0x62]);
    const E_NOINTERFACE: i32 = 0x80004002u32 as i32;
    const E_NOTIMPL: i32 = 0x80004001u32 as i32;
    const E_POINTER: i32 = 0x80004003u32 as i32;

    #[repr(C)]
    #[derive(Default)]
    struct Variant { vt: u16, reserved: [u16; 3], data: [u64; 2] }
    #[repr(C)]
    struct Msg { hwnd: isize, message: u32, wparam: usize, lparam: isize, time: u32, x: i32, y: i32, private: u32 }
    #[repr(C)]
    struct Face { vt: *const c_void, owner: *mut Server }
    struct Server {
        web: Face, dual: Face, provider: Face, browser: Face, view: Face, shell: Face,
        refs: AtomicU32, hwnd: isize, pidl: Vec<u16>, handler: Arc<dyn FolderHandler>,
    }
    pub trait FolderHandler: Send + Sync {
        fn open_folder(&self, folder: &str, hwnd: isize) -> Result<(), String>;
        fn select_name(&self, name: &str, flags: u32) -> Result<(), String>;
        fn run_program(&self, file: &str, arguments: &str, directory: Option<&str>, verb: Option<&str>, show: i32) -> Result<(), String>;
    }
    #[derive(Default)]
    pub struct CountingFolders { pub opened: Arc<AtomicUsize>, pub selected: Arc<AtomicUsize>, pub launches: Arc<AtomicUsize> }
    impl FolderHandler for CountingFolders {
        fn open_folder(&self, _folder: &str, _hwnd: isize) -> Result<(), String> {
            self.opened.fetch_add(1, Ordering::Relaxed); Ok(())
        }
        fn select_name(&self, _name: &str, _flags: u32) -> Result<(), String> {
            self.selected.fetch_add(1, Ordering::Relaxed); Ok(())
        }
        fn run_program(&self, _file: &str, _arguments: &str, _directory: Option<&str>, _verb: Option<&str>,
            _show: i32) -> Result<(), String> {
            self.launches.fetch_add(1, Ordering::Relaxed); Ok(())
        }
    }
    #[repr(C)]
    struct Unknown {
        query: unsafe extern "system" fn(*mut Face, *const Guid, *mut *mut c_void) -> i32,
        add: unsafe extern "system" fn(*mut Face) -> u32,
        release: unsafe extern "system" fn(*mut Face) -> u32,
    }
    #[repr(C)]
    struct Dispatch {
        base: Unknown,
        count: unsafe extern "system" fn(*mut Face, *mut u32) -> i32,
        info: unsafe extern "system" fn(*mut Face, u32, u32, *mut *mut c_void) -> i32,
        ids: unsafe extern "system" fn(*mut Face, *const Guid, *const *const u16, u32, u32, *mut i32) -> i32,
        invoke: unsafe extern "system" fn(*mut Face, i32, *const Guid, u32, u16, *mut c_void, *mut Variant, *mut c_void, *mut u32) -> i32,
    }
    #[repr(C)]
    struct Web {
        dispatch: Dispatch,
        before_document: [unsafe extern "system" fn(*mut Face) -> i32; 11],
        document: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32,
        before_hwnd: [unsafe extern "system" fn(*mut Face) -> i32; 18],
        hwnd: unsafe extern "system" fn(*mut Face, *mut isize) -> i32,
    }
    #[repr(C)]
    struct Provider { base: Unknown, service: unsafe extern "system" fn(*mut Face, *const Guid, *const Guid, *mut *mut c_void) -> i32 }
    #[repr(C)]
    struct Browser { base: Unknown, before_active: [unsafe extern "system" fn(*mut Face) -> i32; 12],
        active: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32 }
    #[repr(C)]
    struct View {
        base: Unknown, before_select: [unsafe extern "system" fn(*mut Face) -> i32; 11],
        select: unsafe extern "system" fn(*mut Face, *const c_void, u32) -> i32,
        item: unsafe extern "system" fn(*mut Face, u32, *const Guid, *mut *mut c_void) -> i32,
    }
    #[repr(C)]
    struct Dual { dispatch: Dispatch, application: unsafe extern "system" fn(*mut Face, *mut *mut Face) -> i32 }
    #[repr(C)]
    struct Shell {
        dispatch: Dispatch,
        before_execute: [unsafe extern "system" fn(*mut Face) -> i32; 24],
        execute: unsafe extern "system" fn(*mut Face, *mut u16, Variant, Variant, Variant, Variant) -> i32,
    }
    #[repr(C)]
    struct DispParams { args: *mut Variant, named: *mut i32, count: u32, named_count: u32 }
    #[repr(C)]
    struct Windows {
        dispatch: Dispatch, count: usize, item: usize, enum_: usize,
        register: unsafe extern "system" fn(*mut c_void, *mut Face, i32, i32, *mut i32) -> i32,
        pending: usize, revoke: unsafe extern "system" fn(*mut c_void, i32) -> i32,
        navigate: unsafe extern "system" fn(*mut c_void, i32, *mut Variant) -> i32,
    }
    #[link(name = "ole32", kind = "raw-dylib")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, flags: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, context: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
        fn CoTaskMemFree(ptr: *mut c_void);
    }
    #[link(name = "shell32", kind = "raw-dylib")]
    extern "system" {
        fn SHParseDisplayName(name: *const u16, bind: *mut c_void, pidl: *mut *mut c_void, attrs_in: u32, attrs_out: *mut u32) -> i32;
        fn ILGetSize(pidl: *const c_void) -> u32;
        fn ILCombine(parent: *const c_void, child: *const c_void) -> *mut c_void;
        fn ILFree(pidl: *mut c_void);
        fn SHGetNameFromIDList(pidl: *const c_void, kind: u32, name: *mut *mut u16) -> i32;
    }
    #[link(name = "oleaut32", kind = "raw-dylib")]
    extern "system" {
        fn SafeArrayCreateVector(kind: u16, lower: i32, count: u32) -> *mut c_void;
        fn SafeArrayAccessData(array: *mut c_void, out: *mut *mut c_void) -> i32;
        fn SafeArrayUnaccessData(array: *mut c_void) -> i32;
        fn VariantClear(value: *mut Variant) -> i32;
        fn SysStringLen(value: *const u16) -> u32;
    }
    #[link(name = "user32", kind = "raw-dylib")]
    extern "system" {
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, width: i32, height: i32,
            parent: isize, menu: isize, instance: isize, param: *mut c_void) -> isize;
        fn DestroyWindow(hwnd: isize) -> i32;
        fn GetMessageW(message: *mut Msg, hwnd: isize, min: u32, max: u32) -> i32;
        fn TranslateMessage(message: *const Msg) -> i32;
        fn DispatchMessageW(message: *const Msg) -> isize;
        fn SetTimer(hwnd: isize, id: usize, milliseconds: u32, callback: *const c_void) -> usize;
        fn KillTimer(hwnd: isize, id: usize) -> i32;
    }
    unsafe fn owner(face: *mut Face) -> *mut Server { (*face).owner }
    unsafe extern "system" fn query(face: *mut Face, iid: *const Guid, out: *mut *mut c_void) -> i32 {
        if iid.is_null() || out.is_null() { return E_POINTER; }
        *out = null_mut();
        let s = owner(face);
        let result: *mut Face = if *iid == IID_UNKNOWN { &mut (*s).web }
            else if *iid == IID_WEB_APP { &mut (*s).web }
            else if *iid == IID_DISPATCH {
                if face == &mut (*s).dual || face == &mut (*s).shell { face } else { &mut (*s).web }
            }
            else if *iid == IID_PROVIDER { &mut (*s).provider }
            else if *iid == IID_BROWSER { &mut (*s).browser }
            else if *iid == IID_VIEW { &mut (*s).view }
            else if *iid == IID_DUAL { &mut (*s).dual }
            else if *iid == IID_SHELL_DISPATCH2 { &mut (*s).shell }
            else { return E_NOINTERFACE; };
        *out = result.cast(); add(result); 0
    }
    unsafe extern "system" fn add(face: *mut Face) -> u32 { (*owner(face)).refs.fetch_add(1, Ordering::Relaxed) + 1 }
    unsafe extern "system" fn release(face: *mut Face) -> u32 {
        let s = owner(face);
        let left = (*s).refs.fetch_sub(1, Ordering::Release) - 1;
        if left == 0 { std::sync::atomic::fence(Ordering::Acquire); drop(Box::from_raw(s)); }
        left
    }
    unsafe extern "system" fn count(_: *mut Face, out: *mut u32) -> i32 { if out.is_null() { E_POINTER } else { *out = 0; 0 } }
    unsafe extern "system" fn info(_: *mut Face, _: u32, _: u32, out: *mut *mut c_void) -> i32 {
        if !out.is_null() { *out = null_mut(); } E_NOTIMPL
    }
    unsafe extern "system" fn ids(face: *mut Face, _: *const Guid, names: *const *const u16,
        count: u32, _: u32, out: *mut i32) -> i32 {
        if names.is_null() || out.is_null() { return E_POINTER; }
        if count != 1 || face != &mut (*owner(face)).shell { return E_NOTIMPL; }
        let name = *names;
        if name.is_null() { return E_POINTER; }
        let mut len = 0;
        while len < 64 && *name.add(len) != 0 { len += 1; }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(name, len));
        if !text.eq_ignore_ascii_case("ShellExecute") { return 0x80020006u32 as i32; }
        *out = 1; 0
    }
    unsafe extern "system" fn invoke(face: *mut Face, id: i32, _: *const Guid, _: u32, flags: u16,
        params: *mut c_void, result: *mut Variant, _: *mut c_void, _: *mut u32) -> i32 {
        if face != &mut (*owner(face)).shell || id != 1 || flags & 1 == 0 { return 0x80020003u32 as i32; }
        if params.is_null() { return E_POINTER; }
        let params = &*(params as *const DispParams);
        if params.args.is_null() || params.count == 0 || params.count > 5 { return 0x8002000eu32 as i32; }
        let args = std::slice::from_raw_parts(params.args, params.count as usize);
        let Some(file) = variant_string(&args[args.len() - 1]) else { return 0x80020005u32 as i32; };
        let arguments = if args.len() > 1 { variant_string(&args[args.len() - 2]).unwrap_or_default() } else { String::new() };
        let directory = if args.len() > 2 { variant_string(&args[args.len() - 3]) } else { None };
        let verb = if args.len() > 3 { variant_string(&args[args.len() - 4]) } else { None };
        let show = if args.len() > 4 && args[0].vt == 3 { args[0].data[0] as u32 as i32 } else { 1 };
        let hr = run(face, &file, &arguments, directory.as_deref(), verb.as_deref(), show);
        if hr >= 0 && !result.is_null() { *result = Variant::default(); }
        hr
    }
    unsafe extern "system" fn unsupported(_: *mut Face) -> i32 { E_NOTIMPL }
    unsafe extern "system" fn document(face: *mut Face, out: *mut *mut Face) -> i32 {
        if out.is_null() { return E_POINTER; }
        let p = &mut (*owner(face)).dual; *out = p; add(p); 0
    }
    unsafe extern "system" fn hwnd(face: *mut Face, out: *mut isize) -> i32 {
        if out.is_null() { E_POINTER } else { *out = (*owner(face)).hwnd; 0 }
    }
    unsafe extern "system" fn service(face: *mut Face, sid: *const Guid, iid: *const Guid, out: *mut *mut c_void) -> i32 {
        if sid.is_null() || iid.is_null() || out.is_null() { return E_POINTER; }
        *out = null_mut();
        if *sid == SID_BROWSER { query(&mut (*owner(face)).browser, iid, out) }
        else if *sid == IID_FOLDER_VIEW || *sid == IID_VIEW { query(&mut (*owner(face)).view, iid, out) }
        else { E_NOINTERFACE }
    }
    unsafe extern "system" fn active(face: *mut Face, out: *mut *mut Face) -> i32 {
        if out.is_null() { return E_POINTER; }
        let p = &mut (*owner(face)).view; *out = p; add(p); 0
    }
    unsafe extern "system" fn select(face: *mut Face, child: *const c_void, flags: u32) -> i32 {
        if child.is_null() { return E_POINTER; }
        let s = owner(face);
        let combined = ILCombine((*s).pidl.as_ptr().cast(), child);
        if combined.is_null() { return 0x8007000eu32 as i32; }
        let mut raw_name = null_mut();
        let hr = SHGetNameFromIDList(combined, 0x8005_8000, &mut raw_name);
        ILFree(combined);
        if hr < 0 { return hr; }
        if raw_name.is_null() { return E_NOINTERFACE; }
        let mut len = 0usize;
        while len < 32768 && *raw_name.add(len) != 0 { len += 1; }
        if len == 32768 { CoTaskMemFree(raw_name.cast()); return E_NOINTERFACE; }
        let name = String::from_utf16_lossy(std::slice::from_raw_parts(raw_name, len));
        CoTaskMemFree(raw_name.cast());
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (*s).handler.select_name(&name, flags))) {
            Ok(Ok(())) => 0, _ => 0x80004005u32 as i32,
        }
    }
    unsafe extern "system" fn item(face: *mut Face, which: u32, iid: *const Guid, out: *mut *mut c_void) -> i32 {
        if out.is_null() { return E_POINTER; }
        *out = null_mut();
        if which != 0 { return E_NOINTERFACE; }
        query(&mut (*owner(face)).dual, iid, out)
    }
    unsafe extern "system" fn application(face: *mut Face, out: *mut *mut Face) -> i32 {
        if out.is_null() { return E_POINTER; }
        let p = &mut (*owner(face)).shell; *out = p; add(p); 0
    }
    unsafe fn bstr(value: *const u16) -> Option<String> {
        if value.is_null() { return None; }
        let len = SysStringLen(value) as usize;
        if len > 32768 { return None; }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(value, len)))
    }
    unsafe fn variant_string(value: &Variant) -> Option<String> {
        if value.vt == 8 { bstr(value.data[0] as *const u16) } else { None }
    }
    unsafe fn run(face: *mut Face, file: &str, arguments: &str, directory: Option<&str>, verb: Option<&str>, show: i32) -> i32 {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
            (*owner(face)).handler.run_program(file, arguments, directory, verb, show))) {
            Ok(Ok(())) => 0, _ => 0x80004005u32 as i32,
        }
    }
    unsafe extern "system" fn shell_execute(face: *mut Face, file: *mut u16, arguments: Variant, directory: Variant,
        verb: Variant, show: Variant) -> i32 {
        let Some(file) = bstr(file) else { return E_POINTER; };
        let arguments = variant_string(&arguments).unwrap_or_default();
        let directory = variant_string(&directory);
        let verb = variant_string(&verb);
        let show = if show.vt == 3 { show.data[0] as u32 as i32 } else { 1 };
        run(face, &file, &arguments, directory.as_deref(), verb.as_deref(), show)
    }
    const fn unknown() -> Unknown { Unknown { query, add, release } }
    const fn dispatch() -> Dispatch { Dispatch { base: unknown(), count, info, ids, invoke } }
    static WEB: Web = Web { dispatch: dispatch(), before_document: [unsupported; 11], document, before_hwnd: [unsupported; 18], hwnd };
    static DUAL: Dual = Dual { dispatch: dispatch(), application };
    static SHELL: Shell = Shell { dispatch: dispatch(), before_execute: [unsupported; 24], execute: shell_execute };
    static PROVIDER: Provider = Provider { base: unknown(), service };
    static BROWSER: Browser = Browser { base: unknown(), before_active: [unsupported; 12], active };
    static VIEW: View = View { base: unknown(), before_select: [unsupported; 11], select, item };
    unsafe fn make_server(hwnd: isize, pidl: *const c_void, handler: Arc<dyn FolderHandler>) -> *mut Server {
        let size = ILGetSize(pidl) as usize;
        let mut owned = vec![0u16; (size + 1) / 2];
        std::ptr::copy_nonoverlapping(pidl.cast::<u8>(), owned.as_mut_ptr().cast::<u8>(), size);
        let s = Box::into_raw(Box::new(Server {
            web: Face { vt: null(), owner: null_mut() }, dual: Face { vt: null(), owner: null_mut() },
            provider: Face { vt: null(), owner: null_mut() }, browser: Face { vt: null(), owner: null_mut() },
            view: Face { vt: null(), owner: null_mut() }, shell: Face { vt: null(), owner: null_mut() },
            refs: AtomicU32::new(1), hwnd, pidl: owned, handler,
        }));
        (*s).web = Face { vt: &WEB as *const _ as *const c_void, owner: s };
        (*s).dual = Face { vt: &DUAL as *const _ as *const c_void, owner: s };
        (*s).provider = Face { vt: &PROVIDER as *const _ as *const c_void, owner: s };
        (*s).browser = Face { vt: &BROWSER as *const _ as *const c_void, owner: s };
        (*s).view = Face { vt: &VIEW as *const _ as *const c_void, owner: s };
        (*s).shell = Face { vt: &SHELL as *const _ as *const c_void, owner: s };
        s
    }
    unsafe fn pidl_variant(pidl: *const c_void) -> Result<Variant, String> {
        let size = ILGetSize(pidl);
        if size < 2 || size > 65536 { return Err("invalid PIDL size".into()); }
        let array = SafeArrayCreateVector(17, 0, size);
        if array.is_null() { return Err("SafeArrayCreateVector failed".into()); }
        let mut variant = Variant { vt: 0x2011, reserved: [0; 3], data: [array as u64, 0] };
        let mut bytes = null_mut();
        let hr = SafeArrayAccessData(array, &mut bytes);
        if hr < 0 { VariantClear(&mut variant); return Err(format!("SafeArrayAccessData: {hr:#x}")); }
        std::ptr::copy_nonoverlapping(pidl.cast::<u8>(), bytes.cast::<u8>(), size as usize);
        SafeArrayUnaccessData(array);
        Ok(variant)
    }
    pub fn serve(seconds: u32, handler: Arc<dyn FolderHandler>, own: bool) -> Result<(), String> {
        if seconds == 0 || seconds > 4294967 { return Err("seconds must be 1..4294967".into()); }
        unsafe {
            let hr = CoInitializeEx(null_mut(), 2);
            if hr < 0 { return Err(format!("CoInitializeEx: {hr:#x}")); }
            struct Apartment;
            impl Drop for Apartment { fn drop(&mut self) { unsafe { CoUninitialize(); } } }
            let _apartment = Apartment;
            let owned = if own { Some(super::folderlist::start()?) } else { None };
            let mut collection = null_mut();
            if let Some(ref server) = owned {
                collection = server.collection();
            } else {
                let hr = CoCreateInstance(&CLSID_WINDOWS, null_mut(), 4, &IID_WINDOWS, &mut collection);
                if hr < 0 || collection.is_null() { return Err(format!("ShellWindows: {hr:#x}")); }
            }
            struct Com(*mut c_void);
            impl Drop for Com {
                fn drop(&mut self) { unsafe { let vt = &**(self.0 as *const *const Unknown); ((*vt).release)(self.0.cast()); } }
            }
            let collection = Com(collection);
            let vt = &**(collection.0 as *const *const Windows);
            let folder = std::env::current_dir().map_err(|e| e.to_string())?;
            let path = wide(&folder.to_string_lossy());
            let mut pidl = null_mut();
            let hr = SHParseDisplayName(path.as_ptr(), null_mut(), &mut pidl, 0, null_mut());
            if hr < 0 || pidl.is_null() { return Err(format!("SHParseDisplayName: {hr:#x}")); }
            struct Pidl(*mut c_void);
            impl Drop for Pidl { fn drop(&mut self) { unsafe { CoTaskMemFree(self.0); } } }
            let pidl = Pidl(pidl);
            let mut location = pidl_variant(pidl.0)?;
            let class = wide("STATIC");
            let hwnd = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, 0, 0, 0, null_mut());
            if hwnd == 0 { VariantClear(&mut location); return Err("CreateWindowExW failed".into()); }
            if let Err(e) = handler.open_folder(&folder.to_string_lossy(), hwnd) {
                DestroyWindow(hwnd); VariantClear(&mut location); return Err(e);
            }
            let server = make_server(hwnd, pidl.0, handler.clone());
            let mut cookie = 0;
            let hr = ((*vt).register)(collection.0, &mut (*server).web, hwnd as u32 as i32, 0, &mut cookie);
            if hr < 0 {
                release(&mut (*server).web); DestroyWindow(hwnd); VariantClear(&mut location);
                return Err(format!("Register: {hr:#x}"));
            }
            let hr = ((*vt).navigate)(collection.0, cookie, &mut location);
            VariantClear(&mut location);
            if hr < 0 {
                ((*vt).revoke)(collection.0, cookie); release(&mut (*server).web); DestroyWindow(hwnd);
                return Err(format!("OnNavigate: {hr:#x}"));
            }
            let desktop_pidl = [0u16];
            let mut desktop_location = match pidl_variant(desktop_pidl.as_ptr().cast()) {
                Ok(value) => value,
                Err(error) => {
                    ((*vt).revoke)(collection.0, cookie); release(&mut (*server).web); DestroyWindow(hwnd);
                    return Err(error);
                }
            };
            let desktop_hwnd = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, 0, 0, 0, null_mut());
            if desktop_hwnd == 0 {
                VariantClear(&mut desktop_location); ((*vt).revoke)(collection.0, cookie);
                release(&mut (*server).web); DestroyWindow(hwnd); return Err("desktop CreateWindowExW failed".into());
            }
            if let Err(e) = handler.open_folder("Desktop", desktop_hwnd) {
                VariantClear(&mut desktop_location); DestroyWindow(desktop_hwnd); ((*vt).revoke)(collection.0, cookie);
                release(&mut (*server).web); DestroyWindow(hwnd); return Err(e);
            }
            let desktop = make_server(desktop_hwnd, desktop_pidl.as_ptr().cast(), handler);
            let mut desktop_cookie = 0;
            let desktop_register = ((*vt).register)(collection.0, &mut (*desktop).web, desktop_hwnd as u32 as i32, 8, &mut desktop_cookie);
            if desktop_register < 0 {
                VariantClear(&mut desktop_location); release(&mut (*desktop).web); DestroyWindow(desktop_hwnd);
                ((*vt).revoke)(collection.0, cookie); release(&mut (*server).web); DestroyWindow(hwnd);
                return Err(format!("desktop Register: {desktop_register:#x}"));
            }
            let desktop_navigate = ((*vt).navigate)(collection.0, desktop_cookie, &mut desktop_location);
            VariantClear(&mut desktop_location);
            if desktop_navigate < 0 {
                ((*vt).revoke)(collection.0, desktop_cookie); release(&mut (*desktop).web); DestroyWindow(desktop_hwnd);
                ((*vt).revoke)(collection.0, cookie); release(&mut (*server).web); DestroyWindow(hwnd);
                return Err(format!("desktop OnNavigate: {desktop_navigate:#x}"));
            }
            let timer = SetTimer(hwnd, 1, seconds * 1000, null());
            if timer == 0 {
                ((*vt).revoke)(collection.0, desktop_cookie); release(&mut (*desktop).web); DestroyWindow(desktop_hwnd);
                ((*vt).revoke)(collection.0, cookie); release(&mut (*server).web); DestroyWindow(hwnd);
                return Err("SetTimer failed".into());
            }
            println!("Folder automation registered for {seconds} seconds; target is current directory");
            let mut msg = Msg { hwnd: 0, message: 0, wparam: 0, lparam: 0, time: 0, x: 0, y: 0, private: 0 };
            let mut loop_error = false;
            loop {
                let status = GetMessageW(&mut msg, 0, 0, 0);
                if status <= 0 { loop_error = status < 0; break; }
                if msg.hwnd == hwnd && msg.message == 0x113 && msg.wparam == 1 { break; }
                TranslateMessage(&msg); DispatchMessageW(&msg);
            }
            KillTimer(hwnd, 1);
            let desktop_revoked = ((*vt).revoke)(collection.0, desktop_cookie);
            let revoked = ((*vt).revoke)(collection.0, cookie);
            release(&mut (*desktop).web);
            DestroyWindow(desktop_hwnd);
            release(&mut (*server).web);
            DestroyWindow(hwnd);
            if desktop_revoked < 0 { return Err(format!("desktop Revoke: {desktop_revoked:#x}")); }
            if revoked < 0 { return Err(format!("Revoke: {revoked:#x}")); }
            if loop_error { return Err("GetMessageW failed".into()); }
            println!("Folder automation registration revoked");
            Ok(())
        }
    }
}
