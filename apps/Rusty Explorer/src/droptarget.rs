//! Files dropped on our windows from any program, through OLE (`IDropTarget`).
//!
//! `WM_DROPFILES` alone comes once the drop is over, and a program that unpacks into a temporary folder
//! for it (7-Zip, WinRAR) deletes that folder right then: the files were gone before they were copied. Here
//! such a program is only told that the drop is done when they are where they go. Everything else is copied
//! while the other program goes on.
//!
//! The window gets `WM_DROPPED` and gives its lParam to `taken`. `WM_DROPFILES` stays for programs that send
//! it by themselves.
use crate::clipfiles::{FormatEtc, StgMedium};
use crate::fileops;
use crate::sys::*;
use crate::transfer::Job;
use crate::util::*;
use core::ffi::c_void;
use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// Files were dropped: see `taken`.
pub const WM_DROPPED: u32 = WM_APP + 907;

struct Dropped {
    files: Vec<String>,
    /// In the window.
    at: POINT,
    job: Option<Arc<Job>>,
}

#[link(name = "ole32")]
extern "system" {
    fn RegisterDragDrop(h: HWND, target: *mut c_void) -> HRESULT;
    fn RevokeDragDrop(h: HWND) -> HRESULT;
}
#[link(name = "user32")]
extern "system" {
    fn MsgWaitForMultipleObjects(n: u32, handles: *const c_void, all: BOOL, ms: u32, mask: u32) -> u32;
}

