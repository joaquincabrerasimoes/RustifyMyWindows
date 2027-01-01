//! Notifications: any thread (or another Rusty Explorer process) can send one; the
//! shell shows it as a toast and keeps it in the notification center.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

pub const WM_APP_NOTIFY: u32 = WM_APP + 910;
pub const IPC_CLASS: &str = "RustyExplorer_Ipc";
pub const COPYDATA_ARGS: usize = 0xB5E1;
pub const COPYDATA_NOTIFY: usize = 0xB5E2;
pub const COPYDATA_EJECT_RELEASE: usize = 0xB5E5;
pub const COPYDATA_EJECT_BUSY: usize = 0xB5E6;
/// A live notification (live.rs), to the shell and back to the program. Other programs use the number.
pub const COPYDATA_LIVE: usize = 0xB5E4;
/// Sent by `--replace` to a running shell: close down, a newer one takes over. Older versions
/// ignore it (and are ended after a timeout).
pub const COPYDATA_EXIT_SHELL: usize = 0xB5E3;

#[derive(Clone, Debug)]
pub enum Action {
    None,
    /// Open a location in the file manager.
    OpenPath(String),
    /// Open a screenshot or screen recording in the snipping editor.
    Snip(String),
    /// Retry safe removal when the user clicks the notification.
    Eject(String),
    /// A tray balloon: clicking it reports back to the owning application.
    Tray { hwnd: isize, uid: u32, cbmsg: u32, version: u32 },
    /// AutoPlay: ask what to do with a drive or device.
    Choose(std::sync::Arc<crate::autoplay::Ask>),
    /// A notification of an app: everything it has besides its text.
    App(std::sync::Arc<crate::wpn::Toast>),
}

#[derive(Clone, Debug)]
pub struct Notification {
    pub title: String,
    pub body: String,
    pub source: String,
    pub time: u64,
    pub action: Action,
    /// 0 = info, 1 = warning, 2 = error
    pub level: u8,
    /// The sender's id in Windows' notification settings.
    pub id: String,
    /// The sender asked for no sound.
    pub silent: bool,
    /// Its place in the notification center (the sender's "Rank").
    pub rank: u32,
}

pub fn make(title: &str, body: &str, source: &str, action: Action) -> Notification {
    // a screenshot says enough by itself
    let silent = source == "Screen capture";
    Notification { title: title.into(), body: body.into(), source: crate::i18n::drawn(source).into(), time: now_filetime(), action, level: 0, id: own_id(source), silent, rank: 0 }
}

// ------------------------------------------------------------------ settings of each sender
pub const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const PUSH: &str = r"Software\Microsoft\Windows\CurrentVersion\PushNotifications";
const AUTOPLAY_ID: &str = "Windows.SystemToast.AutoPlay";
/// Ids of what Rusty Explorer itself sends: this and the source.
const OWN: &str = "RustyExplorer.";

fn own_id(source: &str) -> String {
    match source {
        "AutoPlay" => AUTOPLAY_ID.into(),
        _ => format!("{OWN}{}", source.replace(['\\', '/'], " ")),
    }
}
/// The folders Windows writes as their GUID in the id of a program without one of its own.
const FOLDERS: [&str; 5] = [
    "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}", // System32
    "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}", // SysWOW64
    "{6D809377-6AF0-444B-8957-A3773F02200E}", // Program Files
    "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}", // Program Files (x86)
    "{F38BF404-1D43-42F2-9305-67DE0B28FC23}", // Windows
];
fn folder(id: &str) -> Option<String> {
    known_folder(&crate::quick::winrt::iid(id.trim_matches(['{', '}'])))
}
/// The id of the program that owns a notification area icon.
pub fn app_id(hwnd: HWND) -> Option<String> {
    let pid = window_pid(hwnd);
    if let Some(id) = crate::taskbar::window_aumid(hwnd).or_else(|| crate::taskbar::process_aumid(pid)) {
        return Some(id);
    }
    Some(id_of_path(&process_path(pid)?))
}
/// The id of a program without one of its own.
pub fn id_of_path(exe: &str) -> String {
    let under = |dir: &str| exe.get(..dir.len()).filter(|s| s.eq_ignore_ascii_case(dir)).and_then(|_| exe[dir.len()..].strip_prefix('\\'));
    let known = FOLDERS.iter().find_map(|g| Some(format!("{g}\\{}", under(&folder(g)?)?)));
    known.unwrap_or_else(|| exe.to_string())
}
/// The program an id made from a path stands for.
pub fn path_of_id(id: &str) -> Option<String> {
    if id.starts_with('{') {
        let (g, rest) = id.split_once('\\')?;
        return Some(join_path(&folder(FOLDERS.iter().find(|f| f.eq_ignore_ascii_case(g))?)?, rest));
    }
    (id.as_bytes().get(1) == Some(&b':')).then(|| id.to_string())
}
/// The name of one of our own senders.
pub fn own_name(id: &str) -> Option<&str> {
    if id == AUTOPLAY_ID { Some("AutoPlay") } else { id.strip_prefix(OWN) }
}

