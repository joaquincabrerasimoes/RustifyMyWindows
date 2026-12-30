//! Offers Rusty Paint as a program for pictures (the installer runs `--install` and `--uninstall`
//! elevated): ProgIDs, Open with, and Capabilities for Settings > Default apps, as documented under
//! "Default Programs" and "File Types" by Microsoft. Which program opens a file stays the user's
//! choice: nothing here changes a default, except for .ora when no program has it.

use crate::files::FORMATS;
use crate::gui::{wz, PCWSTR};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

type HKEY = isize;
const HKLM: HKEY = 0x8000_0002u32 as i32 as isize;

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegSetKeyValueW(k: HKEY, sub: PCWSTR, name: PCWSTR, ty: u32, data: *const c_void, n: u32) -> u32;
    fn RegGetValueW(k: HKEY, sub: PCWSTR, name: PCWSTR, flags: u32, ty: *mut u32, data: *mut c_void, n: *mut u32) -> u32;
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

const IMAGE: &str = "RustyPaint.Image.1";
const LAYERED: &str = "RustyPaint.OpenRaster.1";
const APP: &str = r"Software\RustyPaint";
const APP_NAME: &str = "Rusty Paint";
const CLASSES: &str = r"Software\Classes";
/// Opened, though not saved in this format.
const MORE: &[&str] = &["ico", "dds", "webp", "heic", "heif", "avif", "jxl"];

fn types() -> impl Iterator<Item = (String, &'static str)> {
    FORMATS.iter().flat_map(|f| f.2.iter()).chain(MORE).map(|e| (format!(".{e}"), if *e == "ora" { LAYERED } else { IMAGE }))
}

/// Every value: key, name, data.
fn values(exe: &str) -> Vec<(String, String, String)> {
    let mut v = Vec::new();
    let mut add = |k: String, n: &str, d: &str| v.push((k, n.to_string(), d.to_string()));
    let command = format!("\"{exe}\" \"%1\"");
    let icon = format!("\"{exe}\",0");
    for (id, name) in [(IMAGE, tr!("Picture")), (LAYERED, tr!("OpenRaster picture"))] {
        add(format!(r"{CLASSES}\{id}"), "", name);
        add(format!(r"{CLASSES}\{id}\DefaultIcon"), "", &icon);
        add(format!(r"{CLASSES}\{id}\shell\open\command"), "", &command);
    }
    let app = format!(r"{CLASSES}\Applications\rusty-paint.exe");
    add(app.clone(), "FriendlyAppName", APP_NAME);
    add(format!(r"{app}\shell\open\command"), "", &command);
    let cap = format!(r"{APP}\Capabilities");
    add(cap.clone(), "ApplicationName", APP_NAME);
    add(cap.clone(), "ApplicationDescription", tr!("A simple paint program with layers and transparency."));
    for (ext, id) in types() {
        add(format!(r"{CLASSES}\{ext}\OpenWithProgids"), id, "");
        add(format!(r"{app}\SupportedTypes"), &ext, "");
        add(format!(r"{cap}\FileAssociations"), &ext, id);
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
fn get(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = 2048u32;
    // RRF_RT_REG_SZ
    let r = unsafe { RegGetValueW(root, wz(key).as_ptr(), wz(name).as_ptr(), 2, null_mut(), b.as_mut_ptr() as *mut c_void, &mut n) };
    (r == 0).then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}

fn register(root: HKEY, exe: &str) -> Result<(), u32> {
    for (k, n, d) in values(exe) {
        set(root, &k, &n, &d)?;
    }
    let ora = format!(r"{CLASSES}\.ora");
    if get(root, &ora, "").is_none_or(|v| v.is_empty()) {
        set(root, &ora, "", LAYERED)?;
        set(root, &ora, "Content Type", "image/openraster")?;
        set(root, &ora, "PerceivedType", "image")?;
    }
    Ok(())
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
    let ora = format!(r"{CLASSES}\.ora");
    if get(root, &ora, "").as_deref() == Some(LAYERED) {
        for n in ["", "Content Type", "PerceivedType"] {
            del(&ora, n);
        }
    }
    for (ext, id) in types() {
        let k = format!(r"{CLASSES}\{ext}");
        del(&format!(r"{k}\OpenWithProgids"), id);
        drop_empty(root, &format!(r"{k}\OpenWithProgids"));
        drop_empty(root, &k);
    }
    for k in [format!(r"{CLASSES}\{IMAGE}"), format!(r"{CLASSES}\{LAYERED}"), format!(r"{CLASSES}\Applications\rusty-paint.exe"), APP.to_string()] {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[link(name = "advapi32", kind = "raw-dylib")]
    extern "system" {
        fn RegLoadAppKeyW(file: PCWSTR, out: *mut HKEY, sam: u32, options: u32, reserved: u32) -> u32;
    }

    /// In a registry file of its own, not in this PC's registry.
    #[test]
    fn registers_and_leaves_nothing() {
        let dir = std::env::temp_dir().join(format!("rusty-paint-reg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut root = 0;
        assert_eq!(unsafe { RegLoadAppKeyW(wz(&dir.join("t.hiv").to_string_lossy()).as_ptr(), &mut root, 0xF003F, 1, 0) }, 0);
        // what another program had there
        let png = format!(r"{CLASSES}\.png");
        set(root, &png, "", "Other.Png").unwrap();
        set(root, &format!(r"{png}\OpenWithProgids"), "Other.Png", "").unwrap();
        set(root, r"Software\RegisteredApplications", "Other", "x").unwrap();

        register(root, r"C:\A b\rusty-paint.exe").unwrap();
        assert_eq!(get(root, &png, "").as_deref(), Some("Other.Png"));
        assert_eq!(get(root, &format!(r"{CLASSES}\.ora"), "").as_deref(), Some(LAYERED));
        assert_eq!(get(root, &format!(r"{CLASSES}\{LAYERED}\shell\open\command"), "").as_deref(), Some("\"C:\\A b\\rusty-paint.exe\" \"%1\""));
        let cap = get(root, r"Software\RegisteredApplications", APP_NAME).unwrap();
        assert_eq!(get(root, &format!(r"{cap}\FileAssociations"), ".png").as_deref(), Some(IMAGE));

        unregister(root);
        assert_eq!(get(root, &png, "").as_deref(), Some("Other.Png"));
        assert!(get(root, &format!(r"{png}\OpenWithProgids"), "Other.Png").is_some() && get(root, r"Software\RegisteredApplications", "Other").is_some());
        for (k, n, _) in values("x") {
            assert!(get(root, &k, &n).is_none(), "{k} {n}");
        }
        for k in [format!(r"{CLASSES}\.ora"), format!(r"{CLASSES}\.webp"), APP.to_string()] {
            let mut h = 0;
            assert_ne!(unsafe { RegOpenKeyExW(root, wz(&k).as_ptr(), 0, 0x2_0019, &mut h) }, 0, "{k} is left");
        }
        // .ora of another program stays its own
        let ora = format!(r"{CLASSES}\.ora");
        set(root, &ora, "", "Krita.Ora").unwrap();
        register(root, "x").unwrap();
        unregister(root);
        assert_eq!(get(root, &ora, "").as_deref(), Some("Krita.Ora"));
        unsafe { RegCloseKey(root) };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
