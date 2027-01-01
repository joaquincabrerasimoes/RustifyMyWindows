//! Application commands Windows leaves to the shell. Never wait in the shell hook.
use crate::quick::{self, MediaKey};
use crate::sys::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use crate::util::{reg_get_string, shell_exec};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static LAST: Mutex<Option<(u32, Instant)>> = Mutex::new(None);
const DOUBLE_MS: u64 = 120;

fn media(c: u32) -> Option<MediaKey> {
    Some(match c {
        11 => MediaKey::Next,
        12 => MediaKey::Prev,
        13 => MediaKey::Stop,
        14 => MediaKey::PlayPause,
        46 => MediaKey::Play,
        47 => MediaKey::Pause,
        49 => MediaKey::FastForward,
        50 => MediaKey::Rewind,
        _ => return None,
    })
}

fn app_key(c: u32) -> Option<u32> {
    match c {
        5 | 7 | 15..=18 => Some(c),
        _ => None,
    }
}

fn doubled(last: &mut Option<(u32, Instant)>, c: u32, now: Instant) -> bool {
    let same = last
        .as_ref()
        .is_some_and(|(old, at)| *old == c && now.duration_since(*at) < Duration::from_millis(DOUBLE_MS));
    *last = Some((c, now));
    same
}

/// An APPCOMMAND_* Windows left to the shell. False: it isn't one of ours.
pub fn command(command: u32) -> bool {
    let m = media(command);
    let a = app_key(command);
    if m.is_none() && a.is_none() {
        return false;
    }
    if doubled(&mut LAST.lock().unwrap_or_else(|e| e.into_inner()), command, Instant::now()) {
        return true;
    }
    if let Some(m) = m {
        quick::media_key(m);
    } else if let Some(a) = a {
        std::thread::spawn(move || open_app_key(a));
    }
    true
}

fn open_app_key(c: u32) {
    let key = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\AppKey\{c}");
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Some(exe) = reg_get_string(root, &key, "ShellExecute") {
            if !exe.is_empty() {
                let _ = shell_exec(0, &exe, "", None, None);
            }
            return;
        }
        if let Some(association) = reg_get_string(root, &key, "Association") {
            if let Some(exe) = association_exe(&association) {
                let _ = shell_exec(0, &exe, "", None, None);
            }
            return;
        }
        if let Some(registered) = reg_get_string(root, &key, "RegisteredApp") {
            let association = if registered.eq_ignore_ascii_case("mail") {
                "mailto"
            } else if registered.eq_ignore_ascii_case("internet") {
                "https"
            } else if registered.eq_ignore_ascii_case("media") {
                ".mp3"
            } else {
                return;
            };
            if let Some(exe) = association_exe(association) {
                let _ = shell_exec(0, &exe, "", None, None);
            }
            return;
        }
    }
    let association = match c {
        5 | 7 => "https",
        15 => "mailto",
        16 => ".mp3",
        _ => return,
    };
    if let Some(exe) = association_exe(association) {
        let _ = shell_exec(0, &exe, "", None, None);
    }
}

fn association_exe(association: &str) -> Option<String> {
    if association.is_empty() {
        return None;
    }
    let mut out = vec![0u16; 1024];
    let mut len = out.len() as u32;
    let key = crate::util::wz(association);
    // ASSOCSTR_EXECUTABLE = 2. The association may be an extension or URL scheme.
    if unsafe { AssocQueryStringW(0, 2, key.as_ptr(), std::ptr::null(), out.as_mut_ptr(), &mut len) } != 0 {
        return None;
    }
    Some(String::from_utf16_lossy(
        &out[..len.saturating_sub(1).min(out.len() as u32) as usize],
    ))
}

#[link(name = "shlwapi", kind = "raw-dylib")]
extern "system" {
    fn AssocQueryStringW(flags: u32, what: i32, assoc: *const u16, extra: *const u16, out: *mut u16, len: *mut u32) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn routes_and_duplicate_window() {
        assert!(media(14).is_some());
        assert!(media(16).is_none());
        assert_eq!(app_key(16), Some(16));
        assert_eq!(app_key(19), None);
        let at = Instant::now();
        let mut last = None;
        assert!(!doubled(&mut last, 11, at));
        assert!(doubled(&mut last, 11, at + Duration::from_millis(60)));
        assert!(!doubled(&mut last, 11, at + Duration::from_millis(181)));
    }
}
