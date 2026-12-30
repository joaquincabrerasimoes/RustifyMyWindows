//! Offers Rusty Notepad as a program for text (the installer runs `--install` and `--uninstall`
//! elevated): a ProgID, Open with, and Capabilities for Settings > Default apps, as documented under
//! "Default Programs" and "File Types" by Microsoft. Which program opens a file stays the user's
//! choice: nothing here changes a default.

use crate::gui::{wz, PCWSTR};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

type HKEY = isize;
const HKLM: HKEY = 0x8000_0002u32 as i32 as isize;

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegSetKeyValueW(k: HKEY, sub: PCWSTR, name: PCWSTR, ty: u32, data: *const c_void, n: u32) -> u32;
    fn RegDeleteKeyValueW(k: HKEY, sub: PCWSTR, name: PCWSTR) -> u32;
    fn RegDeleteTreeW(k: HKEY, sub: PCWSTR) -> u32;
    fn RegDeleteKeyExW(k: HKEY, sub: PCWSTR, sam: u32, reserved: u32) -> u32;
    fn RegOpenKeyExW(k: HKEY, sub: PCWSTR, options: u32, sam: u32, out: *mut HKEY) -> u32;
    fn RegCloseKey(k: HKEY) -> u32;
    fn RegQueryInfoKeyW(k: HKEY, class: *mut u16, class_n: *mut u32, reserved: *mut u32, keys: *mut u32, max_key: *mut u32, max_class: *mut u32, values: *mut u32, max_name: *mut u32, max_data: *mut u32, security: *mut u32, time: *mut c_void) -> u32;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHChangeNotify(event: i32, flags: u32, a: *const c_void, b: *const c_void);
}

const TEXT: &str = "RustyNotepad.Text.1";
const APP: &str = r"Software\RustyNotepad";
const APP_NAME: &str = "Rusty Notepad";
const CLASSES: &str = r"Software\Classes";
const TYPES: &[&str] = &["txt", "log", "ini", "inf", "cfg", "conf", "json", "xml", "csv", "md", "yml", "yaml", "toml", "srt", "nfo", "text"];

/// Every value: key, name, data.
fn values(exe: &str) -> Vec<(String, String, String)> {
    let mut v = Vec::new();
    let mut add = |k: String, n: &str, d: &str| v.push((k, n.to_string(), d.to_string()));
    let command = format!("\"{exe}\" \"%1\"");
    add(format!(r"{CLASSES}\{TEXT}"), "", tr!("Text document"));
    add(format!(r"{CLASSES}\{TEXT}\DefaultIcon"), "", &format!("\"{exe}\",0"));
    add(format!(r"{CLASSES}\{TEXT}\shell\open\command"), "", &command);
    let app = format!(r"{CLASSES}\Applications\rusty-notepad.exe");
    add(app.clone(), "FriendlyAppName", APP_NAME);
    add(format!(r"{app}\shell\open\command"), "", &command);
    let cap = format!(r"{APP}\Capabilities");
    add(cap.clone(), "ApplicationName", APP_NAME);
    add(cap.clone(), "ApplicationDescription", tr!("The classic Notepad, small and fast."));
    for e in TYPES {
        let ext = format!(".{e}");
        add(format!(r"{CLASSES}\{ext}\OpenWithProgids"), TEXT, "");
        add(format!(r"{app}\SupportedTypes"), &ext, "");
        add(format!(r"{cap}\FileAssociations"), &ext, TEXT);
    }
    add(r"Software\RegisteredApplications".into(), APP_NAME, &cap);
    v
}

fn set(root: HKEY, key: &str, name: &str, data: &str) -> Result<(), u32> {
    let d = wz(data);
    match unsafe { RegSetKeyValueW(root, wz(key).as_ptr(), wz(name).as_ptr(), 1, d.as_ptr() as *const c_void, d.len() as u32 * 2) } {
        0 => Ok(()),
        e => Err(e),
    }
}
fn register(root: HKEY, exe: &str) -> Result<(), u32> {
    values(exe).iter().try_for_each(|(k, n, d)| set(root, k, n, d))
}

/// Delete a key that has nothing left in it.
fn drop_empty(root: HKEY, key: &str) {
    unsafe {
        let mut k = 0;
        if RegOpenKeyExW(root, wz(key).as_ptr(), 0, 0x2_0019, &mut k) != 0 {
            return;
        }
        let (mut keys, mut vals) = (1, 1);
        let r = RegQueryInfoKeyW(k, null_mut(), null_mut(), null_mut(), &mut keys, null_mut(), null_mut(), &mut vals, null_mut(), null_mut(), null_mut(), null_mut());
        RegCloseKey(k);
        if r == 0 && keys == 0 && vals == 0 {
            RegDeleteKeyExW(root, wz(key).as_ptr(), 0, 0);
        }
    }
}

fn unregister(root: HKEY) {
    let del = |k: &str, n: &str| unsafe { RegDeleteKeyValueW(root, wz(k).as_ptr(), wz(n).as_ptr()) };
    del(r"Software\RegisteredApplications", APP_NAME);
    for e in TYPES {
        let k = format!(r"{CLASSES}\.{e}");
        del(&format!(r"{k}\OpenWithProgids"), TEXT);
        drop_empty(root, &format!(r"{k}\OpenWithProgids"));
        drop_empty(root, &k);
    }
    for k in [format!(r"{CLASSES}\{TEXT}"), format!(r"{CLASSES}\Applications\rusty-notepad.exe"), APP.to_string()] {
        unsafe { RegDeleteTreeW(root, wz(&k).as_ptr()) };
    }
}

fn changed() {
    // SHCNE_ASSOCCHANGED, SHCNF_IDLIST
    unsafe { SHChangeNotify(0x0800_0000, 0, null(), null()) };
}

pub fn install() -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 1 };
    let r = register(HKLM, &exe.to_string_lossy());
    if r.is_err() {
        unregister(HKLM);
    }
    changed();
    r.is_err() as i32
}
pub fn uninstall() -> i32 {
    unregister(HKLM);
    changed();
    0
}
