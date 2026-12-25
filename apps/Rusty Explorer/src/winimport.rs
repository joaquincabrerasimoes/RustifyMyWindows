//! Import the Windows taskbar's own setup: pinned apps (in order) and which
//! notification area icons are shown on the taskbar or kept hidden.
//!
//! Pins live in HKCU\...\Explorer\Taskband "Favorites": a list of
//! `[0u8][u32 size][ITEMIDLIST]` records ending with 0xFF. Each ID list names
//! a .lnk in "User Pinned\TaskBar" or an AppsFolder app.
//!
//! Tray icons live in HKCU\Control Panel\NotifyIconSettings: one subkey per
//! icon (its name a decimal u64) with ExecutablePath + UID or IconGuid, and
//! IsPromoted = 1 when shown on the taskbar. "UIOrderList" holds the subkey
//! ids (u64, little endian) in display order.

use crate::sys::*;
use crate::util::*;
use std::ffi::c_void;

#[link(name = "shell32")]
extern "system" {
    fn SHGetNameFromIDList(pidl: *const c_void, sigdn: u32, out: *mut *mut u16) -> i32;
}
const SIGDN_DESKTOPABSOLUTEPARSING: u32 = 0x8002_8000;
const APPS_FOLDER: &str = "::{4234D49B-0245-4DF3-B780-3893943456E1}\\";

const TASKBAND: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband";
const NOTIFY: &str = "Control Panel\\NotifyIconSettings";

/// Split the Favorites blob into ID lists.
pub fn favorites_pidls(blob: &[u8]) -> Vec<&[u8]> {
    let mut out = vec![];
    let mut pos = 0usize;
    while pos + 5 <= blob.len() && blob[pos] != 0xFF {
        let cb = u32::from_le_bytes([blob[pos + 1], blob[pos + 2], blob[pos + 3], blob[pos + 4]]) as usize;
        let end = pos + 5 + cb;
        if cb < 2 || end > blob.len() {
            break;
        }
        out.push(&blob[pos + 5..end]);
        pos = end;
    }
    out
}

/// The parsing name of an ID list, as a pin path Rusty Explorer understands.
fn pin_path(pidl: &[u8]) -> Option<String> {
    // the list must end with its 2-byte terminator to be safe to hand to the shell
    if pidl.len() < 2 || pidl[pidl.len() - 2..] != [0, 0] {
        return None;
    }
    let mut p: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetNameFromIDList(pidl.as_ptr() as *const c_void, SIGDN_DESKTOPABSOLUTEPARSING, &mut p) };
    if hr < 0 || p.is_null() {
        return None;
    }
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) });
    unsafe { CoTaskMemFree(p as *mut c_void) };
    Some(as_pin(&s))
}

/// Paths stay as they are; an app ID (bare or under the Apps folder's
/// CLSID) becomes a shell:AppsFolder link.
fn as_pin(s: &str) -> String {
    let id = s.strip_prefix(APPS_FOLDER).unwrap_or(s);
    if id.contains(":\\") || id.starts_with("\\\\") || id.starts_with("::") || id.contains("://") {
        s.to_string()
    } else {
        format!("shell:AppsFolder\\{id}")
    }
}

pub fn native_pins() -> Vec<String> {
    let Some(blob) = reg_get_binary(HKEY_CURRENT_USER, TASKBAND, "Favorites") else { return vec![] };
    let mut out: Vec<String> = vec![];
    for pidl in favorites_pidls(&blob) {
        if let Some(p) = pin_path(pidl) {
            if !out.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                out.push(p);
            }
        }
    }
    out
}

/// "{6D809377-...}\Corsair\iCUE.exe" -> "c:\program files\corsair\icue.exe"
fn expand_known(path: &str) -> String {
    if path.starts_with('{') {
        if let Some(end) = path.find('}') {
            if let Some(base) = crate::startmenu::known_folder_from_str(&path[1..end]) {
                return join_path(&base, path[end + 1..].trim_start_matches('\\'));
            }
        }
    }
    path.to_string()
}

/// The key Rusty Explorer's tray uses for an icon (see tray::icon_key).
fn tray_key(sub: &str) -> Option<String> {
    if let Some(g) = reg_get_binary(HKEY_CURRENT_USER, sub, "IconGuid").filter(|g| g.len() == 16) {
        let d1 = u32::from_le_bytes([g[0], g[1], g[2], g[3]]);
        let d2 = u16::from_le_bytes([g[4], g[5]]);
        let d3 = u16::from_le_bytes([g[6], g[7]]);
        return Some(format!("{{{d1:08x}-{d2:04x}-{d3:04x}-{}}}", g[8..].iter().map(|b| format!("{b:02x}")).collect::<String>()));
    }
    let path = reg_get_string(HKEY_CURRENT_USER, sub, "ExecutablePath")?;
    let uid = reg_get_dword(HKEY_CURRENT_USER, sub, "UID")?;
    Some(format!("{}*{}", expand_known(&path).to_lowercase(), uid))
}

