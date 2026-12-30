//! What apps show on their own taskbar button: a small icon over it (the number of unread messages) and a progress.
//!
//! They ask for it through Windows' ITaskbarList3 (explorerframe.dll, in the app's process), which looks for the window
//! that the property "TaskbandHWND" of the taskbar names and sends it messages. Without that property its HrInit fails,
//! and most apps then never ask for anything. A button that is new is announced with "TaskbarButtonCreated": apps wait
//! for it. The attention an app asks for (FlashWindowEx) comes through the shell hook instead, in taskbar.rs.
//!
//! The same way they give the preview of their window buttons (play, pause), a tip, the part of the window to show, and
//! a preview for each of their tabs: preview.rs asks for these.

use crate::sys::*;
use crate::taskbar;
use crate::util::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::OnceLock;

#[link(name = "user32")]
extern "system" {
    fn RemovePropW(h: HWND, name: *const u16) -> HANDLE;
}
#[link(name = "kernel32")]
extern "system" {
    fn VirtualQuery(at: *const c_void, info: *mut MemoryInfo, n: usize) -> usize;
}
#[link(name = "comctl32")]
extern "system" {
    fn ImageList_Read(stream: *mut c_void) -> HIMAGELIST;
    fn ImageList_Destroy(il: HIMAGELIST) -> BOOL;
}
#[link(name = "shlwapi")]
extern "system" {
    fn SHCreateMemStream(init: *const u8, len: u32) -> *mut c_void;
}
#[repr(C)]
struct MemoryInfo {
    base: usize,
    allocation: usize,
    allocation_protect: u32,
    partition: u16,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

const PROPERTY: &str = "TaskbandHWND";
/// On a window that its app took off the taskbar (ITaskbarList::DeleteTab).
const DELETED: &str = "ITaskList_Deleted";
/// On the window that stands for a tab (RegisterTab): the app's window. An atom, not a name.
const TAB_OF: *const u16 = 0xA91B as *const u16;
// wParam is the app's window
const PROGRESS_VALUE: u32 = WM_USER + 64; // lParam: 0..=FULL
const PROGRESS_STATE: u32 = WM_USER + 65; // lParam: TBPF_*
const OVERLAY_ICON: u32 = WM_USER + 79; // lParam: an icon, the app's again once we answer
const OVERLAY_TEXT: u32 = WM_USER + 85; // lParam: its description, in shared memory the app frees
const TAB_ADDED: u32 = WM_USER + 67; // wParam: the tab's window, lParam: the app's
const TAB_FLAGS: u32 = WM_USER + 87; // wParam: the tab's window, lParam: STPF_*
// lParam: shared memory of our process, which the app frees when we answer
const TOOLS_ADD: u32 = WM_USER + 76;
const TOOLS_UPDATE: u32 = WM_USER + 77;
const TOOLS_IMAGES: u32 = WM_USER + 78;
const TIP: u32 = WM_USER + 80; // 0: none
const CLIP: u32 = WM_USER + 81; // 0: all of it
const FULL: u32 = 0xFFFE;

// THUMBBUTTONFLAGS
pub const TOOL_DISABLED: u32 = 1;
pub const TOOL_CLOSES: u32 = 2;
pub const TOOL_HIDDEN: u32 = 8;
pub const TOOL_PASSIVE: u32 = 16;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Progress {
    /// Something is going on, without saying how much is left.
    Busy,
    Normal(u32),
    Error(u32),
    Paused(u32),
}

/// A button under the preview of a window.
#[derive(Clone, Default)]
pub struct Tool {
    pub id: u32,
    /// Ours: don't keep it.
    pub icon: HICON,
    pub tip: String,
    pub flags: u32,
    /// Its place in the app's pictures, for a button without an icon of its own.
    image: Option<i32>,
}

#[derive(Default)]
struct Status {
    tools: Vec<Tool>,
    images: HIMAGELIST,
    tip: String,
    clip: Option<RECT>,
    tab_flags: u32,
    badge: HICON,
    state: u32,
    /// In percent.
    value: u32,
}
impl Drop for Status {
    fn drop(&mut self) {
        if self.badge != 0 {
            unsafe { DestroyIcon(self.badge) };
        }
        for t in &self.tools {
            if t.icon != 0 {
                unsafe { DestroyIcon(t.icon) };
            }
        }
        if self.images != 0 {
            unsafe { ImageList_Destroy(self.images) };
        }
    }
}
impl Status {
    /// What an app says about its buttons. An update only has the parts that change.
    fn set_tools(&mut self, new: &[u8]) {
        const SIZE: usize = 0x21C;
        let at = |b: &[u8], o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]);
        let count = new.get(..4).map_or(0, |b| at(b, 0) as usize).min(7);
        for b in new.get(4..).unwrap_or(&[]).chunks_exact(SIZE).take(count) {
            let (mask, id) = (at(b, 0), at(b, 4));
            let i = match self.tools.iter().position(|t| t.id == id) {
                Some(i) => i,
                None if self.tools.len() < 7 => {
                    self.tools.push(Tool { id, ..Default::default() });
                    self.tools.len() - 1
                }
                None => continue,
            };
            let t = &mut self.tools[i];
            let icon = if mask & 2 != 0 { Some(unsafe { CopyIcon(at(b, 12) as i32 as HICON) }) } else { None };
            if icon.is_some() || mask & 1 != 0 {
                if t.icon != 0 {
                    unsafe { DestroyIcon(t.icon) };
                }
                t.icon = icon.unwrap_or(0);
                t.image = if icon.is_none() { Some(at(b, 8) as i32) } else { None };
            }
            if mask & 4 != 0 {
                let s: Vec<u16> = b[16..16 + 520].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                t.tip = from_wz(&s);
            }
            if mask & 8 != 0 {
                t.flags = at(b, 0x218);
            }
        }
        self.take_images();
    }
    /// Give the buttons without an icon theirs, when the pictures are there.
    fn take_images(&mut self) {
        for t in self.tools.iter_mut().filter(|t| t.icon == 0) {
            if let Some(i) = t.image.filter(|&i| i >= 0 && self.images != 0) {
                t.icon = unsafe { ImageList_GetIcon(self.images, i, ILD_TRANSPARENT) };
            }
        }
    }
}

