//! Notification area protocol. Applications call Shell_NotifyIcon, which sends
//! WM_COPYDATA (dwData = 1) to the window of class "Shell_TrayWnd". The payload
//! uses 32-bit handles on every architecture.
use crate::notify::{self, Action};
use crate::sys::*;
use crate::util::*;

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETFOCUS: u32 = 3;
pub const NIM_SETVERSION: u32 = 4;
const NIF_MESSAGE: u32 = 1;
const NIF_ICON: u32 = 2;
const NIF_TIP: u32 = 4;
const NIF_STATE: u32 = 8;
const NIF_INFO: u32 = 0x10;
const NIF_GUID: u32 = 0x20;
const NIF_SHOWTIP: u32 = 0x80;
const NIS_HIDDEN: u32 = 1;
const NIIF_WARNING: u32 = 2;
const NIIF_ERROR: u32 = 3;
pub const NIN_SELECT: u32 = WM_USER;
pub const NIN_BALLOONSHOW: u32 = WM_USER + 2;
pub const NIN_BALLOONTIMEOUT: u32 = WM_USER + 4;
pub const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;

#[repr(C)]
#[derive(Clone, Copy)]
struct Nid32 {
    cb_size: u32,
    hwnd: u32,
    uid: u32,
    flags: u32,
    cbmsg: u32,
    hicon: u32,
    tip: [u16; 128],
    state: u32,
    state_mask: u32,
    info: [u16; 256],
    timeout_or_version: u32,
    info_title: [u16; 64],
    info_flags: u32,
    guid: GUID,
    balloon_icon: u32,
}

#[repr(C)]
struct TrayData {
    signature: u32,
    message: u32,
    nid: Nid32,
}

pub struct TrayIcon {
    pub hwnd: HWND,
    pub uid: u32,
    pub guid: Option<GUID>,
    pub cbmsg: u32,
    pub icon: HICON,
    pub tip: String,
    pub hidden: bool,
    pub version: u32,
    pub show_tip: bool,
    pub pid: u32,
    /// Stable identity across restarts (the GUID, or exe path + id), used
    /// to remember where the user put the icon.
    pub key: String,
}

/// Key for remembering an icon's place: Windows identifies icons the same way.
pub fn icon_key(guid: Option<GUID>, pid: u32, uid: u32) -> String {
    match guid {
        Some(g) => format!("{{{:08x}-{:04x}-{:04x}-{}}}", g.data1, g.data2, g.data3, g.data4.iter().map(|b| format!("{b:02x}")).collect::<String>()),
        None => format!("{}*{}", process_path(pid).unwrap_or_default().to_lowercase(), uid), // * cannot occur in a path
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        if self.icon != 0 {
            unsafe { DestroyIcon(self.icon) };
        }
    }
}

pub struct Tray {
    pub icons: Vec<TrayIcon>,
}

fn sext(h: u32) -> isize {
    h as i32 as isize
}

fn wstr(buf: &[u16]) -> String {
    from_wz(buf)
}

pub enum TrayEvent {
    Changed,
    Balloon(notify::Notification),
    None,
}

