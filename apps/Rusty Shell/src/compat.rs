//! Read-only compatibility gates for private shell experiments.
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;

type Hkey = isize;
const HKLM: Hkey = 0x8000_0002u32 as i32 as isize;
const HKCR: Hkey = 0x8000_0000u32 as i32 as isize;
const RRF_RT_STRING: u32 = 2 | 4;

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GetSystemDirectoryW(buffer: *mut u16, size: u32) -> u32;
    fn GetModuleHandleW(name: *const u16) -> isize;
    fn GetProcAddress(module: isize, name: *const u8) -> *const c_void;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegGetValueW(
        key: Hkey, subkey: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut c_void, size: *mut u32,
    ) -> i32;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Known,
    Changed,
    Missing,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            Self::Known => "Known",
            Self::Changed => "Changed",
            Self::Missing => "Missing",
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn reg_string(root: Hkey, path: &str, value: &str) -> Option<String> {
    let path = wide(path);
    let value = wide(value);
    let mut data = [0u16; 512];
    let mut bytes = u32::try_from(data.len() * 2).ok()?;
    let rc = unsafe {
        RegGetValueW(
            root, path.as_ptr(), value.as_ptr(), RRF_RT_STRING, std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut bytes,
        )
    };
    if rc != 0 || bytes < 2 || bytes as usize > data.len() * 2 || bytes % 2 != 0 {
        return None;
    }
    let len = data.iter().position(|&c| c == 0).unwrap_or(bytes as usize / 2);
    Some(String::from_utf16_lossy(&data[..len]))
}

fn reg_dword(root: Hkey, path: &str, value: &str) -> Option<u32> {
    let mut result = 0u32;
    let mut bytes = 4u32;
    let rc = unsafe {
        RegGetValueW(
            root, wide(path).as_ptr(), wide(value).as_ptr(), 0x10, std::ptr::null_mut(), (&mut result as *mut u32).cast(), &mut bytes,
        )
    };
    (rc == 0 && bytes == 4).then_some(result)
}

fn system_dir() -> Option<PathBuf> {
    let mut buffer = [0u16; 32768];
    let n = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    (n > 0 && n < buffer.len()).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..n])))
}

fn u16_at(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?))
}

fn u32_at(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?))
}

fn image(name: &str, stamp: u32, image_size: u32) -> State {
    let Some(dir) = system_dir() else { return State::Missing };
    let Ok(b) = fs::read(dir.join(name)) else { return State::Missing };
    let Some(pe) = u32_at(&b, 0x3c).map(|v| v as usize) else { return State::Changed };
    if pe > b.len().saturating_sub(88) { return State::Changed; }
    if b.get(0..2) != Some(&b"MZ"[..]) || b.get(pe..pe.saturating_add(4)) != Some(&b"PE\0\0"[..]) {
        return State::Changed;
    }
    if u16_at(&b, pe + 4) == Some(0x8664) && u32_at(&b, pe + 8) == Some(stamp)
        && u32_at(&b, pe + 24 + 56) == Some(image_size) {
        State::Known
    } else {
        State::Changed
    }
}

fn file_hash(name: &str, expected: u64) -> State {
    let Some(dir) = system_dir() else { return State::Missing };
    let Ok(b) = fs::read(dir.join(name)) else { return State::Missing };
    let hash = b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| {
        (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01b3)
    });
    if hash == expected { State::Known } else { State::Changed }
}

fn export(module: &str, name: &'static [u8]) -> State {
    let handle = unsafe { GetModuleHandleW(wide(module).as_ptr()) };
    if handle == 0 { return State::Missing; }
    if unsafe { GetProcAddress(handle, name.as_ptr()) }.is_null() { State::Missing } else { State::Known }
}

fn ordinal(module: &str, number: u16) -> State {
    let handle = unsafe { GetModuleHandleW(wide(module).as_ptr()) };
    if handle == 0 { return State::Missing; }
    if unsafe { GetProcAddress(handle, number as usize as *const u8) }.is_null() { State::Missing } else { State::Known }
}

fn class(guid: &str, appid: &str) -> State {
    let path = format!(r"CLSID\{{{guid}}}");
    let Some(value) = reg_string(HKCR, &path, "AppID") else { return State::Missing };
    if value.trim_matches(|c| c == '{' || c == '}').eq_ignore_ascii_case(appid) { State::Known } else { State::Changed }
}