thread_local! {
    // the taskbar's thread; by window and not in its Task, which comes and goes with the button
    static ALL: RefCell<HashMap<HWND, Status>> = RefCell::new(HashMap::new());
    static BAND: Cell<HWND> = const { Cell::new(0) };
}

fn message(name: &str) -> u32 {
    unsafe { RegisterWindowMessageW(wz(name).as_ptr()) }
}

/// A copy of the memory an app shares with us (SHAllocShared in our name), at most `max` bytes of it.
fn shared(handle: LPARAM, max: usize) -> Option<Vec<u8>> {
    type Lock = unsafe extern "system" fn(isize, u32) -> *mut u8;
    type Unlock = unsafe extern "system" fn(*mut u8) -> BOOL;
    if handle == 0 {
        return None;
    }
    let find = |name: &[u8], ordinal| dynproc("shell32.dll", name).or_else(|| dynord("shlwapi.dll", ordinal));
    unsafe {
        let lock: Lock = std::mem::transmute(find(b"SHLockShared\0", 8)?);
        let unlock: Unlock = std::mem::transmute(find(b"SHUnlockShared\0", 9)?);
        let p = lock(handle, GetCurrentProcessId());
        if p.is_null() {
            return None;
        }
        // any program can send these: never read past the end of what is there
        let mut info: MemoryInfo = zeroed();
        let known = VirtualQuery(p as *const c_void, &mut info, std::mem::size_of::<MemoryInfo>()) != 0;
        let n = if known { (info.base + info.size).saturating_sub(p as usize).min(max) } else { 0 };
        let v = std::slice::from_raw_parts(p, n).to_vec();
        unlock(p);
        Some(v)
    }
}