/// (shown on the taskbar, hidden) icon keys, each in Windows' order.
pub fn native_tray() -> (Vec<String>, Vec<String>) {
    let (mut shown, mut hidden) = (vec![], vec![]);
    let order = reg_get_binary(HKEY_CURRENT_USER, NOTIFY, "UIOrderList").unwrap_or_default();
    for c in order.chunks_exact(8) {
        let id = u64::from_le_bytes(c.try_into().unwrap());
        let sub = format!("{NOTIFY}\\{id}");
        let Some(key) = tray_key(&sub) else { continue };
        if shown.contains(&key) || hidden.contains(&key) {
            continue;
        }
        if reg_get_dword(HKEY_CURRENT_USER, &sub, "IsPromoted") == Some(1) {
            shown.push(key);
        } else {
            hidden.push(key);
        }
    }
    (shown, hidden)
}

/// Settings button: replace Rusty Explorer's pins and tray arrangement with
/// the Windows taskbar's.
pub fn import(owner: HWND) {
    let pins = native_pins();
    let (shown, hidden) = native_tray();
    if pins.is_empty() && shown.is_empty() && hidden.is_empty() {
        crate::dialogs::info(owner, "No Windows taskbar settings were found to import.");
        return;
    }
    let text = format!(
        "Import from the Windows taskbar?\n\n{} pinned apps (in the same order)\n{} icons shown on the taskbar, {} hidden icons\n\nThis replaces Rusty Explorer's pinned apps and its arrangement of tray icons.",
        pins.len(),
        shown.len(),
        hidden.len()
    );
    if !crate::dialogs::confirm(owner, "Import taskbar settings", &text) {
        return;
    }
    crate::config::update(|c| {
        if !pins.is_empty() {
            c.pinned = pins;
        }
        if !shown.is_empty() || !hidden.is_empty() {
            c.tray_shown = shown;
            c.tray_hidden = hidden;
            // Windows keeps icons it has not seen before hidden
            c.tray_new_hidden = true;
        }
    });
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn splits_favorites() {
        // two records: [0][len=4][a b 0 0], [0][len=2][0 0], end
        let blob = [0u8, 4, 0, 0, 0, 0x61, 0x62, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0xFF];
        let v = favorites_pidls(&blob);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0], &[0x61, 0x62, 0, 0]);
        assert_eq!(v[1], &[0, 0]);
        // truncated record is ignored
        assert_eq!(favorites_pidls(&[0u8, 50, 0, 0, 0, 1, 2]).len(), 0);
    }
    #[test]
    fn packaged_window_matches_pin() {
        let f = crate::taskbar::package_exe_matches;
        let exe = r"c:\program files\windowsapps\microsoft.windowsterminal_1.24.11911.0_x64__8wekyb3d8bbwe\windowsterminal.exe";
        assert!(f("microsoft.windowsterminal_8wekyb3d8bbwe!app", exe));
        assert!(!f("microsoft.windowsterminalpreview_8wekyb3d8bbwe!app", exe));
        assert!(!f("microsoft.windowsterminal_otherpub!app", exe));
        assert!(!f("microsoft.windowsterminal_8wekyb3d8bbwe!app", r"c:\windows\system32\cmd.exe"));
    }
    #[test]
    fn pin_names() {
        assert_eq!(as_pin("Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"), "shell:AppsFolder\\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App");
        assert_eq!(as_pin("::{4234D49B-0245-4DF3-B780-3893943456E1}\\A!B"), "shell:AppsFolder\\A!B");
        assert_eq!(as_pin("C:\\x\\Edge.lnk"), "C:\\x\\Edge.lnk");
    }
}

#[cfg(test)]
mod probe {
    /// cargo test probe_native -- --ignored --nocapture
    #[test]
    #[ignore]
    fn probe_native() {
        unsafe { crate::sys::CoInitializeEx(std::ptr::null_mut(), 2) };
        for p in super::native_pins() {
            println!("pin  {p}");
        }
        let (s, h) = super::native_tray();
        s.iter().for_each(|k| println!("shown {k}"));
        println!("hidden: {}", h.len());
        h.iter().take(6).for_each(|k| println!("hidden {k}"));
        println!("clock {}", crate::util::fmt_clock_st(&crate::taskbar::local_time(), false));
        println!("clock+s {}", crate::util::fmt_clock_st(&crate::taskbar::local_time(), true));
        println!("date {}", crate::util::fmt_date_st(&crate::taskbar::local_time()));
    }
}
