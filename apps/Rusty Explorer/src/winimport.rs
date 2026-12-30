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
//!
//! Network locations live in %APPDATA%\Microsoft\Windows\Network Shortcuts: a
//! folder each, with the name of the location and a target.lnk inside, or just
//! a .lnk. They are only read.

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
    Some(as_pin(&name_of(pidl.as_ptr() as *const c_void)?))
}
/// The parsing name of an ID list.
fn name_of(pidl: *const c_void) -> Option<String> {
    let mut p: *mut u16 = std::ptr::null_mut();
    let hr = unsafe { SHGetNameFromIDList(pidl, SIGDN_DESKTOPABSOLUTEPARSING, &mut p) };
    if hr < 0 || p.is_null() {
        return None;
    }
    let mut n = 0;
    while unsafe { *p.add(n) } != 0 {
        n += 1;
    }
    let s = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) });
    unsafe { CoTaskMemFree(p as *mut c_void) };
    Some(s)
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
    // (key, shown, its program is there)
    let mut all: Vec<(String, bool, bool)> = vec![];
    let order = reg_get_binary(HKEY_CURRENT_USER, NOTIFY, "UIOrderList").unwrap_or_default();
    for c in order.chunks_exact(8) {
        let id = u64::from_le_bytes(c.try_into().unwrap());
        let sub = format!("{NOTIFY}\\{id}");
        let Some(key) = tray_key(&sub) else { continue };
        let on = reg_get_dword(HKEY_CURRENT_USER, &sub, "IsPromoted") == Some(1);
        let there = reg_get_string(HKEY_CURRENT_USER, &sub, "ExecutablePath").is_some_and(|p| path_exists(&expand_known(&p)));
        // Windows keeps an entry for each version a program had: the one that is installed counts
        let plain = crate::traydrag::plain_key(&key);
        match all.iter().position(|x| crate::traydrag::plain_key(&x.0) == plain) {
            Some(i) if there && !all[i].2 => {
                all.remove(i);
            }
            Some(_) => continue,
            None => {}
        }
        all.push((key, on, there));
    }
    let of = |on: bool| all.iter().filter(|x| x.1 == on).map(|x| x.0.clone()).collect();
    (of(true), of(false))
}
/// The programs of the icons known by a GUID, for showing them: (key, exe).
pub fn guid_icons() -> Vec<(String, String)> {
    let keys = crate::cpanel::reg_keys(HKEY_CURRENT_USER, NOTIFY);
    let of = |k: String| {
        let sub = format!("{NOTIFY}\\{k}");
        let key = tray_key(&sub).filter(|k| k.starts_with('{'))?;
        Some((key, expand_known(&reg_get_string(HKEY_CURRENT_USER, &sub, "ExecutablePath")?)))
    };
    keys.into_iter().filter_map(of).collect()
}

/// Settings button: replace Rusty Explorer's pinned apps with the ones of the Windows taskbar.
pub fn import_pins(owner: HWND) {
    let pins = native_pins();
    if pins.is_empty() {
        crate::dialogs::info(owner, tr!("The Windows taskbar has no pinned apps to import."));
        return;
    }
    let text = tf!("Import {0} pinned apps from the Windows taskbar?\n\nThey keep their order, and replace the apps pinned to this taskbar.", pins.len());
    if crate::dialogs::confirm(owner, tr!("Import pinned apps"), &text) {
        crate::config::update(|c| c.pinned = pins);
    }
}
/// The same for the icons near the clock: which are on the taskbar, which in the hidden icons menu, and their order.
pub fn import_tray(owner: HWND) {
    let (shown, hidden) = native_tray();
    if shown.is_empty() && hidden.is_empty() {
        crate::dialogs::info(owner, tr!("Windows has no saved arrangement of the icons near the clock."));
        return;
    }
    let text = tf!("Arrange the icons near the clock as Windows had them?\n\nOn the taskbar: {0}\nIn the hidden icons menu: {1}\n\nThis replaces how they are arranged now. Icons of apps that aren't running take their place when they start.", shown.len(), hidden.len());
    if crate::dialogs::confirm(owner, tr!("Import icons"), &text) {
        crate::config::update(|c| set_tray(c, shown, hidden));
    }
}

fn set_tray(c: &mut crate::config::Config, shown: Vec<String>, hidden: Vec<String>) {
    if !shown.is_empty() || !hidden.is_empty() {
        c.tray_shown = shown;
        c.tray_hidden = hidden;
        // Windows keeps icons it has not seen before hidden
        c.tray_new_hidden = true;
    }
}