/// What the Notifications page saved about a sender.
pub struct Sender {
    pub banner: bool,
    pub center: bool,
    pub sound: bool,
    /// The sound chosen for it; empty = the usual one.
    pub file: String,
    pub rank: u32,
}
/// None when it may not notify. Also puts it in the page's list.
pub fn sender(id: &str) -> Option<Sender> {
    if reg_get_dword(HKEY_CURRENT_USER, PUSH, "ToastEnabled") == Some(0) {
        return None;
    }
    let key = format!("{SETTINGS}\\{id}");
    let on = |v: &str| reg_get_dword(HKEY_CURRENT_USER, &key, v) != Some(0);
    if !on("Enabled") {
        return None;
    }
    reg_put(HKEY_CURRENT_USER, &key, "LastNotificationAddedTime", 11 /*REG_QWORD*/, &now_filetime().to_le_bytes());
    let file = reg_get_string(HKEY_CURRENT_USER, &key, "SoundFile");
    Some(Sender {
        banner: on("ShowBanner"),
        center: on("ShowInActionCenter"),
        sound: file.as_ref().is_none_or(|f| !f.is_empty()) && reg_get_dword(HKEY_CURRENT_USER, SETTINGS, "NOC_GLOBAL_SETTING_ALLOW_NOTIFICATION_SOUND") != Some(0),
        file: file.unwrap_or_default(),
        rank: reg_get_dword(HKEY_CURRENT_USER, &key, "Rank").unwrap_or(0),
    })
}
/// Whether one that came before we were there belongs in the notification center.
pub fn keeps(id: &str) -> bool {
    let key = format!("{SETTINGS}\\{id}");
    ["Enabled", "ShowInActionCenter"].iter().all(|v| reg_get_dword(HKEY_CURRENT_USER, &key, v) != Some(0))
}
/// The sound of a banner, on a thread. `file`: a path or `ms-winsoundevent:<event>`.
pub fn play_sound(file: String) {
    std::thread::spawn(move || {
        type Play = unsafe extern "system" fn(*const u16, isize, u32) -> BOOL;
        let Some(p) = dynproc("winmm.dll", b"PlaySoundW\0") else { return };
        let path = expand_env(&file);
        let (what, kind) = match file.strip_prefix("ms-winsoundevent:") {
            Some(e) => (e.to_string(), 0x10000 /*SND_ALIAS*/),
            None if path_exists(&path) => (path, 0x20000 /*SND_FILENAME*/),
            None => ("Notification.Default".into(), 0x10000),
        };
        // SND_NODEFAULT, and SND_SYSTEM: the volume of the system sounds
        unsafe { std::mem::transmute::<*const c_void, Play>(p)(wz(&what).as_ptr(), 0, kind | 2 | 0x20_0000) };
    });
}

