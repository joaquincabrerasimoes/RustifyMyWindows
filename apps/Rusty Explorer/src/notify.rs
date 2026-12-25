//! Notifications: any thread (or another Rusty Explorer process) can send one; the
//! shell shows it as a toast and keeps it in the notification center.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

pub const WM_APP_NOTIFY: u32 = WM_APP + 910;
pub const IPC_CLASS: &str = "RustyExplorer_Ipc";
pub const COPYDATA_ARGS: usize = 0xB5E1;
pub const COPYDATA_NOTIFY: usize = 0xB5E2;
/// Sent by `--replace` to a running shell: close down, a newer one takes over. Older versions
/// ignore it (and are ended after a timeout).
pub const COPYDATA_EXIT_SHELL: usize = 0xB5E3;

#[derive(Clone, Debug)]
pub enum Action {
    None,
    /// Open a location in the file manager.
    OpenPath(String),
    /// A tray balloon: clicking it reports back to the owning application.
    Tray { hwnd: isize, uid: u32, cbmsg: u32, version: u32 },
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
}


pub fn make(title: &str, body: &str, source: &str, action: Action) -> Notification {
    Notification { title: title.into(), body: body.into(), source: source.into(), time: now_filetime(), action, level: 0 }
}

/// Send a notification from anywhere.
pub fn send(title: &str, body: &str, source: &str, action: Action) {
    let n = make(title, body, source, action);
    let h = crate::app::shell_hwnd();
    if h != 0 {
        post_box(h, WM_APP_NOTIFY, 0, n);
        return;
    }
    // Route to a Rusty Explorer shell running in another process.
    unsafe {
        let ipc = FindWindowW(wz(IPC_CLASS).as_ptr(), wz("Rusty Explorer Shell").as_ptr());
        if ipc != 0 {
            let path = match &n.action {
                Action::OpenPath(p) => p.clone(),
                _ => String::new(),
            };
            let payload = format!("{}\u{1f}{}\u{1f}{}\u{1f}{}", n.title, n.body, n.source, path);
            let data: Vec<u16> = wz(&payload);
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

/// Decode a notification that arrived over WM_COPYDATA.
pub fn from_payload(s: &str) -> Notification {
    let mut parts = s.split('\u{1f}');
    let title = parts.next().unwrap_or("").to_string();
    let body = parts.next().unwrap_or("").to_string();
    let source = parts.next().unwrap_or("").to_string();
    let path = parts.next().unwrap_or("").to_string();
    make(&title, &body, &source, if path.is_empty() { Action::None } else { Action::OpenPath(path) })
}