/// The first start as the shell: the taskbar keeps what the user had on Windows'. Only once, so pins that are
/// removed later stay away, and never over pins or icons the user arranged here already.
pub fn first_time() {
    let (done, pinned, arranged) = {
        let c = crate::config::get();
        (c.taskbar_imported, !c.pinned.is_empty(), !c.tray_shown.is_empty() || !c.tray_hidden.is_empty())
    };
    if done {
        return;
    }
    let pins = if pinned { vec![] } else { native_pins() };
    let (shown, hidden) = if pinned || arranged { (vec![], vec![]) } else { native_tray() };
    info!("taskbar: {} pins, {} shown and {} hidden icons taken over from Windows", pins.len(), shown.len(), hidden.len());
    crate::config::update(|c| {
        c.taskbar_imported = true;
        if !pinned {
            c.pinned = pins;
        }
        set_tray(c, shown, hidden);
    });
}

/// The network locations saved in Windows: name and address (`\\server\folder` or `ftp://...`).
fn native_locations() -> Vec<(String, String)> {
    let dir = expand_env("%APPDATA%\\Microsoft\\Windows\\Network Shortcuts");
    let mut out = vec![];
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        let path = join_path(&dir, &file);
        let (name, lnk) = if is_dir(&path) {
            (file, join_path(&path, "target.lnk"))
        } else if file.to_ascii_lowercase().ends_with(".lnk") {
            (file[..file.len() - 4].to_string(), path)
        } else {
            continue;
        };
        match address_of(&lnk) {
            Some(a) => out.push((name, a)),
            // (web folders, or a shortcut that can't be read)
            None => debug!("network: a location of Windows was left out"),
        }
    }
    out
}
fn address_of(lnk: &str) -> Option<String> {
    let shared = |s: &String| s.starts_with("\\\\") && s.len() > 2;
    if let Some(p) = crate::fileops::resolve_lnk(lnk).filter(shared) {
        return Some(p);
    }
    // in the file itself: a Windows without its FTP folders can't name them
    if let Some(u) = std::fs::read(lnk).ok().and_then(|b| ftp_in(&b)) {
        return Some(u);
    }
    // only a server
    let pidl = crate::fileops::lnk_idlist(lnk)?;
    let name = name_of(pidl);
    unsafe { ILFree(pidl) };
    let name = name?;
    match name.to_ascii_lowercase().find("ftp://") {
        Some(i) => Some(name[i..].to_string()),
        None => Some(name).filter(shared),
    }
}
/// The first ftp:// address in the bytes of a shortcut, as UTF-16 or plain text.
fn ftp_in(b: &[u8]) -> Option<String> {
    let end = |c: u16| c <= 32 || c == 34;
    let wide: Vec<u8> = "ftp://".encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let text = if let Some(i) = b.windows(wide.len()).position(|w| w.eq_ignore_ascii_case(&wide)) {
        let v: Vec<u16> = b[i..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| !end(c)).collect();
        String::from_utf16(&v).ok()?
    } else {
        let i = b.windows(6).position(|w| w.eq_ignore_ascii_case(b"ftp://"))?;
        let v: Vec<u8> = b[i..].iter().copied().take_while(|&c| !end(c as u16)).collect();
        String::from_utf8(v).ok()?
    };
    (text.len() > 6).then_some(text)
}
/// "%20" -> " "
fn unescape(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        let hex = |n: usize| b.get(n).and_then(|c| (*c as char).to_digit(16));
        if let (b'%', Some(h), Some(l)) = (b[i], hex(i + 1), hex(i + 2)) {
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// Once: the network locations and FTP sites saved in Windows are added to ours. The ones removed here later stay
/// away. (Drives with a letter need none of this: their list is Windows' own.)
pub fn network_once() {
    if crate::config::get().network_imported {
        return;
    }
    std::thread::spawn(|| {
        com_init();
        let (mut shares, mut sites) = (vec![], vec![]);
        for (n, (name, address)) in native_locations().into_iter().enumerate() {
            if address.starts_with("\\\\") {
                shares.push(crate::config::NetLocation { name, path: address });
                continue;
            }
            let url = format!("ftp://{}", &address[6..]);
            let Some((s, path)) = crate::ftp::from_url(&url).and_then(|(id, p)| Some((crate::ftp::server(&id)?, p))) else { continue };
            // (made in the same instant, their ids would be the same)
            let id = format!("{}{n}", crate::config::new_id());
            sites.push(crate::config::FtpServerCfg { id, name, user: unescape(&s.user), pass: unescape(&s.pass), path: unescape(&path), ..s });
        }
        crate::config::update(|c| {
            c.network_imported = true;
            let (before, plain) = (c.netlocs.len() + c.ftp.len(), |p: &str| p.trim_end_matches('\\').to_lowercase());
            for s in shares {
                if !c.netlocs.iter().any(|x| plain(&x.path) == plain(&s.path)) {
                    c.netlocs.push(s);
                }
            }
            for s in sites {
                let folder = |p: &str| p.trim_matches('/').to_string();
                if !c.ftp.iter().any(|x| x.host.eq_ignore_ascii_case(&s.host) && x.port == s.port && x.user == s.user && folder(&x.path) == folder(&s.path)) {
                    c.ftp.push(s);
                }
            }
            info!("network: {} locations taken over from Windows", c.netlocs.len() + c.ftp.len() - before);
        });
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