struct Band;
impl Wnd for Band {
    fn handle(&mut self, _hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        static HOOK: OnceLock<u32> = OnceLock::new();
        let app = wp as HWND;
        match msg {
            OVERLAY_ICON => {
                let badge = if lp != 0 && unsafe { IsWindow(app) } != 0 { unsafe { CopyIcon(lp as HICON) } } else { 0 };
                change(app, |s| {
                    if s.badge != 0 {
                        unsafe { DestroyIcon(s.badge) };
                    }
                    s.badge = badge;
                    true
                });
            }
            OVERLAY_TEXT => {}
            TOOLS_ADD | TOOLS_UPDATE => {
                if let Some(b) = shared(lp, 4 + 7 * 0x21C) {
                    preview_of(app, |s| s.set_tools(&b));
                }
            }
            TOOLS_IMAGES => {
                // its size, then what ImageList_Write writes
                let b = shared(lp, 4 << 20).unwrap_or_default();
                let n = b.get(..4).map_or(0, |n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize);
                if let Some(data) = b.get(4..4 + n).filter(|d| !d.is_empty()) {
                    let p = unsafe { SHCreateMemStream(data.as_ptr(), data.len() as u32) };
                    if !p.is_null() {
                        let stream = Com(p);
                        let images = unsafe { ImageList_Read(stream.0) };
                        preview_of(app, |s| {
                            if s.images != 0 {
                                unsafe { ImageList_Destroy(s.images) };
                            }
                            s.images = images;
                            for t in s.tools.iter_mut().filter(|t| t.image.is_some() && t.icon != 0) {
                                unsafe { DestroyIcon(t.icon) };
                                t.icon = 0;
                            }
                            s.take_images();
                        });
                    }
                }
            }
            TIP => {
                let b = shared(lp, 2048).unwrap_or_default();
                let s: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).chain([0]).collect();
                preview_of(app, |st| st.tip = from_wz(&s));
            }
            CLIP => {
                let b = shared(lp, 16).filter(|b| b.len() == 16);
                let at = |b: &[u8], i: usize| i32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
                let r = b.map(|b| RECT { left: at(&b, 0), top: at(&b, 4), right: at(&b, 8), bottom: at(&b, 12) });
                preview_of(app, |s| s.clip = r.filter(|r| r.right > r.left && r.bottom > r.top));
            }
            TAB_FLAGS => preview_of(app, |s| s.tab_flags = lp as u32),
            // the window of a tab isn't a window with a button of its own
            TAB_ADDED => {
                unsafe { PostMessageW(taskbar::primary(), *HOOK.get_or_init(|| message("SHELLHOOK")), HSHELL_WINDOWDESTROYED, wp as LPARAM) };
            }
            PROGRESS_VALUE => {
                let value = (lp as u32).min(FULL) * 100 / FULL;
                change(app, |s| {
                    // (an amount alone is a normal progress, and ends one that didn't know it)
                    let state = if s.state <= 1 { 2 } else { s.state };
                    let new = (s.state, s.value) != (state, value);
                    (s.state, s.value) = (state, value);
                    new
                });
            }
            PROGRESS_STATE => change(app, |s| {
                let new = s.state != lp as u32;
                s.state = lp as u32;
                if s.state == 0 {
                    s.value = 0;
                }
                new
            }),
            // AddTab (1) and DeleteTab (2), sent here as the shell hook's messages. Posted: the taskbar may be
            // in the middle of something.
            m if (wp == HSHELL_WINDOWCREATED || wp == HSHELL_WINDOWDESTROYED) && m == *HOOK.get_or_init(|| message("SHELLHOOK")) => {
                unsafe { PostMessageW(taskbar::primary(), msg, wp, lp) };
            }
            _ => return None,
        }
        Some(0)
    }
}

/// `f` says whether there is something new to draw.
fn change(app: HWND, f: impl FnOnce(&mut Status) -> bool) {
    if unsafe { IsWindow(app) } == 0 {
        return;
    }
    if ALL.with(|a| f(a.borrow_mut().entry(app).or_default())) {
        taskbar::repaint_all();
    }
}

/// The same for what is only seen in a preview.
fn preview_of(app: HWND, f: impl FnOnce(&mut Status)) {
    if unsafe { IsWindow(app) } != 0 {
        ALL.with(|a| f(a.borrow_mut().entry(app).or_default()));
        crate::preview::renew(app);
    }
}

/// For the main taskbar: from here on apps find us.
pub fn start(bar: HWND, buttons: &[HWND]) {
    const CLASS: &str = "RustyExplorer_Taskband";
    register_class::<Band>(CLASS, 0, IDC_ARROW);
    let h = create_window(Band, CLASS, "", WS_CHILD, 0, 0, 0, 0, 0, bar);
    if h == 0 {
        return;
    }
    // (apps with fewer rights than us, too)
    let ours = [PROGRESS_VALUE, PROGRESS_STATE, OVERLAY_ICON, OVERLAY_TEXT, TOOLS_ADD, TOOLS_UPDATE, TOOLS_IMAGES, TIP, CLIP, TAB_ADDED, TAB_FLAGS];
    for m in ours.into_iter().chain([message("SHELLHOOK")]) {
        unsafe { ChangeWindowMessageFilterEx(h, m, MSGFLT_ALLOW, std::ptr::null_mut()) };
    }
    BAND.set(h);
    unsafe { SetPropW(bar, wz(PROPERTY).as_ptr(), h) };
    buttons.iter().for_each(|&b| button_made(b));
}
pub fn stop(bar: HWND) {
    unsafe { RemovePropW(bar, wz(PROPERTY).as_ptr()) };
    BAND.set(0);
}

/// Tell the app that its window has a button now.
pub fn button_made(app: HWND) {
    if BAND.get() != 0 {
        unsafe { PostMessageW(app, message("TaskbarButtonCreated"), 0, 0) };
    }
}
/// The app took this window off the taskbar, or it only stands for a tab of another one.
pub fn is_deleted(app: HWND) -> bool {
    unsafe { GetPropW(app, wz(DELETED).as_ptr()) != 0 || GetPropW(app, TAB_OF) != 0 }
}