fn proxy(iid: &str, clsid: &str) -> State {
    let path = format!(r"Interface\{{{iid}}}\ProxyStubClsid32");
    let Some(value) = reg_string(HKCR, &path, "") else { return State::Missing };
    if value.trim_matches(|c| c == '{' || c == '}').eq_ignore_ascii_case(clsid) { State::Known } else { State::Changed }
}

fn exact_build() -> State {
    let path = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let Some(build) = reg_string(HKLM, path, "CurrentBuildNumber") else { return State::Missing };
    let Some(ubr) = reg_dword(HKLM, path, "UBR") else { return State::Missing };
    if build == "26200" && ubr == 9974 { State::Known } else { State::Changed }
}

pub fn check(name: &str) -> State {
    match name {
        "build-26200.9974" => exact_build(),
        "controller-implementation" => image("windows.immersiveshell.serviceprovider.dll", 0xf218_97a2, 0xf3000),
        "host-component-table" => image("twinui.pcshell.dll", 0x5929_0a19, 0x9d3000),
        "frame-manager" => image("ApplicationFrame.dll", 0xf627_8ef6, 0xb5000),
        "frame-server" => image("ApplicationFrameHost.exe", 0x3d78_28f7, 0x16000),
        "notification-controller" => image("NotificationController.dll", 0x172b_f15d, 0x14c000),
        "notification-proxy" => file_hash("NotificationControllerPS.dll", 0x120e_c807_bd6f_97f9),
        "frame-proxy" => file_hash("OneCoreUAPCommonProxyStub.dll", 0xaf26_a239_1ba0_00d4),
        "shell-launcher-host" => image("CustomShellHost.exe", 0xc486_cc35, 0x1c1000),
        "shell-app-runtime" => image("ShellAppRuntime.exe", 0xbdce_8e98, 0x1c4000),
        "user32-iam-layout" => image("user32.dll", 0x1bfb_6b85, 0x1de000),
        "shcore-ordinal-layout" => image("shcore.dll", 0xe1c5_5761, 0xf8000),
        "user32-acquire-iam-2509" => ordinal("user32.dll", 2509),
        "user32-enable-iam-2510" => ordinal("user32.dll", 2510),
        "shcore-lock-184" => ordinal("shcore.dll", 184),
        "shcore-unlock-186" => ordinal("shcore.dll", 186),
        "user32-enable-iam" => export("user32.dll", b"EnableIAMAccess\0"),
        "user32-set-shell-window" => export("user32.dll", b"SetShellWindow\0"),
        "notification-class" => class("1FFE4FFD-25B1-40B1-A1EA-EF633353BB4E", "0B789C73-D8DA-416D-B665-C1603676CEB1"),
        "frame-class" => class("B9B05098-3E30-483F-87F7-027CA78DA287", "B9B05098-3E30-483F-87F7-027CA78DA287"),
        "notification-controller-proxy" => proxy("2537D644-8C2F-4449-B8B6-10928822630C", "128ACDCE-4D92-4D16-854F-F40AC7311ABB"),
        _ => State::Missing,
    }
}

pub fn require(names: &[&str]) -> Result<(), String> {
    if exact_build() != State::Known { return Err("unknown Windows revision; private call disabled".into()); }
    for name in names {
        let state = check(name);
        if state != State::Known { return Err(format!("{name}: {}; private call disabled", state.label())); }
    }
    Ok(())
}

pub fn run(args: &[String]) -> Result<(), String> {
    if !args.is_empty() { return Err("compat takes no arguments".into()); }
    for name in [
        "build-26200.9974", "controller-implementation", "host-component-table", "frame-manager", "frame-server",
        "notification-controller", "notification-proxy", "frame-proxy", "shell-launcher-host", "shell-app-runtime",
        "user32-iam-layout", "shcore-ordinal-layout", "user32-acquire-iam-2509", "user32-enable-iam-2510",
        "shcore-lock-184", "shcore-unlock-186", "user32-enable-iam", "user32-set-shell-window", "notification-class", "frame-class",
        "notification-controller-proxy",
    ] {
        println!("{:<36} {}", name, check(name).label());
    }
    Ok(())
}
