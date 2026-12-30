//! Offering Rusty Photos as a program for opening pictures: ProgIDs, Capabilities and
//! RegisteredApplications under HKEY_LOCAL_MACHINE (learn.microsoft.com, "Default Programs").
//! Run by the installer with administrator rights. Which program opens a file stays the user's
//! choice in Settings > Default apps: nothing here writes UserChoice or an extension's default.

use crate::files;
use crate::gui::wz;
use std::ffi::c_void;

const HKLM: isize = 0x8000_0002u32 as i32 as isize;
pub const NAME: &str = "Rusty Photos";
const OWN_KEY: &str = r"SOFTWARE\RustyPhotos";
/// The name in Open with.
const APP_KEY: &str = r"SOFTWARE\Classes\Applications\rusty-photos.exe";
const APPLICATIONS: &str = r"SOFTWARE\RegisteredApplications";

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegSetKeyValueW(k: isize, sub: *const u16, name: *const u16, ty: u32, data: *const c_void, n: u32) -> u32;
    fn RegDeleteKeyValueW(k: isize, sub: *const u16, name: *const u16) -> u32;
    fn RegDeleteTreeW(k: isize, sub: *const u16) -> u32;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHChangeNotify(event: i32, flags: u32, a: *const c_void, b: *const c_void);
}

/// The kinds of files: ProgID, name, extensions.
fn types() -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    vec![
        ("RustyPhotos.jpeg", tr!("JPEG picture"), vec!["jpg", "jpeg", "jpe", "jfif"]),
        ("RustyPhotos.png", tr!("PNG picture"), vec!["png"]),
        ("RustyPhotos.bitmap", tr!("Bitmap picture"), vec!["bmp", "dib"]),
        ("RustyPhotos.gif", tr!("GIF picture"), vec!["gif"]),
        ("RustyPhotos.tiff", tr!("TIFF picture"), vec!["tif", "tiff"]),
        ("RustyPhotos.icon", tr!("Icon"), vec!["ico"]),
        ("RustyPhotos.jxr", tr!("JPEG XR picture"), vec!["jxr", "wdp"]),
        ("RustyPhotos.webp", tr!("WebP picture"), vec!["webp"]),
        ("RustyPhotos.heif", tr!("HEIF picture"), vec!["heic", "heif", "hif"]),
        ("RustyPhotos.avif", tr!("AVIF picture"), vec!["avif"]),
        ("RustyPhotos.jxl", tr!("JPEG XL picture"), vec!["jxl"]),
        ("RustyPhotos.raw", tr!("Camera RAW picture"), files::RAW.iter().copied().filter(|e| *e != "raw").collect()),
    ]
}

struct Value {
    key: String,
    /// Empty: the key's default value.
    name: String,
    data: String,
}

fn values(exe: &str) -> Vec<Value> {
    let v = |key: &str, name: &str, data: &str| Value { key: key.into(), name: name.into(), data: data.into() };
    let caps = format!(r"{OWN_KEY}\Capabilities");
    let mut out = vec![
        v(APP_KEY, "FriendlyAppName", NAME),
        v(&format!(r"{APP_KEY}\shell\open\command"), "", &format!("\"{exe}\" \"%1\"")),
        v(&caps, "ApplicationName", NAME),
        v(&caps, "ApplicationDescription", tr!("Views, organizes and edits pictures.")),
        v(&caps, "ApplicationIcon", &format!("{exe},0")),
    ];
    for (id, name, exts) in types() {
        let class = format!(r"SOFTWARE\Classes\{id}");
        out.push(v(&class, "", name));
        out.push(v(&format!(r"{class}\DefaultIcon"), "", &format!("{exe},0")));
        out.push(v(&format!(r"{class}\shell\open\command"), "", &format!("\"{exe}\" \"%1\"")));
        for e in exts {
            out.push(v(&format!(r"{caps}\FileAssociations"), &format!(".{e}"), id));
            out.push(v(&format!(r"SOFTWARE\Classes\.{e}\OpenWithProgids"), id, ""));
        }
    }
    // last: Windows reads the rest through it
    out.push(v(APPLICATIONS, NAME, &caps));
    out
}

fn install(exe: &str) -> Result<(), String> {
    for v in values(exe) {
        let data = wz(&v.data);
        // 1 = REG_SZ
        let r = unsafe { RegSetKeyValueW(HKLM, wz(&v.key).as_ptr(), wz(&v.name).as_ptr(), 1, data.as_ptr() as *const c_void, data.len() as u32 * 2) };
        if r != 0 {
            return Err(tf!("Could not write HKLM\\{0} (error {1}). Administrator rights are required.", v.key, r));
        }
    }
    Ok(())
}

fn uninstall() -> Result<(), String> {
    let done = |r: u32, what: &str| match r {
        // 2 and 3: it isn't there
        0 | 2 | 3 => Ok(()),
        e => Err(tf!("Could not remove HKLM\\{0} (error {1})", what, e)),
    };
    let value = |key: &str, name: &str| done(unsafe { RegDeleteKeyValueW(HKLM, wz(key).as_ptr(), wz(name).as_ptr()) }, key);
    let tree = |key: &str| done(unsafe { RegDeleteTreeW(HKLM, wz(key).as_ptr()) }, key);
    let mut all = vec![value(APPLICATIONS, NAME)];
    for (id, _, exts) in types() {
        // the extensions' keys belong to everyone: only our value goes
        all.extend(exts.iter().map(|e| value(&format!(r"SOFTWARE\Classes\.{e}\OpenWithProgids"), id)));
        all.push(tree(&format!(r"SOFTWARE\Classes\{id}")));
    }
    all.push(tree(APP_KEY));
    all.push(tree(OWN_KEY));
    all.into_iter().collect()
}

/// --install and --uninstall. Gives the exit code.
pub fn run(remove: bool) -> i32 {
    let r = if remove {
        uninstall()
    } else {
        std::env::current_exe().map_err(|e| e.to_string()).and_then(|e| install(&e.to_string_lossy()))
    };
    // SHCNE_ASSOCCHANGED: Explorer reads the associations again
    unsafe { SHChangeNotify(0x0800_0000, 0, std::ptr::null(), std::ptr::null()) };
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_only_its_own_names() {
        let all = values(r"C:\x\rusty-photos.exe");
        for v in &all {
            assert!(!v.key.contains("UserChoice"));
            let own = v.key.starts_with(OWN_KEY) || v.key.starts_with(APP_KEY) || v.key.starts_with(r"SOFTWARE\Classes\RustyPhotos.");
            let shared = v.key.ends_with(r"\OpenWithProgids") && v.name.starts_with("RustyPhotos.") || v.key == APPLICATIONS && v.name == NAME;
            assert!(own || shared, "{} {}", v.key, v.name);
        }
        // every ProgID an extension points to exists, with a command
        for v in all.iter().filter(|v| v.key.ends_with("FileAssociations")) {
            assert!(files::kind(std::path::Path::new(&format!("a{}", v.name))) == Some(files::Kind::Picture), "{}", v.name);
            let key = format!(r"SOFTWARE\Classes\{}\shell\open\command", v.data);
            assert!(all.iter().any(|x| x.key == key && x.data == "\"C:\\x\\rusty-photos.exe\" \"%1\""));
        }
    }
}
