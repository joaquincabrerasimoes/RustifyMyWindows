//! Rusty Explorer as every app's Open / Save As dialog.
//!
//! Apps create the Windows file dialogs as COM objects (CLSID_FileOpenDialog,
//! CLSID_FileSaveDialog). A per-user registration of those two classes
//! (HKCU\Software\Classes\CLSID, which COM reads before HKLM for unelevated apps) points them at
//! filedialog/'s DLL, embedded in this exe and written to
//! `%LOCALAPPDATA%\RustyExplorer\filedialog`. The DLL wraps the real dialog and shows
//! `rusty-explorer.exe --pick` (fm/pick.rs) instead; it falls back to the Windows dialog when
//! the picker can't be used. Elevated apps ignore per-user classes and keep the Windows dialog.
//! There is a 64-bit and a 32-bit DLL (WOW6432Node), for 64-bit and 32-bit apps.
use crate::sys::*;
use crate::util::*;

#[cfg(re_fd64)]
static DLL64: &[u8] = include_bytes!(env!("RE_FD64"));
#[cfg(not(re_fd64))]
static DLL64: &[u8] = &[];
#[cfg(re_fd32)]
static DLL32: &[u8] = include_bytes!(env!("RE_FD32"));
#[cfg(not(re_fd32))]
static DLL32: &[u8] = &[];

const CLSIDS: [&str; 2] = ["{DC1C5A9C-E88A-4dde-A5A1-60F82A20AEF7}", "{C0B4E2F3-BA21-4773-8DBA-335EC946EB8B}"];
/// Read by the DLL: `Picker` = this exe.
const KEY: &str = r"Software\RustyExplorer\FileDialog";
const DLL_PREFIX: &str = "rusty_filedialog";

fn class_keys() -> Vec<(String, bool)> {
    let mut v = vec![];
    for c in CLSIDS {
        v.push((format!(r"Software\Classes\CLSID\{c}"), false));
        v.push((format!(r"Software\Classes\WOW6432Node\CLSID\{c}"), true));
    }
    v
}

/// This build carries the DLL.
pub fn available() -> bool {
    !DLL64.is_empty()
}

pub fn dir() -> String {
    format!(r"{}\RustyExplorer\filedialog", std::env::var("LOCALAPPDATA").unwrap_or_default())
}

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf29ce484222325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100000001b3))
}

/// Write the DLL under a name made from its content, so an app that still has an older one
/// loaded never blocks an update. Older copies are removed when nothing uses them.
fn write_dll(bytes: &[u8], bits: u32) -> Option<String> {
    let d = dir();
    let _ = std::fs::create_dir_all(&d);
    let name = format!("{DLL_PREFIX}{bits}-{:016x}.dll", fnv(bytes));
    let path = format!(r"{d}\{name}");
    let same = std::fs::metadata(&path).map(|m| m.len() == bytes.len() as u64).unwrap_or(false);
    if !same {
        let tmp = format!("{path}.tmp");
        if let Err(e) = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, &path)) {
            error!("file dialogs: cannot write {path}: {e}");
            return None;
        }
    }
    if let Ok(rd) = std::fs::read_dir(&d) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with(&format!("{DLL_PREFIX}{bits}-")) && n != name {
                // in use by a running app: stays until next time
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    Some(path)
}

fn ours(key: &str) -> bool {
    reg_get_string(HKEY_CURRENT_USER, &format!(r"{key}\InprocServer32"), "").is_some_and(|s| s.to_ascii_lowercase().contains(DLL_PREFIX))
}

/// Rusty Explorer shows the Open / Save As dialogs (64-bit apps at least).
pub fn is_enabled() -> bool {
    ours(&class_keys()[0].0)
}

/// Turn the replacement on or off for this user.
pub fn set_enabled(on: bool) -> bool {
    if !on {
        for (k, _) in class_keys() {
            if ours(&k) {
                reg_delete_tree(HKEY_CURRENT_USER, &k);
            }
        }
        reg_delete_tree(HKEY_CURRENT_USER, KEY);
        info!("file dialogs: Windows' dialogs again");
        return true;
    }
    if !available() {
        warn!("file dialogs: this build has no file dialog DLL");
        return false;
    }
    let Some(p64) = write_dll(DLL64, 64) else { return false };
    let p32 = if DLL32.is_empty() { None } else { write_dll(DLL32, 32) };
    let mut ok = reg_set_string(HKEY_CURRENT_USER, KEY, "Picker", &exe_path());
    for (k, wow) in class_keys() {
        let dll = if wow { p32.as_ref() } else { Some(&p64) };
        match dll {
            Some(dll) => {
                let name = if k.contains("C0B4E2F3") { "Rusty Explorer Save As dialog" } else { "Rusty Explorer Open dialog" };
                ok &= reg_set_string(HKEY_CURRENT_USER, &k, "", name);
                ok &= reg_set_string(HKEY_CURRENT_USER, &format!(r"{k}\InprocServer32"), "", dll);
                ok &= reg_set_string(HKEY_CURRENT_USER, &format!(r"{k}\InprocServer32"), "ThreadingModel", "Apartment");
            }
            None => {
                if ours(&k) {
                    reg_delete_tree(HKEY_CURRENT_USER, &k);
                }
            }
        }
    }
    info!("file dialogs: Rusty Explorer's ({p64}{})", p32.as_ref().map(|p| format!(", {p}")).unwrap_or_default());
    ok
}

/// At shell start: keep an existing registration pointing at this exe and its DLL version.
pub fn refresh() {
    if is_enabled() && available() {
        let current = reg_get_string(HKEY_CURRENT_USER, KEY, "Picker").unwrap_or_default();
        let dll = reg_get_string(HKEY_CURRENT_USER, &format!(r"{}\InprocServer32", class_keys()[0].0), "").unwrap_or_default();
        let want = format!("{DLL_PREFIX}64-{:016x}.dll", fnv(DLL64));
        if !current.eq_ignore_ascii_case(&exe_path()) || !dll.ends_with(&want) || !std::path::Path::new(&dll).is_file() {
            set_enabled(true);
        }
    }
}