impl Tray {
    pub fn new() -> Tray {
        Tray { icons: Vec::new() }
    }
    fn find(&self, hwnd: HWND, uid: u32, guid: Option<GUID>) -> Option<usize> {
        self.icons.iter().position(|i| match (guid, i.guid) {
            (Some(a), Some(b)) => a == b,
            _ => i.hwnd == hwnd && i.uid == uid,
        })
    }
    /// Handle a WM_COPYDATA payload (dwData = 1). Returns (result, event).
    pub fn handle(&mut self, data: &[u8]) -> (LRESULT, TrayEvent) {
        if data.len() < 8 + 24 {
            return (0, TrayEvent::None);
        }
        let mut td: TrayData = zeroed();
        let n = data.len().min(std::mem::size_of::<TrayData>());
        unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), &mut td as *mut TrayData as *mut u8, n) };
        if td.signature != 0x34753423 {
            return (0, TrayEvent::None);
        }
        let nid = td.nid;
        let hwnd = sext(nid.hwnd);
        // The guid field only exists in newer structure sizes.
        let has_guid = nid.flags & NIF_GUID != 0 && nid.cb_size >= 952;
        let guid = if has_guid { Some(nid.guid) } else { None };
        let idx = self.find(hwnd, nid.uid, guid);
        match td.message {
            NIM_ADD | NIM_MODIFY => {
                if td.message == NIM_ADD && idx.is_some() {
                    return (0, TrayEvent::None);
                }
                if td.message == NIM_MODIFY && idx.is_none() {
                    return (0, TrayEvent::None);
                }
                if idx.is_none() {
                    debug!("tray: icon added by {}", process_name(window_pid(hwnd)));
                }
                let i = match idx {
                    Some(i) => i,
                    None => {
                        let pid = window_pid(hwnd);
                        self.icons.push(TrayIcon { hwnd, uid: nid.uid, guid, cbmsg: 0, icon: 0, tip: String::new(), hidden: false, version: 0, show_tip: true, pid, key: icon_key(guid, pid, nid.uid) });
                        self.icons.len() - 1
                    }
                };
                let it = &mut self.icons[i];
                if nid.flags & NIF_MESSAGE != 0 {
                    it.cbmsg = nid.cbmsg;
                }
                if nid.flags & NIF_ICON != 0 {
                    let new = if nid.hicon != 0 { unsafe { CopyIcon(sext(nid.hicon)) } } else { 0 };
                    if it.icon != 0 {
                        unsafe { DestroyIcon(it.icon) };
                    }
                    it.icon = new;
                }
                if nid.flags & NIF_TIP != 0 {
                    it.tip = wstr(&nid.tip);
                }
                it.show_tip = it.version < 4 || nid.flags & NIF_SHOWTIP != 0;
                if nid.flags & NIF_STATE != 0 && nid.state_mask & NIS_HIDDEN != 0 {
                    it.hidden = nid.state & NIS_HIDDEN != 0;
                }
                let mut ev = TrayEvent::Changed;
                if nid.flags & NIF_INFO != 0 {
                    let body = wstr(&nid.info);
                    if !body.is_empty() {
                        let title = wstr(&nid.info_title);
                        let source = if it.tip.is_empty() { process_name(it.pid) } else { it.tip.lines().next().unwrap_or("").to_string() };
                        let mut n = notify::make(if title.is_empty() { &source } else { &title }, &body, &source, Action::Tray { hwnd, uid: it.uid, cbmsg: it.cbmsg, version: it.version });
                        n.level = match nid.info_flags & 0xF {
                            NIIF_WARNING => 1,
                            NIIF_ERROR => 2,
                            _ => 0,
                        };
                        n.silent = nid.info_flags & 0x10 /*NIIF_NOSOUND*/ != 0;
                        ev = TrayEvent::Balloon(n);
                    }
                }
                (1, ev)
            }
            NIM_DELETE => match idx {
                Some(i) => {
                    self.icons.remove(i);
                    (1, TrayEvent::Changed)
                }
                None => (0, TrayEvent::None),
            },
            NIM_SETVERSION => match idx {
                Some(i) => {
                    self.icons[i].version = nid.timeout_or_version;
                    (1, TrayEvent::None)
                }
                None => (0, TrayEvent::None),
            },
            NIM_SETFOCUS => (1, TrayEvent::None),
            _ => (0, TrayEvent::None),
        }
    }
    /// Drop icons whose owner window no longer exists.
    pub fn prune(&mut self) -> bool {
        let before = self.icons.len();
        self.icons.retain(|i| unsafe { IsWindow(i.hwnd) } != 0);
        before != self.icons.len()
    }
    pub fn visible(&self) -> impl Iterator<Item = (usize, &TrayIcon)> {
        self.icons.iter().enumerate().filter(|(_, i)| !i.hidden && i.icon != 0)
    }
}

/// Deliver a mouse event to the icon's owner, following the protocol version.
pub fn send_mouse(it: &TrayIcon, msg: u32, sx: i32, sy: i32) {
    if it.cbmsg == 0 {
        return;
    }
    unsafe {
        AllowSetForegroundWindow(it.pid);
        if it.version >= 4 {
            let wp = makelong(sx, sy) as usize;
            let lp = makelong(msg as i32, it.uid as i32);
            PostMessageW(it.hwnd, it.cbmsg, wp, lp);
            let extra = match msg {
                WM_LBUTTONUP => Some(NIN_SELECT),
                WM_RBUTTONUP => Some(WM_CONTEXTMENU),
                _ => None,
            };
            if let Some(e) = extra {
                PostMessageW(it.hwnd, it.cbmsg, wp, makelong(e as i32, it.uid as i32));
            }
        } else {
            PostMessageW(it.hwnd, it.cbmsg, it.uid as usize, msg as isize);
        }
    }
}

/// Tell a balloon's owner what happened to it (NIN_BALLOON*).
pub fn balloon_event(hwnd: isize, uid: u32, cbmsg: u32, version: u32, ev: u32) {
    if cbmsg == 0 || unsafe { IsWindow(hwnd) } == 0 {
        return;
    }
    unsafe {
        AllowSetForegroundWindow(window_pid(hwnd));
        if version >= 4 {
            let p = cursor_pos();
            PostMessageW(hwnd, cbmsg, makelong(p.x, p.y) as usize, makelong(ev as i32, uid as i32));
        } else {
            PostMessageW(hwnd, cbmsg, uid as usize, ev as isize);
        }
    }
}

/// Shell_NotifyIconGetRect support (WM_COPYDATA dwData = 3).
#[repr(C)]
struct IconIdentifier {
    magic: u32,
    message: u32,
    cb_size: u32,
    hwnd: u32,
    uid: u32,
    guid: GUID,
}
pub fn identify(data: &[u8]) -> Option<(u32, HWND, u32, GUID)> {
    if data.len() < std::mem::size_of::<IconIdentifier>() {
        return None;
    }
    let mut id: IconIdentifier = zeroed();
    unsafe { std::ptr::copy_nonoverlapping(data.as_ptr(), &mut id as *mut _ as *mut u8, std::mem::size_of::<IconIdentifier>()) };
    if id.magic != 0x34753423 {
        return None;
    }
    Some((id.message, sext(id.hwnd), id.uid, id.guid))
}

pub fn process_name(pid: u32) -> String {
    process_path(pid).map(|p| split_ext(file_name(&p)).0.to_string()).unwrap_or_default()
}