// ------------------------------------------------------------------ previews
pub struct Tab {
    pub hwnd: HWND,
    /// Its picture is the one of the app's window.
    pub shows_app: bool,
}
/// The tabs an app registered for its window, in its order. explorerframe.dll keeps the list in the properties of that
/// window: numbers of windows, and among them the one in use.
pub fn tabs(app: HWND) -> Vec<Tab> {
    #[repr(C)]
    struct Key(GUID, u32);
    const STORE: GUID = guid(0x886D8EEB, 0x8CF2, 0x4446, [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99]);
    const fn key(pid: u32) -> Key {
        Key(guid(0x57086C23, 0x86C6, 0x478F, [0xAF, 0xB2, 0x23, 0x61, 0x88, 0xC8, 0xF4, 0x7F]), pid)
    }
    let values = |pid: u32| -> Vec<u32> {
        unsafe {
            let mut p = std::ptr::null_mut();
            if SHGetPropertyStoreForWindow(app, &STORE, &mut p) != 0 || p.is_null() {
                return vec![];
            }
            let store = Com(p);
            let get: unsafe extern "system" fn(*mut c_void, *const Key, *mut c_void) -> HRESULT = store.f(5);
            let mut pv = [0u64; 3];
            if get(store.0, &key(pid), pv.as_mut_ptr() as *mut c_void) != 0 {
                return vec![];
            }
            let v = match pv[0] as u16 {
                0x13 /*VT_UI4*/ => vec![pv[1] as u32],
                0x1013 /*a list of them*/ if pv[2] != 0 => std::slice::from_raw_parts(pv[2] as *const u32, (pv[1] as u32).min(100) as usize).to_vec(),
                _ => vec![],
            };
            PropVariantClear(pv.as_mut_ptr() as *mut c_void);
            v
        }
    };
    let there = |n: u32| {
        let h = n as i32 as HWND;
        (unsafe { IsWindow(h) != 0 && GetPropW(h, TAB_OF) as u32 == app as u32 }).then_some(h)
    };
    let list: Vec<HWND> = values(3).into_iter().filter_map(there).collect();
    if list.is_empty() {
        return vec![];
    }
    let active = values(2).first().map_or(0, |&n| n as i32 as HWND);
    let flags = |h: HWND| ALL.with(|a| a.borrow().get(&h).map_or(0, |s| s.tab_flags));
    list.into_iter()
        .map(|hwnd| {
            let f = flags(hwnd);
            Tab { hwnd, shows_app: f & 1 != 0 || f & 2 != 0 && hwnd == active }
        })
        .collect()
}
/// The buttons under a window's preview.
pub fn tools(app: HWND) -> Vec<Tool> {
    ALL.with(|a| a.borrow().get(&app).map(|s| s.tools.iter().filter(|t| t.flags & TOOL_HIDDEN == 0).cloned().collect())).unwrap_or_default()
}
/// The tip of a window's preview, and the only part of the window to show (in its client area).
pub fn tip(app: HWND) -> String {
    ALL.with(|a| a.borrow().get(&app).map(|s| s.tip.clone())).unwrap_or_default()
}
pub fn clip(app: HWND) -> Option<RECT> {
    ALL.with(|a| a.borrow().get(&app).and_then(|s| s.clip))
}
/// One of the buttons was clicked.
pub fn press(app: HWND, id: u32) {
    const CLICKED: usize = 0x1800; // THBN_CLICKED
    unsafe {
        AllowSetForegroundWindow(window_pid(app));
        PostMessageW(app, WM_COMMAND, CLICKED << 16 | (id as usize & 0xFFFF), 0);
    }
}
/// Forget the windows that are gone.
pub fn clean() {
    ALL.with(|a| a.borrow_mut().retain(|&h, _| unsafe { IsWindow(h) } != 0));
}

/// The icon over the button of these windows (0: none) and their progress. The icon is ours: don't keep it.
pub fn of(windows: &[HWND]) -> (HICON, Option<Progress>) {
    ALL.with(|a| {
        let a = a.borrow();
        let all = || windows.iter().filter_map(|h| a.get(h));
        let badge = all().map(|s| s.badge).find(|&b| b != 0).unwrap_or(0);
        let progress = all().find_map(|s| match s.state {
            0 => None,
            s1 if s1 & 4 != 0 => Some(Progress::Error(s.value)),
            s1 if s1 & 8 != 0 => Some(Progress::Paused(s.value)),
            s1 if s1 & 2 != 0 => Some(Progress::Normal(s.value)),
            _ => Some(Progress::Busy),
        });
        // Windows' switch "Show badges on taskbar apps"
        let shown = badge == 0 || reg_get_dword(HKEY_CURRENT_USER, "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced", "TaskbarBadges") != Some(0);
        (if shown { badge } else { 0 }, progress)
    })
}