/// Send a notification from anywhere.
pub fn send(title: &str, body: &str, source: &str, action: Action) {
    post(make(title, body, source, action));
}
/// The same for something that went wrong: it gets the warning sign.
pub fn send_warning(title: &str, body: &str, source: &str, action: Action) {
    post(Notification { level: 1, ..make(title, body, source, action) });
}
fn post(n: Notification) {
    let h = crate::app::shell_hwnd();
    if h != 0 {
        post_box(h, WM_APP_NOTIFY, 0, n);
        return;
    }
    // Route to a Rusty Explorer shell running in another process.
    unsafe {
        let ipc = FindWindowW(wz(IPC_CLASS).as_ptr(), wz("Rusty Explorer Shell").as_ptr());
        if ipc != 0 {
            let data: Vec<u16> = wz(&to_payload(&n));
            let cds = COPYDATA_STRUCT_NEW(COPYDATA_NOTIFY, &data);
            let mut r = 0usize;
            SendMessageTimeoutW(ipc, WM_COPYDATA, 0, &cds as *const COPYDATASTRUCT as isize, SMTO_ABORTIFHUNG, 2000, &mut r);
        }
    }
}

#[allow(non_snake_case)]
pub fn COPYDATA_STRUCT_NEW(tag: usize, data: &[u16]) -> COPYDATASTRUCT {
    COPYDATASTRUCT { dwData: tag, cbData: (data.len() * 2) as u32, lpData: data.as_ptr() as *mut c_void }
}

/// A notification as text, for the shell's process. A shell too old to know the kind opens the
/// file with its usual program.
fn to_payload(n: &Notification) -> String {
    let (path, kind) = match &n.action {
        Action::OpenPath(p) => (p.as_str(), ""),
        Action::Snip(p) => (p.as_str(), "snip"),
        Action::Eject(p) => (p.as_str(), "eject"),
        _ => ("", ""),
    };
    format!("{}\u{1f}{}\u{1f}{}\u{1f}{path}\u{1f}{kind}\u{1f}{}", n.title, n.body, n.source, n.level)
}
/// Decode a notification that arrived over WM_COPYDATA.
pub fn from_payload(s: &str) -> Notification {
    let mut parts = s.split('\u{1f}');
    let title = parts.next().unwrap_or("").to_string();
    let body = parts.next().unwrap_or("").to_string();
    let source = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    let action = match parts.next() {
        _ if path.is_empty() => Action::None,
        Some("snip") => Action::Snip(path),
        Some("eject") => Action::Eject(path),
        _ => Action::OpenPath(path),
    };
    let level = parts.next().and_then(|l| l.parse().ok()).unwrap_or(0);
    Notification { level, ..make(&title, &body, &source, action) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_keeps_what_a_click_does() {
        let back = |a: Action| from_payload(&to_payload(&make("t", "b\nc", "Screen capture", a)));
        assert!(matches!(back(Action::Snip(r"C:\a.png".into())).action, Action::Snip(p) if p == r"C:\a.png"));
        assert!(matches!(back(Action::OpenPath(r"C:\a".into())).action, Action::OpenPath(p) if p == r"C:\a"));
        assert!(matches!(back(Action::None).action, Action::None));
        assert_eq!(back(Action::None).body, "b\nc");
        assert_eq!(back(Action::None).level, 0);
        assert_eq!(from_payload(&to_payload(&Notification { level: 1, ..make("t", "b", "s", Action::None) })).level, 1);
        // from an older version, without the last parts
        assert!(matches!(from_payload("t\u{1f}b\u{1f}s\u{1f}C:\\a").action, Action::OpenPath(_)));
    }

    #[test]
    fn notification_ids() {
        assert_eq!(own_id("File transfers"), "RustyExplorer.File transfers");
        assert_eq!(own_name(&own_id("Focus")), Some("Focus"));
        assert_eq!(own_name(&own_id("AutoPlay")), Some("AutoPlay"));
        assert!(!own_id(r"a\b").contains('\\'));
        assert_eq!(path_of_id(r"D:\Tools\app.exe").as_deref(), Some(r"D:\Tools\app.exe"));
        assert!(path_of_id(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe").is_some_and(|p| p.to_lowercase().ends_with(r"\system32\cmd.exe")));
        assert_eq!(path_of_id("Some.App"), None);
    }
}