const COPY: u32 = 1;
const CF_HDROP: u16 = 15;
const TYMED_HGLOBAL: u32 = 1;
const IID_IUNKNOWN: GUID = guid(0, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IDROPTARGET: GUID = guid(0x0000_0122, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
/// Windows' helper that draws the picture of what is dragged.
const CLSID_HELPER: GUID = guid(0x4657278A, 0x411B, 0x11D2, [0x83, 0x9A, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);
const IID_HELPER: GUID = guid(0x4657278B, 0x411B, 0x11D2, [0x83, 0x9A, 0x00, 0xC0, 0x4F, 0xD9, 0x18, 0xD0]);

#[repr(C)]
struct Target {
    vt: &'static Vt,
    refs: AtomicU32,
    hwnd: HWND,
    helper: Option<Com>,
    /// What is over the window has files.
    files: Cell<bool>,
}
#[repr(C)]
struct Vt {
    qi: unsafe extern "system" fn(*mut Target, *const GUID, *mut *mut c_void) -> HRESULT,
    add: unsafe extern "system" fn(*mut Target) -> u32,
    release: unsafe extern "system" fn(*mut Target) -> u32,
    enter: unsafe extern "system" fn(*mut Target, *mut c_void, u32, POINT, *mut u32) -> HRESULT,
    over: unsafe extern "system" fn(*mut Target, u32, POINT, *mut u32) -> HRESULT,
    leave: unsafe extern "system" fn(*mut Target) -> HRESULT,
    drop: unsafe extern "system" fn(*mut Target, *mut c_void, u32, POINT, *mut u32) -> HRESULT,
}
static VT: Vt = Vt { qi, add, release, enter, over, leave, drop: dropped };

unsafe extern "system" fn qi(this: *mut Target, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if *id == IID_IUNKNOWN || *id == IID_IDROPTARGET {
        add(this);
        *out = this as *mut c_void;
        return 0;
    }
    *out = std::ptr::null_mut();
    0x8000_4002u32 as i32 // E_NOINTERFACE
}
unsafe extern "system" fn add(this: *mut Target) -> u32 {
    (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
}
unsafe extern "system" fn release(this: *mut Target) -> u32 {
    let n = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if n == 0 {
        std::mem::drop(Box::from_raw(this));
    }
    n
}
fn hdrop() -> FormatEtc {
    FormatEtc { format: CF_HDROP, device: std::ptr::null_mut(), aspect: 1, index: -1, tymed: TYMED_HGLOBAL }
}
/// What the other program is told: always a copy, or it would delete the files itself after we moved them.
unsafe fn answer(this: *mut Target, effect: *mut u32) -> u32 {
    let e = if (*this).files.get() { *effect & COPY } else { 0 };
    *effect = e;
    e
}
unsafe extern "system" fn enter(this: *mut Target, data: *mut c_void, _keys: u32, at: POINT, effect: *mut u32) -> HRESULT {
    let has: unsafe extern "system" fn(*mut c_void, *const FormatEtc) -> HRESULT = vfn(data, 5);
    (*this).files.set(has(data, &hdrop()) == 0);
    let e = answer(this, effect);
    if let Some(h) = &(*this).helper {
        let f: unsafe extern "system" fn(*mut c_void, HWND, *mut c_void, *const POINT, u32) -> HRESULT = h.f(3);
        f(h.0, (*this).hwnd, data, &at, e);
    }
    0
}
unsafe extern "system" fn over(this: *mut Target, _keys: u32, at: POINT, effect: *mut u32) -> HRESULT {
    let e = answer(this, effect);
    if let Some(h) = &(*this).helper {
        let f: unsafe extern "system" fn(*mut c_void, *const POINT, u32) -> HRESULT = h.f(5);
        f(h.0, &at, e);
    }
    0
}
unsafe extern "system" fn leave(this: *mut Target) -> HRESULT {
    if let Some(h) = &(*this).helper {
        let f: unsafe extern "system" fn(*mut c_void) -> HRESULT = h.f(4);
        f(h.0);
    }
    0
}
unsafe extern "system" fn dropped(this: *mut Target, data: *mut c_void, _keys: u32, at: POINT, effect: *mut u32) -> HRESULT {
    let e = answer(this, effect);
    if let Some(h) = &(*this).helper {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *const POINT, u32) -> HRESULT = h.f(6);
        f(h.0, data, &at, e);
    }
    if e == 0 {
        return 0;
    }
    let hwnd = (*this).hwnd;
    // (an archive program unpacks the files now)
    let mut m = StgMedium { tymed: 0, data: std::ptr::null_mut(), release: std::ptr::null_mut() };
    let get: unsafe extern "system" fn(*mut c_void, *const FormatEtc, *mut StgMedium) -> HRESULT = vfn(data, 3);
    let hr = get(data, &hdrop(), &mut m);
    if hr < 0 || m.data.is_null() {
        warn!("drop: the other program didn't give its files (0x{hr:X})");
        *effect = 0;
        return 0;
    }
    let files = fileops::hdrop_files(m.data as HDROP);
    std::mem::drop(m);
    let mut p = at;
    ScreenToClient(hwnd, &mut p);
    let mut d = Dropped { files, at: p, job: None };
    if fileops::dragging() || !d.files.iter().any(|f| is_temporary(f)) {
        post_box(hwnd, WM_DROPPED, 0, d);
        return 0;
    }
    SendMessageW(hwnd, WM_DROPPED, 1, &mut d as *mut Dropped as isize);
    if let Some(job) = d.job {
        debug!("drop: files of a temporary folder: the other program waits for the transfer");
        wait(hwnd, &job);
    }
    0
}

/// In a folder for temporary files, which whoever made them may delete at any time.
fn is_temporary(path: &str) -> bool {
    let p = path.to_lowercase();
    let temp = std::env::temp_dir().to_string_lossy().to_lowercase();
    let temp = temp.trim_end_matches('\\');
    p.contains("\\appdata\\local\\temp\\") || (temp.len() > 3 && p.strip_prefix(temp).is_some_and(|r| r.starts_with('\\')))
}
/// Until the transfer ends, with our windows alive.
unsafe fn wait(hwnd: HWND, job: &Job) {
    while !job.is_finished() && IsWindow(hwnd) != 0 {
        MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 30, 0x04FF /*QS_ALLINPUT*/);
        let mut m: MSG = zeroed();
        while PeekMessageW(&mut m, 0, 0, 0, 1) != 0 {
            if m.message == WM_QUIT {
                PostQuitMessage(m.wParam as i32);
                return;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

/// `WM_DROPPED` came: `f` gets the files and where in the window, and says what transfer it started.
pub fn taken(wp: WPARAM, lp: LPARAM, f: impl FnOnce(Vec<String>, POINT) -> Option<Arc<Job>>) {
    if wp == 1 {
        let d = unsafe { &mut *(lp as *mut Dropped) };
        d.job = f(std::mem::take(&mut d.files), d.at);
    } else {
        let d = *unsafe { take_box::<Dropped>(lp) };
        f(d.files, d.at);
    }
}
/// Files can be dropped on this window. On its thread, which must have called `com_init`.
pub fn register(hwnd: HWND) {
    unsafe {
        let mut p = std::ptr::null_mut();
        let helper = (CoCreateInstance(&CLSID_HELPER, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_HELPER, &mut p) == 0 && !p.is_null()).then(|| Com(p));
        let t = Box::into_raw(Box::new(Target { vt: &VT, refs: AtomicU32::new(1), hwnd, helper, files: Cell::new(false) }));
        let hr = RegisterDragDrop(hwnd, t as *mut c_void);
        if hr < 0 {
            warn!("drop: RegisterDragDrop failed (0x{hr:X}); using WM_DROPFILES");
        }
        // (OLE keeps its own reference)
        release(t);
    }
}
/// Before the window goes.
pub fn unregister(hwnd: HWND) {
    unsafe { RevokeDragDrop(hwnd) };
}
