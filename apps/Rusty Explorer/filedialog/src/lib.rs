//! Rusty Explorer's Open / Save As dialogs for every app.
//!
//! Windows' file dialogs are COM objects (CLSID_FileOpenDialog, CLSID_FileSaveDialog) that live
//! in comdlg32.dll inside each app. Rusty Explorer registers this DLL for those two classes per
//! user (HKCU\Software\Classes\CLSID, see rusty-explorer's `filedialog.rs`), so apps create our
//! object instead. It wraps the real dialog:
//!
//! * every call is passed on to the real dialog too, so it always has the same state, and is
//!   recorded (file types, title, folder, file name, custom controls...);
//! * `Show` starts `rusty-explorer.exe --pick` with what was recorded and runs a modal loop
//!   while the picker is open. The picker reports folder, selection, type and control changes
//!   and the final choice back (WM_COPYDATA, see proto.rs), and the app's event handlers
//!   (IFileDialogEvents / IFileDialogControlEvents) are called from here, on the app's thread;
//! * results (GetResult, GetResults, GetFileName...) come from the picker's choice.
//!
//! When the picker cannot run (turned off, not found, an unsupported request), `Show` shows the
//! real Windows dialog instead. Panics never cross into the app: every entry point catches them.
#![allow(non_snake_case, clippy::missing_safety_doc, clippy::upper_case_acronyms)]
// LNK4104 on the COM exports (they are meant to be found with GetProcAddress)
#![allow(linker_messages)]

mod proto;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};

type HRESULT = i32;
type HWND = isize;
type HANDLE = isize;
type BOOL = i32;
type PCWSTR = *const u16;
type PWSTR = *mut u16;

const S_OK: HRESULT = 0;
const S_FALSE: HRESULT = 1;
const E_NOTIMPL: HRESULT = 0x8000_4001u32 as i32;
const E_NOINTERFACE: HRESULT = 0x8000_4002u32 as i32;
const E_POINTER: HRESULT = 0x8000_4003u32 as i32;
const E_FAIL: HRESULT = 0x8000_4005u32 as i32;
const E_UNEXPECTED: HRESULT = 0x8000_FFFFu32 as i32;
const E_INVALIDARG: HRESULT = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: HRESULT = 0x8007_000Eu32 as i32;
const CLASS_E_NOAGGREGATION: HRESULT = 0x8004_0110u32 as i32;
const CLASS_E_CLASSNOTAVAILABLE: HRESULT = 0x8004_0111u32 as i32;
const HR_CANCELLED: HRESULT = 0x8007_04C7u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GUID(u32, u16, u16, [u8; 8]);

const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> GUID {
    GUID(a, b, c, d)
}

const IID_IUNKNOWN: GUID = guid(0x00000000, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_ICLASSFACTORY: GUID = guid(0x00000001, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IOLEWINDOW: GUID = guid(0x00000114, 0, 0, [0xC0, 0, 0, 0, 0, 0, 0, 0x46]);
const IID_IMODALWINDOW: GUID = guid(0xb4db1657, 0x70d7, 0x485e, [0x8e, 0x3e, 0x6f, 0xcb, 0x5a, 0x5c, 0x18, 0x02]);
const IID_IFILEDIALOG: GUID = guid(0x42f85136, 0xdb7e, 0x439c, [0x85, 0xf1, 0xe4, 0x07, 0x5d, 0x13, 0x5f, 0xc8]);
const IID_IFILEOPENDIALOG: GUID = guid(0xd57c7288, 0xd4ad, 0x4768, [0xbe, 0x02, 0x9d, 0x96, 0x95, 0x32, 0xd9, 0x60]);
const IID_IFILESAVEDIALOG: GUID = guid(0x84bccd23, 0x5fde, 0x4cdb, [0xae, 0xa4, 0xaf, 0x64, 0xb8, 0x3d, 0x78, 0xab]);
const IID_IFILEDIALOG2: GUID = guid(0x61744fc7, 0x85b5, 0x4791, [0xa9, 0xb0, 0x27, 0x22, 0x76, 0x30, 0x9b, 0x13]);
const IID_IFILEDIALOGCUSTOMIZE: GUID = guid(0xe6fdd21a, 0x163f, 0x4975, [0x9c, 0x8c, 0xa6, 0x9f, 0x1b, 0xa3, 0x70, 0x34]);
const IID_IFILEDIALOGCONTROLEVENTS: GUID = guid(0x36116642, 0xd713, 0x4b97, [0x9b, 0x83, 0x74, 0x84, 0xa9, 0xd0, 0x04, 0x33]);
const IID_ISHELLITEM: GUID = guid(0x43826d1e, 0xe718, 0x42ee, [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe]);
pub const CLSID_FILEOPENDIALOG: GUID = guid(0xDC1C5A9C, 0xE88A, 0x4dde, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]);
pub const CLSID_FILESAVEDIALOG: GUID = guid(0xC0B4E2F3, 0xBA21, 0x4773, [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B]);

// ------------------------------------------------------------------ Win32

#[repr(C)]
struct COPYDATASTRUCT {
    dwData: usize,
    cbData: u32,
    lpData: *const c_void,
}

#[repr(C)]
struct MSG {
    hwnd: HWND,
    message: u32,
    wParam: usize,
    lParam: isize,
    time: u32,
    pt: [i32; 2],
    private: u32,
}

#[repr(C)]
struct WNDCLASSW {
    style: u32,
    proc_: unsafe extern "system" fn(HWND, u32, usize, isize) -> isize,
    cls: i32,
    wnd: i32,
    inst: HANDLE,
    icon: HANDLE,
    cursor: HANDLE,
    bg: HANDLE,
    menu: PCWSTR,
    name: PCWSTR,
}

#[repr(C)]
struct STARTUPINFOW {
    cb: u32,
    _r: [usize; 3],
    _d: [u32; 8],
    flags: u32,
    show: u16,
    _c: u16,
    _p: [usize; 4],
}

#[repr(C)]
struct PROCESS_INFORMATION {
    process: HANDLE,
    thread: HANDLE,
    pid: u32,
    tid: u32,
}

#[repr(C)]
struct FILTERSPEC {
    name: PCWSTR,
    spec: PCWSTR,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(wc: *const WNDCLASSW) -> u16;
    fn CreateWindowExW(ex: u32, cls: PCWSTR, title: PCWSTR, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HANDLE, inst: HANDLE, param: *mut c_void) -> HWND;
    fn DestroyWindow(h: HWND) -> BOOL;
    fn DefWindowProcW(h: HWND, m: u32, w: usize, l: isize) -> isize;
    #[cfg_attr(target_arch = "x86", link_name = "SetWindowLongW")]
    fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize;
    #[cfg_attr(target_arch = "x86", link_name = "GetWindowLongW")]
    fn GetWindowLongPtrW(h: HWND, i: i32) -> isize;
    fn PeekMessageW(m: *mut MSG, h: HWND, a: u32, b: u32, remove: u32) -> BOOL;
    fn TranslateMessage(m: *const MSG) -> BOOL;
    fn DispatchMessageW(m: *const MSG) -> isize;
    fn PostQuitMessage(code: i32);
    fn MsgWaitForMultipleObjects(n: u32, h: *const HANDLE, all: BOOL, ms: u32, mask: u32) -> u32;
    fn EnableWindow(h: HWND, enable: BOOL) -> BOOL;
    fn IsWindow(h: HWND) -> BOOL;
    fn IsWindowEnabled(h: HWND) -> BOOL;
    fn SetForegroundWindow(h: HWND) -> BOOL;
    fn SendMessageTimeoutW(h: HWND, m: u32, w: usize, l: isize, flags: u32, ms: u32, out: *mut usize) -> isize;
    fn ChangeWindowMessageFilterEx(h: HWND, m: u32, action: u32, p: *mut c_void) -> BOOL;
    fn AllowSetForegroundWindow(pid: u32) -> BOOL;
    fn GetAncestor(h: HWND, flags: u32) -> HWND;
    fn SetPropW(h: HWND, name: PCWSTR, data: HANDLE) -> BOOL;
    fn RemovePropW(h: HWND, name: PCWSTR) -> HANDLE;
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(p: PCWSTR) -> HANDLE;
    fn GetProcAddress(m: HANDLE, name: *const u8) -> *const c_void;
    fn GetSystemDirectoryW(buf: *mut u16, n: u32) -> u32;
    fn GetModuleFileNameW(m: HANDLE, buf: *mut u16, n: u32) -> u32;
    fn GetModuleHandleExW(flags: u32, addr: *const c_void, out: *mut HANDLE) -> BOOL;
    fn CreateProcessW(app: PCWSTR, cmd: *mut u16, pa: *mut c_void, ta: *mut c_void, inherit: BOOL, flags: u32, env: *mut c_void, dir: PCWSTR, si: *mut STARTUPINFOW, pi: *mut PROCESS_INFORMATION) -> BOOL;
    fn CloseHandle(h: HANDLE) -> BOOL;
    fn TerminateProcess(h: HANDLE, code: u32) -> BOOL;
    fn GetCurrentProcessId() -> u32;
    fn GetTickCount64() -> u64;
    fn GetLastError() -> u32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemAlloc(n: usize) -> *mut c_void;
    fn CoTaskMemFree(p: *mut c_void);
}

#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(path: PCWSTR, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    fn SHParseDisplayName(name: PCWSTR, bc: *mut c_void, pidl: *mut *mut c_void, sfgao_in: u32, sfgao_out: *mut u32) -> HRESULT;
    fn SHCreateShellItemArrayFromIDLists(n: u32, pidls: *const *const c_void, out: *mut *mut c_void) -> HRESULT;
    fn SHSimpleIDListFromPath(path: PCWSTR) -> *mut c_void;
    fn SHCreateItemFromIDList(pidl: *const c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}

#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(key: isize, sub: PCWSTR, value: PCWSTR, flags: u32, ty: *mut u32, data: *mut c_void, n: *mut u32) -> u32;
}

const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
const WM_COPYDATA: u32 = 0x004A;
const WM_QUIT: u32 = 0x0012;
const GWLP_USERDATA: i32 = -21;
const HWND_MESSAGE: HWND = -3;
const PM_REMOVE: u32 = 1;
const QS_ALLINPUT: u32 = 0x04FF;
const SMTO_ABORTIFHUNG: u32 = 2;
const MSGFLT_ALLOW: u32 = 1;
const GA_ROOT: u32 = 2;

fn wz(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn from_wz(p: PCWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// A CoTaskMemAlloc'd copy of `s` (the caller frees it).
fn co_string(s: &str) -> PWSTR {
    let w = wz(s);
    unsafe {
        let p = CoTaskMemAlloc(w.len() * 2) as PWSTR;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
        }
        p
    }
}

fn reg_string(sub: &str, value: &str) -> Option<String> {
    let mut buf = vec![0u16; 1024];
    let mut n = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wz(sub).as_ptr(), wz(value).as_ptr(), 0x2 /* RRF_RT_REG_SZ */, std::ptr::null_mut(), buf.as_mut_ptr() as *mut c_void, &mut n) };
    if r != 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn reg_dword(sub: &str, value: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, wz(sub).as_ptr(), wz(value).as_ptr(), 0x10 /* RRF_RT_REG_DWORD */, std::ptr::null_mut(), &mut v as *mut u32 as *mut c_void, &mut n) };
    (r == 0).then_some(v)
}

pub const SETTINGS_KEY: &str = r"Software\RustyExplorer\FileDialog";

fn module_path(m: HANDLE) -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetModuleFileNameW(m, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn own_module() -> HANDLE {
    let mut m: HANDLE = 0;
    unsafe { GetModuleHandleExW(0x4 | 0x2, own_module as *const c_void, &mut m) };
    m
}

fn host_exe() -> String {
    let p = module_path(0);
    p.rsplit('\\').next().unwrap_or("").to_ascii_lowercase()
}

// ------------------------------------------------------------------ log

/// `%LOCALAPPDATA%\RustyExplorer\logs\filedialog.log`, shared by every app (kept small).
fn log(msg: &str) {
    use std::io::Write;
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return };
    let dir = format!(r"{}\RustyExplorer\logs", base);
    let path = format!(r"{}\filedialog.log", dir);
    if std::fs::metadata(&path).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let _ = std::fs::rename(&path, format!(r"{}\filedialog.old.log", dir));
    }
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = writeln!(f, "{} [{} {} {}-bit] {}", secs, host_exe(), unsafe { GetCurrentProcessId() }, std::mem::size_of::<usize>() * 8, msg);
    }
}

/// Run an entry point; a panic becomes E_FAIL (and a log line) instead of unwinding into the app.
fn guard(what: &str, f: impl FnOnce() -> HRESULT) -> HRESULT {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(hr) => hr,
        Err(e) => {
            let m = e.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| e.downcast_ref::<String>().cloned()).unwrap_or_default();
            log(&format!("panic in {}: {}", what, m));
            E_FAIL
        }
    }
}

// ------------------------------------------------------------------ COM helpers

/// Call vtable slot `slot` of COM object `obj` as `F`.
macro_rules! vcall {
    ($obj:expr, $slot:expr, fn($($t:ty),*) -> $r:ty, $($a:expr),*) => {{
        let o = $obj as *mut c_void;
        let vt = *(o as *const *const usize);
        let f: unsafe extern "system" fn(*mut c_void, $($t),*) -> $r = std::mem::transmute(*vt.add($slot));
        f(o, $($a),*)
    }};
}

unsafe fn release(p: *mut c_void) {
    if !p.is_null() {
        vcall!(p, 2, fn() -> u32,);
    }
}
unsafe fn add_ref(p: *mut c_void) {
    if !p.is_null() {
        vcall!(p, 1, fn() -> u32,);
    }
}
unsafe fn query(p: *mut c_void, iid: &GUID) -> *mut c_void {
    let mut out: *mut c_void = std::ptr::null_mut();
    if p.is_null() || vcall!(p, 0, fn(*const GUID, *mut *mut c_void) -> HRESULT, iid, &mut out) < 0 {
        return std::ptr::null_mut();
    }
    out
}

/// File system path of an IShellItem, or its parsing name (`::{CLSID}` for virtual folders).
unsafe fn item_path(item: *mut c_void) -> Option<String> {
    if item.is_null() {
        return None;
    }
    for sigdn in [0x8005_8000u32 /* FILESYSPATH */, 0x8002_8000 /* DESKTOPABSOLUTEPARSING */] {
        let mut p: PWSTR = std::ptr::null_mut();
        if vcall!(item, 5, fn(u32, *mut PWSTR) -> HRESULT, sigdn, &mut p) >= 0 && !p.is_null() {
            let s = from_wz(p);
            CoTaskMemFree(p as *mut c_void);
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}

unsafe fn shell_item(path: &str) -> Result<*mut c_void, HRESULT> {
    let mut out: *mut c_void = std::ptr::null_mut();
    let mut hr = SHCreateItemFromParsingName(wz(path).as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEM, &mut out);
    if hr < 0 || out.is_null() {
        // a file that doesn't exist yet (Save As): a simple ID list stands for it
        let pidl = SHSimpleIDListFromPath(wz(path).as_ptr());
        if !pidl.is_null() {
            out = std::ptr::null_mut();
            hr = SHCreateItemFromIDList(pidl, &IID_ISHELLITEM, &mut out);
            CoTaskMemFree(pidl);
        }
    }
    if hr < 0 || out.is_null() {
        Err(if hr < 0 { hr } else { E_FAIL })
    } else {
        Ok(out)
    }
}

unsafe fn shell_item_array(paths: &[String]) -> Result<*mut c_void, HRESULT> {
    let mut pidls: Vec<*const c_void> = Vec::new();
    for p in paths {
        let mut pidl: *mut c_void = std::ptr::null_mut();
        if SHParseDisplayName(wz(p).as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) < 0 || pidl.is_null() {
            pidl = SHSimpleIDListFromPath(wz(p).as_ptr());
        }
        if !pidl.is_null() {
            pidls.push(pidl);
        }
    }
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = if pidls.is_empty() { E_FAIL } else { SHCreateShellItemArrayFromIDLists(pidls.len() as u32, pidls.as_ptr(), &mut out) };
    for p in pidls {
        CoTaskMemFree(p as *mut c_void);
    }
    if hr < 0 || out.is_null() {
        Err(if hr < 0 { hr } else { E_FAIL })
    } else {
        Ok(out)
    }
}

// ------------------------------------------------------------------ recorded state

#[derive(Clone, Debug, Default)]
struct Ctl {
    id: u32,
    kind: &'static str,
    label: String,
    state: u32,
    checked: bool,
    text: String,
    group: String,
    prominent: bool,
    /// (item id, label, state, selected)
    items: Vec<(u32, String, u32, bool)>,
}

#[derive(Default)]
struct St {
    filters: Vec<(String, String)>,
    type_index: u32,
    options: u32,
    title: String,
    ok_label: String,
    cancel_label: String,
    name_label: String,
    file_name: String,
    folder: Option<String>,
    default_folder: Option<String>,
    default_ext: String,
    save_as: Option<String>,
    places: Vec<(String, u32)>,
    client_guid: Option<GUID>,
    has_filter: bool,
    ctls: Vec<Ctl>,
    group: Option<(u32, String)>,
    /// (cookie, IFileDialogEvents*, IFileDialogControlEvents* or null)
    sinks: Vec<(u32, *mut c_void, *mut c_void)>,
    next_cookie: u32,
    // ---- while/after the picker is shown
    picker: HWND,
    showing: bool,
    cur_folder: Option<String>,
    selection: Vec<String>,
    result: Vec<String>,
    closed: Option<HRESULT>,
    done: bool,
}

impl St {
    fn ctl(&mut self, id: u32) -> Option<&mut Ctl> {
        self.ctls.iter_mut().find(|c| c.id == id)
    }
    fn add(&mut self, id: u32, kind: &'static str, label: &str) -> HRESULT {
        if self.ctls.iter().any(|c| c.id == id) {
            return E_INVALIDARG;
        }
        let group = self.group.as_ref().map(|g| g.1.clone()).unwrap_or_default();
        self.ctls.push(Ctl { id, kind, label: label.to_string(), state: 3, group, ..Default::default() });
        S_OK
    }
    fn controls_recs(&self) -> Vec<Vec<String>> {
        let mut out = Vec::new();
        for c in &self.ctls {
            let extra = if c.kind == "edit" { c.text.clone() } else { (c.checked as u8).to_string() };
            out.push(vec!["ctl".into(), c.id.to_string(), c.kind.into(), c.label.clone(), c.state.to_string(), extra, c.group.clone(), (c.prominent as u8).to_string()]);
            for (i, l, s, sel) in &c.items {
                out.push(vec!["item".into(), c.id.to_string(), i.to_string(), l.clone(), s.to_string(), (*sel as u8).to_string()]);
            }
        }
        out
    }
}

// ------------------------------------------------------------------ the proxy object

#[repr(C)]
struct Proxy {
    vt_main: *const [*const c_void; 32],
    vt_dlg2: *const [*const c_void; 29],
    vt_cust: *const [*const c_void; 30],
    vt_olew: *const [*const c_void; 5],
    refs: AtomicU32,
    save: bool,
    /// The real dialog: its IUnknown, its IFileOpenDialog/IFileSaveDialog, IFileDialog2 and
    /// IFileDialogCustomize (null when missing).
    inner: *mut c_void,
    inner_dlg: *mut c_void,
    inner_dlg2: *mut c_void,
    inner_cust: *mut c_void,
    st: RefCell<St>,
    /// Inside an app callback started from the picker (nested calls must not re-enter `show`).
    in_show: Cell<bool>,
}

const OFF_MAIN: usize = 0;
const OFF_DLG2: usize = std::mem::size_of::<usize>();
const OFF_CUST: usize = 2 * std::mem::size_of::<usize>();
const OFF_OLEW: usize = 3 * std::mem::size_of::<usize>();

unsafe fn px<'a, const O: usize>(this: *mut c_void) -> &'a Proxy {
    &*((this as *mut u8).sub(O) as *const Proxy)
}

impl Proxy {
    fn main_ptr(&self) -> *mut c_void {
        self as *const Proxy as *mut c_void
    }
    fn cust_ptr(&self) -> *mut c_void {
        unsafe { (self as *const Proxy as *mut u8).add(OFF_CUST) as *mut c_void }
    }
}

struct Table<const N: usize>([*const c_void; N]);
unsafe impl<const N: usize> Sync for Table<N> {}

macro_rules! f {
    ($e:expr) => {
        $e as *const c_void
    };
}

/// IFileOpenDialog layout (slots 27, 28 = GetResults, GetSelectedItems).
static VT_OPEN: Table<32> = Table([
    f!(qi::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(addref::<OFF_MAIN> as unsafe extern "system" fn(_) -> _),
    f!(rel::<OFF_MAIN> as unsafe extern "system" fn(_) -> _),
    f!(show::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_types::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(set_file_type_index::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_file_type_index::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(advise::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(unadvise::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_options::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_options::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_default_folder::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_folder::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_folder::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_current_selection::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_name::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_file_name::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_title::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_ok_button_label::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_name_label::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_result::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(add_place::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(set_default_extension::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(close::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_client_guid::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(clear_client_data::<OFF_MAIN> as unsafe extern "system" fn(_) -> _),
    f!(set_filter::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_results as unsafe extern "system" fn(_, _) -> _),
    f!(get_selected_items as unsafe extern "system" fn(_, _) -> _),
    std::ptr::null(),
    std::ptr::null(),
    std::ptr::null(),
]);

/// IFileSaveDialog layout (slots 27..31).
static VT_SAVE: Table<32> = Table([
    f!(qi::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(addref::<OFF_MAIN> as unsafe extern "system" fn(_) -> _),
    f!(rel::<OFF_MAIN> as unsafe extern "system" fn(_) -> _),
    f!(show::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_types::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(set_file_type_index::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_file_type_index::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(advise::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(unadvise::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_options::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_options::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_default_folder::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_folder::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_folder::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_current_selection::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_name::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_file_name::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_title::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_ok_button_label::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_name_label::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(get_result::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(add_place::<OFF_MAIN> as unsafe extern "system" fn(_, _, _) -> _),
    f!(set_default_extension::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(close::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_client_guid::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(clear_client_data::<OFF_MAIN> as unsafe extern "system" fn(_) -> _),
    f!(set_filter::<OFF_MAIN> as unsafe extern "system" fn(_, _) -> _),
    f!(set_save_as_item as unsafe extern "system" fn(_, _) -> _),
    f!(set_properties as unsafe extern "system" fn(_, _) -> _),
    f!(set_collected_properties as unsafe extern "system" fn(_, _, _) -> _),
    f!(get_properties as unsafe extern "system" fn(_, _) -> _),
    f!(apply_properties as unsafe extern "system" fn(_, _, _, _, _) -> _),
]);

/// IFileDialog2 layout (slots 27, 28 = SetCancelButtonLabel, SetNavigationRoot).
static VT_DLG2: Table<29> = Table([
    f!(qi::<OFF_DLG2> as unsafe extern "system" fn(_, _, _) -> _),
    f!(addref::<OFF_DLG2> as unsafe extern "system" fn(_) -> _),
    f!(rel::<OFF_DLG2> as unsafe extern "system" fn(_) -> _),
    f!(show::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_types::<OFF_DLG2> as unsafe extern "system" fn(_, _, _) -> _),
    f!(set_file_type_index::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(get_file_type_index::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(advise::<OFF_DLG2> as unsafe extern "system" fn(_, _, _) -> _),
    f!(unadvise::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_options::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(get_options::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_default_folder::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_folder::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(get_folder::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(get_current_selection::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_name::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(get_file_name::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_title::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_ok_button_label::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_file_name_label::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(get_result::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(add_place::<OFF_DLG2> as unsafe extern "system" fn(_, _, _) -> _),
    f!(set_default_extension::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(close::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_client_guid::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(clear_client_data::<OFF_DLG2> as unsafe extern "system" fn(_) -> _),
    f!(set_filter::<OFF_DLG2> as unsafe extern "system" fn(_, _) -> _),
    f!(set_cancel_button_label as unsafe extern "system" fn(_, _) -> _),
    f!(set_navigation_root as unsafe extern "system" fn(_, _) -> _),
]);

static VT_CUST: Table<30> = Table([
    f!(qi::<OFF_CUST> as unsafe extern "system" fn(_, _, _) -> _),
    f!(addref::<OFF_CUST> as unsafe extern "system" fn(_) -> _),
    f!(rel::<OFF_CUST> as unsafe extern "system" fn(_) -> _),
    f!(c_enable_open_drop_down as unsafe extern "system" fn(_, _) -> _),
    f!(c_add_menu as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_add_push_button as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_add_combo_box as unsafe extern "system" fn(_, _) -> _),
    f!(c_add_radio_button_list as unsafe extern "system" fn(_, _) -> _),
    f!(c_add_check_button as unsafe extern "system" fn(_, _, _, _) -> _),
    f!(c_add_edit_box as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_add_separator as unsafe extern "system" fn(_, _) -> _),
    f!(c_add_text as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_set_control_label as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_get_control_state as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_set_control_state as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_get_edit_box_text as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_set_edit_box_text as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_get_check_button_state as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_set_check_button_state as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_add_control_item as unsafe extern "system" fn(_, _, _, _) -> _),
    f!(c_remove_control_item as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_remove_all_control_items as unsafe extern "system" fn(_, _) -> _),
    f!(c_get_control_item_state as unsafe extern "system" fn(_, _, _, _) -> _),
    f!(c_set_control_item_state as unsafe extern "system" fn(_, _, _, _) -> _),
    f!(c_get_selected_control_item as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_set_selected_control_item as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_start_visual_group as unsafe extern "system" fn(_, _, _) -> _),
    f!(c_end_visual_group as unsafe extern "system" fn(_) -> _),
    f!(c_make_prominent as unsafe extern "system" fn(_, _) -> _),
    f!(c_set_control_item_text as unsafe extern "system" fn(_, _, _, _) -> _),
]);

static VT_OLEW: Table<5> = Table([
    f!(qi::<OFF_OLEW> as unsafe extern "system" fn(_, _, _) -> _),
    f!(addref::<OFF_OLEW> as unsafe extern "system" fn(_) -> _),
    f!(rel::<OFF_OLEW> as unsafe extern "system" fn(_) -> _),
    f!(ole_get_window as unsafe extern "system" fn(_, _) -> _),
    f!(ole_context_help as unsafe extern "system" fn(_, _) -> _),
]);

// ---- IUnknown

unsafe extern "system" fn qi<const O: usize>(this: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || riid.is_null() {
        return E_POINTER;
    }
    let p = px::<O>(this);
    let iid = *riid;
    let base = p.main_ptr() as *mut u8;
    let mine = if iid == IID_IUNKNOWN || iid == IID_IMODALWINDOW || iid == IID_IFILEDIALOG || (iid == IID_IFILEOPENDIALOG && !p.save) || (iid == IID_IFILESAVEDIALOG && p.save) {
        Some(base.add(OFF_MAIN))
    } else if iid == IID_IFILEDIALOG2 && !p.inner_dlg2.is_null() {
        Some(base.add(OFF_DLG2))
    } else if iid == IID_IFILEDIALOGCUSTOMIZE {
        Some(base.add(OFF_CUST))
    } else if iid == IID_IOLEWINDOW {
        Some(base.add(OFF_OLEW))
    } else {
        None
    };
    match mine {
        Some(ptr) => {
            p.refs.fetch_add(1, Ordering::SeqCst);
            *out = ptr as *mut c_void;
            S_OK
        }
        // anything else the real dialog has (IObjectWithSite, ...)
        None => vcall!(p.inner, 0, fn(*const GUID, *mut *mut c_void) -> HRESULT, riid, out),
    }
}

unsafe extern "system" fn addref<const O: usize>(this: *mut c_void) -> u32 {
    px::<O>(this).refs.fetch_add(1, Ordering::SeqCst) + 1
}

unsafe extern "system" fn rel<const O: usize>(this: *mut c_void) -> u32 {
    let p = px::<O>(this);
    let n = p.refs.fetch_sub(1, Ordering::SeqCst) - 1;
    if n == 0 {
        let b = Box::from_raw(p as *const Proxy as *mut Proxy);
        for (_, s, c) in b.st.borrow().sinks.iter() {
            release(*s);
            release(*c);
        }
        release(b.inner_cust);
        release(b.inner_dlg2);
        release(b.inner_dlg);
        release(b.inner);
    }
    n
}

// ---- IFileDialog: record, then pass on to the real dialog

macro_rules! fwd {
    ($p:expr, $slot:expr, fn($($t:ty),*), $($a:expr),*) => {
        vcall!($p.inner_dlg, $slot, fn($($t),*) -> HRESULT, $($a),*)
    };
}

unsafe extern "system" fn set_file_types<const O: usize>(this: *mut c_void, n: u32, specs: *const FILTERSPEC) -> HRESULT {
    let p = px::<O>(this);
    guard("SetFileTypes", || {
        let hr = fwd!(p, 4, fn(u32, *const FILTERSPEC), n, specs);
        if hr >= 0 && !specs.is_null() {
            let v = (0..n as usize).map(|i| (from_wz((*specs.add(i)).name), from_wz((*specs.add(i)).spec))).collect();
            p.st.borrow_mut().filters = v;
        }
        hr
    })
}

unsafe extern "system" fn set_file_type_index<const O: usize>(this: *mut c_void, i: u32) -> HRESULT {
    let p = px::<O>(this);
    guard("SetFileTypeIndex", || {
        let hr = fwd!(p, 5, fn(u32), i);
        let showing = {
            let mut st = p.st.borrow_mut();
            st.type_index = i;
            st.showing
        };
        if showing {
            send(p, proto::SET_TYPE, &[proto::rec(&["type", &i.to_string()])]);
        }
        hr
    })
}

unsafe extern "system" fn get_file_type_index<const O: usize>(this: *mut c_void, out: *mut u32) -> HRESULT {
    let p = px::<O>(this);
    guard("GetFileTypeIndex", || {
        let st = p.st.borrow();
        if st.showing || st.done {
            if out.is_null() {
                return E_POINTER;
            }
            *out = st.type_index.max(1);
            return S_OK;
        }
        drop(st);
        fwd!(p, 6, fn(*mut u32), out)
    })
}

unsafe extern "system" fn advise<const O: usize>(this: *mut c_void, sink: *mut c_void, cookie: *mut u32) -> HRESULT {
    let p = px::<O>(this);
    guard("Advise", || {
        if sink.is_null() || cookie.is_null() {
            return E_INVALIDARG;
        }
        // the real dialog gets the handler too (it calls it when it is the one shown)
        let mut inner_cookie = 0u32;
        let hr = fwd!(p, 7, fn(*mut c_void, *mut u32), sink, &mut inner_cookie);
        add_ref(sink);
        let ctl = query(sink, &IID_IFILEDIALOGCONTROLEVENTS);
        let mut st = p.st.borrow_mut();
        let c = if hr >= 0 {
            inner_cookie
        } else {
            st.next_cookie += 1;
            0x10000 + st.next_cookie
        };
        st.sinks.push((c, sink, ctl));
        *cookie = c;
        S_OK
    })
}

unsafe extern "system" fn unadvise<const O: usize>(this: *mut c_void, cookie: u32) -> HRESULT {
    let p = px::<O>(this);
    guard("Unadvise", || {
        let _ = fwd!(p, 8, fn(u32), cookie);
        let gone: Vec<(u32, *mut c_void, *mut c_void)> = {
            let mut st = p.st.borrow_mut();
            let (gone, keep) = st.sinks.drain(..).partition(|s| s.0 == cookie);
            st.sinks = keep;
            gone
        };
        for (_, s, c) in &gone {
            release(*s);
            release(*c);
        }
        if gone.is_empty() {
            E_INVALIDARG
        } else {
            S_OK
        }
    })
}

unsafe extern "system" fn set_options<const O: usize>(this: *mut c_void, o: u32) -> HRESULT {
    let p = px::<O>(this);
    guard("SetOptions", || {
        let hr = fwd!(p, 9, fn(u32), o);
        if hr >= 0 {
            p.st.borrow_mut().options = o;
        }
        hr
    })
}

unsafe extern "system" fn get_options<const O: usize>(this: *mut c_void, out: *mut u32) -> HRESULT {
    let p = px::<O>(this);
    guard("GetOptions", || fwd!(p, 10, fn(*mut u32), out))
}

unsafe extern "system" fn set_default_folder<const O: usize>(this: *mut c_void, item: *mut c_void) -> HRESULT {
    let p = px::<O>(this);
    guard("SetDefaultFolder", || {
        let hr = fwd!(p, 11, fn(*mut c_void), item);
        p.st.borrow_mut().default_folder = item_path(item);
        hr
    })
}

unsafe extern "system" fn set_folder<const O: usize>(this: *mut c_void, item: *mut c_void) -> HRESULT {
    let p = px::<O>(this);
    guard("SetFolder", || {
        let hr = fwd!(p, 12, fn(*mut c_void), item);
        let path = item_path(item);
        let showing = {
            let mut st = p.st.borrow_mut();
            st.folder = path.clone();
            st.showing
        };
        if let (true, Some(f)) = (showing, path) {
            send(p, proto::SET_FOLDER, &[proto::rec(&["folder", &f])]);
        }
        hr
    })
}

unsafe extern "system" fn get_folder<const O: usize>(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let p = px::<O>(this);
    guard("GetFolder", || {
        let st = p.st.borrow();
        if let (true, Some(f)) = (st.showing || st.done, st.cur_folder.clone()) {
            drop(st);
            if out.is_null() {
                return E_POINTER;
            }
            return match shell_item(&f) {
                Ok(i) => {
                    *out = i;
                    S_OK
                }
                Err(e) => e,
            };
        }
        drop(st);
        fwd!(p, 13, fn(*mut *mut c_void), out)
    })
}

unsafe extern "system" fn get_current_selection<const O: usize>(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let p = px::<O>(this);
    guard("GetCurrentSelection", || {
        let st = p.st.borrow();
        if st.showing || st.done {
            let first = st.selection.first().cloned().or_else(|| st.result.first().cloned());
            drop(st);
            if out.is_null() {
                return E_POINTER;
            }
            return match first {
                Some(f) => match shell_item(&f) {
                    Ok(i) => {
                        *out = i;
                        S_OK
                    }
                    Err(e) => e,
                },
                None => E_FAIL,
            };
        }
        drop(st);
        fwd!(p, 14, fn(*mut *mut c_void), out)
    })
}

unsafe extern "system" fn set_file_name<const O: usize>(this: *mut c_void, name: PCWSTR) -> HRESULT {
    let p = px::<O>(this);
    guard("SetFileName", || {
        let hr = fwd!(p, 15, fn(PCWSTR), name);
        let n = from_wz(name);
        let showing = {
            let mut st = p.st.borrow_mut();
            st.file_name = n.clone();
            st.showing
        };
        if showing {
            send(p, proto::SET_NAME, &[proto::rec(&["name", &n])]);
        }
        hr
    })
}

unsafe extern "system" fn get_file_name<const O: usize>(this: *mut c_void, out: *mut PWSTR) -> HRESULT {
    let p = px::<O>(this);
    guard("GetFileName", || {
        let st = p.st.borrow();
        if st.showing || st.done {
            if out.is_null() {
                return E_POINTER;
            }
            let s = co_string(&st.file_name);
            if s.is_null() {
                return E_OUTOFMEMORY;
            }
            *out = s;
            return S_OK;
        }
        drop(st);
        fwd!(p, 16, fn(*mut PWSTR), out)
    })
}

macro_rules! set_text_method {
    ($name:ident, $slot:expr, $field:ident) => {
        unsafe extern "system" fn $name<const O: usize>(this: *mut c_void, s: PCWSTR) -> HRESULT {
            let p = px::<O>(this);
            guard(stringify!($name), || {
                let hr = fwd!(p, $slot, fn(PCWSTR), s);
                p.st.borrow_mut().$field = from_wz(s);
                hr
            })
        }
    };
}
set_text_method!(set_title, 17, title);
set_text_method!(set_ok_button_label, 18, ok_label);
set_text_method!(set_file_name_label, 19, name_label);
set_text_method!(set_default_extension, 22, default_ext);

unsafe extern "system" fn get_result<const O: usize>(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let p = px::<O>(this);
    guard("GetResult", || {
        let st = p.st.borrow();
        if st.done || st.showing {
            let first = st.result.first().cloned();
            drop(st);
            if out.is_null() {
                return E_POINTER;
            }
            return match first {
                Some(f) => match shell_item(&f) {
                    Ok(i) => {
                        *out = i;
                        S_OK
                    }
                    Err(e) => {
                        log(&format!("GetResult: no shell item for {} ({:#x})", f, e));
                        e
                    }
                },
                None => E_UNEXPECTED,
            };
        }
        drop(st);
        fwd!(p, 20, fn(*mut *mut c_void), out)
    })
}

unsafe extern "system" fn add_place<const O: usize>(this: *mut c_void, item: *mut c_void, fdap: u32) -> HRESULT {
    let p = px::<O>(this);
    guard("AddPlace", || {
        let hr = fwd!(p, 21, fn(*mut c_void, u32), item, fdap);
        if let Some(path) = item_path(item) {
            p.st.borrow_mut().places.push((path, fdap));
        }
        hr
    })
}

unsafe extern "system" fn close<const O: usize>(this: *mut c_void, hr: HRESULT) -> HRESULT {
    let p = px::<O>(this);
    guard("Close", || {
        let showing = {
            let mut st = p.st.borrow_mut();
            if st.showing {
                st.closed = Some(hr);
            }
            st.showing
        };
        if showing {
            send(p, proto::CLOSE, &[]);
            return S_OK;
        }
        fwd!(p, 23, fn(HRESULT), hr)
    })
}

unsafe extern "system" fn set_client_guid<const O: usize>(this: *mut c_void, g: *const GUID) -> HRESULT {
    let p = px::<O>(this);
    guard("SetClientGuid", || {
        if !g.is_null() {
            p.st.borrow_mut().client_guid = Some(*g);
        }
        fwd!(p, 24, fn(*const GUID), g)
    })
}

unsafe extern "system" fn clear_client_data<const O: usize>(this: *mut c_void) -> HRESULT {
    let p = px::<O>(this);
    guard("ClearClientData", || {
        let _ = std::fs::remove_file(last_folder_file(p));
        fwd!(p, 25, fn(),)
    })
}

unsafe extern "system" fn set_filter<const O: usize>(this: *mut c_void, f: *mut c_void) -> HRESULT {
    let p = px::<O>(this);
    guard("SetFilter", || {
        p.st.borrow_mut().has_filter = !f.is_null();
        fwd!(p, 26, fn(*mut c_void), f)
    })
}

// ---- IFileOpenDialog

unsafe extern "system" fn get_results(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let p = px::<OFF_MAIN>(this);
    guard("GetResults", || {
        let st = p.st.borrow();
        if st.done || st.showing {
            let paths = st.result.clone();
            drop(st);
            if out.is_null() {
                return E_POINTER;
            }
            if paths.is_empty() {
                return E_UNEXPECTED;
            }
            return match shell_item_array(&paths) {
                Ok(a) => {
                    *out = a;
                    S_OK
                }
                Err(e) => e,
            };
        }
        drop(st);
        fwd!(p, 27, fn(*mut *mut c_void), out)
    })
}

unsafe extern "system" fn get_selected_items(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let p = px::<OFF_MAIN>(this);
    guard("GetSelectedItems", || {
        let st = p.st.borrow();
        if st.showing || st.done {
            let paths = if st.selection.is_empty() { st.result.clone() } else { st.selection.clone() };
            drop(st);
            if out.is_null() {
                return E_POINTER;
            }
            return match shell_item_array(&paths) {
                Ok(a) => {
                    *out = a;
                    S_OK
                }
                Err(e) => e,
            };
        }
        drop(st);
        fwd!(p, 28, fn(*mut *mut c_void), out)
    })
}

// ---- IFileSaveDialog (properties stay with the real dialog)

unsafe extern "system" fn set_save_as_item(this: *mut c_void, item: *mut c_void) -> HRESULT {
    let p = px::<OFF_MAIN>(this);
    guard("SetSaveAsItem", || {
        let hr = fwd!(p, 27, fn(*mut c_void), item);
        p.st.borrow_mut().save_as = item_path(item);
        hr
    })
}
unsafe extern "system" fn set_properties(this: *mut c_void, store: *mut c_void) -> HRESULT {
    let p = px::<OFF_MAIN>(this);
    guard("SetProperties", || fwd!(p, 28, fn(*mut c_void), store))
}
unsafe extern "system" fn set_collected_properties(this: *mut c_void, list: *mut c_void, append: BOOL) -> HRESULT {
    let p = px::<OFF_MAIN>(this);
    guard("SetCollectedProperties", || fwd!(p, 29, fn(*mut c_void, BOOL), list, append))
}
unsafe extern "system" fn get_properties(this: *mut c_void, out: *mut *mut c_void) -> HRESULT {
    let p = px::<OFF_MAIN>(this);
    guard("GetProperties", || fwd!(p, 30, fn(*mut *mut c_void), out))
}
unsafe extern "system" fn apply_properties(this: *mut c_void, item: *mut c_void, store: *mut c_void, hwnd: HWND, sink: *mut c_void) -> HRESULT {
    let p = px::<OFF_MAIN>(this);
    guard("ApplyProperties", || fwd!(p, 31, fn(*mut c_void, *mut c_void, HWND, *mut c_void), item, store, hwnd, sink))
}

// ---- IFileDialog2

unsafe extern "system" fn set_cancel_button_label(this: *mut c_void, s: PCWSTR) -> HRESULT {
    let p = px::<OFF_DLG2>(this);
    guard("SetCancelButtonLabel", || {
        p.st.borrow_mut().cancel_label = from_wz(s);
        vcall!(p.inner_dlg2, 27, fn(PCWSTR) -> HRESULT, s)
    })
}
unsafe extern "system" fn set_navigation_root(this: *mut c_void, item: *mut c_void) -> HRESULT {
    let p = px::<OFF_DLG2>(this);
    guard("SetNavigationRoot", || vcall!(p.inner_dlg2, 28, fn(*mut c_void) -> HRESULT, item))
}

// ---- IOleWindow: the picker's window while it is open

unsafe extern "system" fn ole_get_window(this: *mut c_void, out: *mut HWND) -> HRESULT {
    let p = px::<OFF_OLEW>(this);
    if out.is_null() {
        return E_POINTER;
    }
    let h = p.st.borrow().picker;
    *out = h;
    if h != 0 {
        S_OK
    } else {
        E_FAIL
    }
}
unsafe extern "system" fn ole_context_help(_this: *mut c_void, _on: BOOL) -> HRESULT {
    S_OK
}

// ---- IFileDialogCustomize: modelled here and passed on

macro_rules! cust {
    ($this:expr, $what:expr, $slot:expr, fn($($t:ty),*), ($($a:expr),*), |$st:ident| $body:expr) => {{
        let p = px::<OFF_CUST>($this);
        guard($what, || {
            let inner_hr = if p.inner_cust.is_null() { S_OK } else { vcall!(p.inner_cust, $slot, fn($($t),*) -> HRESULT, $($a),*) };
            let (hr, changed, showing) = {
                let mut $st = p.st.borrow_mut();
                let (hr, changed): (HRESULT, bool) = $body;
                (hr, changed, $st.showing)
            };
            if changed && showing {
                let recs = p.st.borrow().controls_recs();
                send(p, proto::CONTROLS, &recs);
            }
            if hr < 0 { hr } else { inner_hr.min(hr) }
        })
    }};
}

unsafe extern "system" fn c_enable_open_drop_down(this: *mut c_void, id: u32) -> HRESULT {
    cust!(this, "EnableOpenDropDown", 3, fn(u32), (id), |st| (st.add(id, "opendrop", ""), true))
}
unsafe extern "system" fn c_add_menu(this: *mut c_void, id: u32, label: PCWSTR) -> HRESULT {
    cust!(this, "AddMenu", 4, fn(u32, PCWSTR), (id, label), |st| (st.add(id, "menu", &from_wz(label)), true))
}
unsafe extern "system" fn c_add_push_button(this: *mut c_void, id: u32, label: PCWSTR) -> HRESULT {
    cust!(this, "AddPushButton", 5, fn(u32, PCWSTR), (id, label), |st| (st.add(id, "push", &from_wz(label)), true))
}
unsafe extern "system" fn c_add_combo_box(this: *mut c_void, id: u32) -> HRESULT {
    cust!(this, "AddComboBox", 6, fn(u32), (id), |st| (st.add(id, "combo", ""), true))
}
unsafe extern "system" fn c_add_radio_button_list(this: *mut c_void, id: u32) -> HRESULT {
    cust!(this, "AddRadioButtonList", 7, fn(u32), (id), |st| (st.add(id, "radio", ""), true))
}
unsafe extern "system" fn c_add_check_button(this: *mut c_void, id: u32, label: PCWSTR, checked: BOOL) -> HRESULT {
    cust!(this, "AddCheckButton", 8, fn(u32, PCWSTR, BOOL), (id, label, checked), |st| {
        let hr = st.add(id, "check", &from_wz(label));
        if let Some(c) = st.ctl(id) {
            c.checked = checked != 0;
        }
        (hr, true)
    })
}
unsafe extern "system" fn c_add_edit_box(this: *mut c_void, id: u32, text: PCWSTR) -> HRESULT {
    cust!(this, "AddEditBox", 9, fn(u32, PCWSTR), (id, text), |st| {
        let hr = st.add(id, "edit", "");
        if let Some(c) = st.ctl(id) {
            c.text = from_wz(text);
        }
        (hr, true)
    })
}
unsafe extern "system" fn c_add_separator(this: *mut c_void, id: u32) -> HRESULT {
    cust!(this, "AddSeparator", 10, fn(u32), (id), |st| (st.add(id, "sep", ""), true))
}
unsafe extern "system" fn c_add_text(this: *mut c_void, id: u32, text: PCWSTR) -> HRESULT {
    cust!(this, "AddText", 11, fn(u32, PCWSTR), (id, text), |st| (st.add(id, "text", &from_wz(text)), true))
}
unsafe extern "system" fn c_set_control_label(this: *mut c_void, id: u32, label: PCWSTR) -> HRESULT {
    cust!(this, "SetControlLabel", 12, fn(u32, PCWSTR), (id, label), |st| match st.ctl(id) {
        Some(c) => {
            c.label = from_wz(label);
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_get_control_state(this: *mut c_void, id: u32, out: *mut u32) -> HRESULT {
    let p = px::<OFF_CUST>(this);
    guard("GetControlState", || match (p.st.borrow_mut().ctl(id), out.is_null()) {
        (_, true) => E_POINTER,
        (Some(c), _) => {
            *out = c.state;
            S_OK
        }
        (None, _) => E_INVALIDARG,
    })
}
unsafe extern "system" fn c_set_control_state(this: *mut c_void, id: u32, state: u32) -> HRESULT {
    cust!(this, "SetControlState", 14, fn(u32, u32), (id, state), |st| match st.ctl(id) {
        Some(c) => {
            c.state = state;
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_get_edit_box_text(this: *mut c_void, id: u32, out: *mut PWSTR) -> HRESULT {
    let p = px::<OFF_CUST>(this);
    guard("GetEditBoxText", || match (p.st.borrow_mut().ctl(id), out.is_null()) {
        (_, true) => E_POINTER,
        (Some(c), _) => {
            *out = co_string(&c.text);
            S_OK
        }
        (None, _) => E_INVALIDARG,
    })
}
unsafe extern "system" fn c_set_edit_box_text(this: *mut c_void, id: u32, text: PCWSTR) -> HRESULT {
    cust!(this, "SetEditBoxText", 16, fn(u32, PCWSTR), (id, text), |st| match st.ctl(id) {
        Some(c) => {
            c.text = from_wz(text);
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_get_check_button_state(this: *mut c_void, id: u32, out: *mut BOOL) -> HRESULT {
    let p = px::<OFF_CUST>(this);
    guard("GetCheckButtonState", || match (p.st.borrow_mut().ctl(id), out.is_null()) {
        (_, true) => E_POINTER,
        (Some(c), _) => {
            *out = c.checked as BOOL;
            S_OK
        }
        (None, _) => E_INVALIDARG,
    })
}
unsafe extern "system" fn c_set_check_button_state(this: *mut c_void, id: u32, checked: BOOL) -> HRESULT {
    cust!(this, "SetCheckButtonState", 18, fn(u32, BOOL), (id, checked), |st| match st.ctl(id) {
        Some(c) => {
            c.checked = checked != 0;
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_add_control_item(this: *mut c_void, id: u32, item: u32, label: PCWSTR) -> HRESULT {
    cust!(this, "AddControlItem", 19, fn(u32, u32, PCWSTR), (id, item, label), |st| match st.ctl(id) {
        Some(c) => {
            let first = c.items.is_empty() && matches!(c.kind, "radio");
            c.items.push((item, from_wz(label), 3, first));
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_remove_control_item(this: *mut c_void, id: u32, item: u32) -> HRESULT {
    cust!(this, "RemoveControlItem", 20, fn(u32, u32), (id, item), |st| match st.ctl(id) {
        Some(c) => {
            c.items.retain(|i| i.0 != item);
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_remove_all_control_items(this: *mut c_void, id: u32) -> HRESULT {
    cust!(this, "RemoveAllControlItems", 21, fn(u32), (id), |st| match st.ctl(id) {
        Some(c) => {
            c.items.clear();
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_get_control_item_state(this: *mut c_void, id: u32, item: u32, out: *mut u32) -> HRESULT {
    let p = px::<OFF_CUST>(this);
    guard("GetControlItemState", || {
        if out.is_null() {
            return E_POINTER;
        }
        match p.st.borrow_mut().ctl(id).and_then(|c| c.items.iter().find(|i| i.0 == item).map(|i| i.2)) {
            Some(s) => {
                *out = s;
                S_OK
            }
            None => E_INVALIDARG,
        }
    })
}
unsafe extern "system" fn c_set_control_item_state(this: *mut c_void, id: u32, item: u32, state: u32) -> HRESULT {
    cust!(this, "SetControlItemState", 23, fn(u32, u32, u32), (id, item, state), |st| match st.ctl(id).and_then(|c| c.items.iter_mut().find(|i| i.0 == item)) {
        Some(i) => {
            i.2 = state;
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_get_selected_control_item(this: *mut c_void, id: u32, out: *mut u32) -> HRESULT {
    let p = px::<OFF_CUST>(this);
    guard("GetSelectedControlItem", || {
        if out.is_null() {
            return E_POINTER;
        }
        match p.st.borrow_mut().ctl(id).and_then(|c| c.items.iter().find(|i| i.3).map(|i| i.0)) {
            Some(s) => {
                *out = s;
                S_OK
            }
            None => E_FAIL,
        }
    })
}
unsafe extern "system" fn c_set_selected_control_item(this: *mut c_void, id: u32, item: u32) -> HRESULT {
    cust!(this, "SetSelectedControlItem", 25, fn(u32, u32), (id, item), |st| match st.ctl(id) {
        Some(c) if c.items.iter().any(|i| i.0 == item) => {
            for i in c.items.iter_mut() {
                i.3 = i.0 == item;
            }
            (S_OK, true)
        }
        _ => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_start_visual_group(this: *mut c_void, id: u32, label: PCWSTR) -> HRESULT {
    cust!(this, "StartVisualGroup", 26, fn(u32, PCWSTR), (id, label), |st| {
        st.group = Some((id, from_wz(label)));
        (S_OK, false)
    })
}
unsafe extern "system" fn c_end_visual_group(this: *mut c_void) -> HRESULT {
    cust!(this, "EndVisualGroup", 27, fn(), (), |st| {
        st.group = None;
        (S_OK, false)
    })
}
unsafe extern "system" fn c_make_prominent(this: *mut c_void, id: u32) -> HRESULT {
    cust!(this, "MakeProminent", 28, fn(u32), (id), |st| match st.ctl(id) {
        Some(c) => {
            c.prominent = true;
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}
unsafe extern "system" fn c_set_control_item_text(this: *mut c_void, id: u32, item: u32, label: PCWSTR) -> HRESULT {
    cust!(this, "SetControlItemText", 29, fn(u32, u32, PCWSTR), (id, item, label), |st| match st.ctl(id).and_then(|c| c.items.iter_mut().find(|i| i.0 == item)) {
        Some(i) => {
            i.1 = from_wz(label);
            (S_OK, true)
        }
        None => (E_INVALIDARG, false),
    })
}

// ------------------------------------------------------------------ Show: run the picker

/// The picker executable, or None when the replacement is off.
fn picker_exe() -> Option<String> {
    if std::env::var_os("RUSTY_NO_FILEDIALOG").is_some() || reg_dword(SETTINGS_KEY, "Enabled") == Some(0) {
        return None;
    }
    let exe = reg_string(SETTINGS_KEY, "Picker")?;
    std::path::Path::new(&exe).is_file().then_some(exe)
}

/// Folder remembered for this app (and client GUID), like Windows does per app.
fn last_folder_file(p: &Proxy) -> String {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let mut key = host_exe();
    if let Some(GUID(a, b, c, _)) = p.st.borrow().client_guid {
        key += &format!("-{:08x}{:04x}{:04x}", a, b, c);
    }
    format!(r"{}\RustyExplorer\filedialog\last\{}.txt", base, key)
}

fn request(p: &Proxy, owner: HWND, own_hwnd: HWND) -> String {
    let st = p.st.borrow();
    let mut r = vec![
        proto::rec(&["mode", if p.save { "save" } else { "open" }]),
        proto::rec(&["options", &st.options.to_string()]),
        proto::rec(&["owner", &owner.to_string()]),
        proto::rec(&["proxy", &own_hwnd.to_string()]),
        proto::rec(&["app", &host_exe()]),
        proto::rec(&["title", &st.title]),
        proto::rec(&["ok", &st.ok_label]),
        proto::rec(&["cancel", &st.cancel_label]),
        proto::rec(&["namelabel", &st.name_label]),
        proto::rec(&["name", &st.file_name]),
        proto::rec(&["ext", &st.default_ext]),
        proto::rec(&["type", &st.type_index.max(1).to_string()]),
    ];
    // where to start: SetFolder, then the Save As item's folder, then the last folder used
    // in this app, then SetDefaultFolder
    let last = std::fs::read_to_string(last_folder_file(p)).ok().map(|s| s.trim().to_string()).filter(|s| std::path::Path::new(s).is_dir());
    let save_as_dir = st.save_as.as_ref().and_then(|s| s.rfind('\\').map(|i| s[..i].to_string()));
    if let Some(f) = st.folder.clone().or(save_as_dir).or(last).or(st.default_folder.clone()) {
        r.push(proto::rec(&["folder", &f]));
    }
    if let Some(s) = &st.save_as {
        if st.file_name.is_empty() {
            r.push(proto::rec(&["name", s.rsplit('\\').next().unwrap_or("")]));
        }
    }
    for (n, s) in &st.filters {
        r.push(vec!["filter".into(), n.clone(), s.clone()]);
    }
    for (pl, top) in &st.places {
        r.push(vec!["place".into(), pl.clone(), top.to_string()]);
    }
    r.extend(st.controls_recs());
    proto::encode(&r)
}

unsafe fn show_impl(p: &Proxy, owner: HWND) -> HRESULT {
    if p.in_show.get() || p.st.borrow().showing {
        return E_UNEXPECTED;
    }
    let reason = if host_exe() == "rusty-explorer.exe" {
        Some("inside Rusty Explorer")
    } else if p.st.borrow().has_filter {
        Some("the app filters items with IShellItemFilter")
    } else {
        None
    };
    let exe = picker_exe();
    if let (None, Some(exe)) = (reason, exe) {
        match run_picker(p, owner, &exe) {
            Ok(hr) => return hr,
            Err(e) => log(&format!("picker failed, showing the Windows dialog: {}", e)),
        }
    } else if let Some(r) = reason {
        log(&format!("Windows dialog: {}", r));
    }
    // the real dialog; marked so the shell's takeover (rusty-explorer dlgtake.rs) leaves it alone
    let root = if owner != 0 && IsWindow(owner) != 0 { GetAncestor(owner, GA_ROOT) } else { 0 };
    let prop = wz("RustyExplorer.NoTakeover");
    if root != 0 {
        SetPropW(root, prop.as_ptr(), 1);
    }
    let hr = vcall!(p.inner_dlg, 3, fn(HWND) -> HRESULT, owner);
    if root != 0 {
        RemovePropW(root, prop.as_ptr());
    }
    p.st.borrow_mut().done = false;
    hr
}

unsafe extern "system" fn show<const O: usize>(this: *mut c_void, owner: HWND) -> HRESULT {
    let p = px::<O>(this);
    // keep the object alive while the app's handlers run
    p.refs.fetch_add(1, Ordering::SeqCst);
    let hr = guard("Show", || show_impl(p, owner));
    rel::<OFF_MAIN>(p.main_ptr());
    hr
}

static CLASS: std::sync::Once = std::sync::Once::new();
const HOST_CLASS: &str = "RustyFileDialogHost";

unsafe fn run_picker(p: &Proxy, owner: HWND, exe: &str) -> Result<HRESULT, String> {
    CLASS.call_once(|| {
        let name = wz(HOST_CLASS);
        let wc = WNDCLASSW { style: 0, proc_: host_proc, cls: 0, wnd: 0, inst: own_module(), icon: 0, cursor: 0, bg: 0, menu: std::ptr::null(), name: name.as_ptr() };
        RegisterClassW(&wc);
        std::mem::forget(name);
    });
    let host = CreateWindowExW(0, wz(HOST_CLASS).as_ptr(), wz("").as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, 0, own_module(), std::ptr::null_mut());
    if host == 0 {
        return Err(format!("host window: error {}", GetLastError()));
    }
    ChangeWindowMessageFilterEx(host, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
    SetWindowLongPtrW(host, GWLP_USERDATA, p as *const Proxy as isize);
    let owner = if owner != 0 && IsWindow(owner) != 0 { GetAncestor(owner, GA_ROOT) } else { 0 };

    let dir = std::env::temp_dir();
    let file = dir.join(format!("rusty-pick-{}-{}.txt", GetCurrentProcessId(), GetTickCount64()));
    let req = request(p, owner, host);
    if let Err(e) = std::fs::write(&file, req.as_bytes()) {
        DestroyWindow(host);
        return Err(format!("request file: {}", e));
    }
    let mut cmd = wz(&format!("\"{}\" --pick \"{}\" {}", exe, file.display(), host));
    let mut si: STARTUPINFOW = std::mem::zeroed();
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
    if CreateProcessW(wz(exe).as_ptr(), cmd.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), 0, 0, std::ptr::null_mut(), std::ptr::null(), &mut si, &mut pi) == 0 {
        let e = GetLastError();
        let _ = std::fs::remove_file(&file);
        DestroyWindow(host);
        return Err(format!("starting {}: error {}", exe, e));
    }
    CloseHandle(pi.thread);
    AllowSetForegroundWindow(pi.pid);
    {
        let mut st = p.st.borrow_mut();
        st.showing = true;
        st.done = false;
        st.closed = None;
        st.result.clear();
        st.selection.clear();
        st.picker = 0;
    }
    // modal: the owner is disabled while the picker is open
    let disabled = owner != 0 && IsWindowEnabled(owner) != 0;
    if disabled {
        EnableWindow(owner, 0);
    }
    let mut quit: Option<i32> = None;
    loop {
        let r = MsgWaitForMultipleObjects(1, &pi.process, 0, u32::MAX, QS_ALLINPUT);
        if r == 0 {
            break;
        }
        let mut msg: MSG = std::mem::zeroed();
        while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                quit = Some(msg.wParam as i32);
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if quit.is_some() {
            // the app is shutting down: close the picker
            TerminateProcess(pi.process, 1);
            break;
        }
    }
    CloseHandle(pi.process);
    if disabled {
        EnableWindow(owner, 1);
        SetForegroundWindow(owner);
    }
    DestroyWindow(host);
    let _ = std::fs::remove_file(&file);
    if let Some(code) = quit {
        PostQuitMessage(code);
    }
    let mut st = p.st.borrow_mut();
    st.showing = false;
    st.picker = 0;
    if let Some(hr) = st.closed.take() {
        st.done = false;
        return Ok(hr);
    }
    if st.done && !st.result.is_empty() {
        if let Some(dir) = st.cur_folder.clone() {
            drop(st);
            let f = last_folder_file(p);
            if let Some(d) = std::path::Path::new(&f).parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(f, dir);
        }
        Ok(S_OK)
    } else {
        st.done = false;
        Ok(HR_CANCELLED)
    }
}

/// Send a command to the picker (while it is open).
fn send(p: &Proxy, code: usize, recs: &[Vec<String>]) {
    let h = p.st.borrow().picker;
    if h == 0 {
        return;
    }
    let text: Vec<u16> = proto::encode(recs).encode_utf16().collect();
    let cds = COPYDATASTRUCT { dwData: code, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as *const c_void };
    let mut r = 0usize;
    unsafe { SendMessageTimeoutW(h, WM_COPYDATA, 0, &cds as *const COPYDATASTRUCT as isize, SMTO_ABORTIFHUNG, 5000, &mut r) };
}

/// Every advised handler (IFileDialogEvents, IFileDialogControlEvents).
fn sinks(p: &Proxy) -> Vec<(*mut c_void, *mut c_void)> {
    let v: Vec<(*mut c_void, *mut c_void)> = p.st.borrow().sinks.iter().map(|s| (s.1, s.2)).collect();
    for (s, c) in &v {
        unsafe {
            add_ref(*s);
            add_ref(*c);
        }
    }
    v
}

/// Whether a handler's answer lets the dialog go on. E_NOTIMPL is a yes: a handler that has nothing to say
/// about it (Chrome and Edge answer that to every change of folder).
fn agrees(hr: HRESULT) -> bool {
    matches!(hr, S_OK | E_NOTIMPL)
}

fn release_sinks(v: Vec<(*mut c_void, *mut c_void)>) {
    for (s, c) in v {
        unsafe {
            release(s);
            release(c);
        }
    }
}

/// Messages from the picker, on the app's thread (inside the modal loop).
unsafe extern "system" fn host_proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg != WM_COPYDATA {
        return DefWindowProcW(h, msg, wp, lp);
    }
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Proxy;
    if p.is_null() || lp == 0 {
        return 0;
    }
    let p = &*p;
    let cds = &*(lp as *const COPYDATASTRUCT);
    let text = if cds.lpData.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2)) };
    let recs = proto::decode(&text);
    let mut answer = 1isize;
    let r = guard("picker message", || {
        p.in_show.set(true);
        answer = on_picker(p, cds.dwData, &recs);
        p.in_show.set(false);
        S_OK
    });
    if r < 0 {
        p.in_show.set(false);
    }
    answer
}

unsafe fn on_picker(p: &Proxy, code: usize, recs: &[Vec<String>]) -> isize {
    let me = p.main_ptr();
    let cust = p.cust_ptr();
    // the file name box comes with most messages
    if let Some(n) = proto::get(recs, "name") {
        p.st.borrow_mut().file_name = n.to_string();
    }
    match code {
        proto::READY => {
            let h = proto::get(recs, "hwnd").and_then(|v| v.parse().ok()).unwrap_or(0);
            p.st.borrow_mut().picker = h;
            1
        }
        proto::NAME => 1,
        proto::FOLDER => {
            let Some(f) = proto::get(recs, "folder") else { return 1 };
            let item = match shell_item(f) {
                Ok(i) => i,
                Err(_) => return 1,
            };
            let mut ok = 1;
            let v = sinks(p);
            for (s, _) in &v {
                if !agrees(vcall!(*s, 4, fn(*mut c_void, *mut c_void) -> HRESULT, me, item)) {
                    ok = 0;
                }
            }
            release_sinks(v);
            release(item);
            ok
        }
        proto::FOLDER_DONE => {
            if let Some(f) = proto::get(recs, "folder") {
                p.st.borrow_mut().cur_folder = Some(f.to_string());
            }
            let v = sinks(p);
            for (s, _) in &v {
                vcall!(*s, 5, fn(*mut c_void) -> HRESULT, me);
            }
            release_sinks(v);
            1
        }
        proto::SELECTION => {
            p.st.borrow_mut().selection = proto::all(recs, "path").iter().map(|s| s.to_string()).collect();
            let v = sinks(p);
            for (s, _) in &v {
                vcall!(*s, 6, fn(*mut c_void) -> HRESULT, me);
            }
            release_sinks(v);
            1
        }
        proto::TYPE => {
            if let Some(t) = proto::get(recs, "type").and_then(|v| v.parse().ok()) {
                p.st.borrow_mut().type_index = t;
            }
            let v = sinks(p);
            for (s, _) in &v {
                vcall!(*s, 8, fn(*mut c_void) -> HRESULT, me);
            }
            release_sinks(v);
            1
        }
        proto::OVERWRITE => {
            let Some(path) = proto::get(recs, "path") else { return 0 };
            let item = match shell_item(path) {
                Ok(i) => i,
                Err(_) => return 0,
            };
            let mut resp = 0u32;
            let v = sinks(p);
            for (s, _) in &v {
                let mut r = 0u32;
                if vcall!(*s, 9, fn(*mut c_void, *mut c_void, *mut u32) -> HRESULT, me, item, &mut r) >= 0 && r != 0 {
                    resp = r;
                }
            }
            release_sinks(v);
            release(item);
            resp as isize
        }
        proto::CONTROL => {
            let Some(r) = recs.first() else { return 1 };
            let id: u32 = r.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
            let arg = r.get(2).cloned().unwrap_or_default();
            // keep the model in step first, so handlers read the new state
            {
                let mut st = p.st.borrow_mut();
                if let Some(c) = st.ctl(id) {
                    match r[0].as_str() {
                        "check" => c.checked = arg == "1",
                        "edit" => c.text = arg.clone(),
                        "item" if matches!(c.kind, "combo" | "radio") => {
                            let it: u32 = arg.parse().unwrap_or(0);
                            for i in c.items.iter_mut() {
                                i.3 = i.0 == it;
                            }
                        }
                        _ => {}
                    }
                }
            }
            let v = sinks(p);
            for (_, c) in &v {
                if c.is_null() {
                    continue;
                }
                match r[0].as_str() {
                    "button" => {
                        vcall!(*c, 4, fn(*mut c_void, u32) -> HRESULT, cust, id);
                    }
                    "check" => {
                        vcall!(*c, 5, fn(*mut c_void, u32, BOOL) -> HRESULT, cust, id, (arg == "1") as BOOL);
                    }
                    "item" => {
                        vcall!(*c, 3, fn(*mut c_void, u32, u32) -> HRESULT, cust, id, arg.parse().unwrap_or(0));
                    }
                    "activating" => {
                        vcall!(*c, 6, fn(*mut c_void, u32) -> HRESULT, cust, id);
                    }
                    _ => {}
                }
            }
            release_sinks(v);
            1
        }
        proto::OK => {
            {
                let mut st = p.st.borrow_mut();
                st.result = proto::all(recs, "path").iter().map(|s| s.to_string()).collect();
                if let Some(t) = proto::get(recs, "type").and_then(|v| v.parse().ok()) {
                    st.type_index = t;
                }
                if let Some(f) = proto::get(recs, "folder") {
                    st.cur_folder = Some(f.to_string());
                }
                st.done = true;
            }
            let mut accept = 1;
            let v = sinks(p);
            for (s, _) in &v {
                if !agrees(vcall!(*s, 3, fn(*mut c_void) -> HRESULT, me)) {
                    accept = 0;
                }
            }
            release_sinks(v);
            if accept == 0 {
                p.st.borrow_mut().done = false;
            }
            accept
        }
        proto::CANCEL => {
            let mut st = p.st.borrow_mut();
            st.done = false;
            st.result.clear();
            1
        }
        _ => 0,
    }
}

// ------------------------------------------------------------------ class factory and exports

#[repr(C)]
struct Factory {
    vt: *const [*const c_void; 5],
    save: bool,
}
unsafe impl Sync for Factory {}

static VT_FACTORY: Table<5> = Table([
    f!(f_qi as unsafe extern "system" fn(_, _, _) -> _),
    f!(f_addref as unsafe extern "system" fn(_) -> _),
    f!(f_release as unsafe extern "system" fn(_) -> _),
    f!(f_create as unsafe extern "system" fn(_, _, _, _) -> _),
    f!(f_lock as unsafe extern "system" fn(_, _) -> _),
]);
static FACTORY_OPEN: Factory = Factory { vt: &VT_FACTORY.0, save: false };
static FACTORY_SAVE: Factory = Factory { vt: &VT_FACTORY.0, save: true };

unsafe extern "system" fn f_qi(this: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    if *riid == IID_IUNKNOWN || *riid == IID_ICLASSFACTORY {
        *out = this;
        S_OK
    } else {
        *out = std::ptr::null_mut();
        E_NOINTERFACE
    }
}
unsafe extern "system" fn f_addref(_this: *mut c_void) -> u32 {
    2
}
unsafe extern "system" fn f_release(_this: *mut c_void) -> u32 {
    1
}
unsafe extern "system" fn f_lock(_this: *mut c_void, _lock: BOOL) -> HRESULT {
    S_OK
}

/// The real dialog, from comdlg32 in the system folder.
unsafe fn create_inner(save: bool) -> Result<*mut c_void, HRESULT> {
    let mut buf = [0u16; 260];
    let n = GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) as usize;
    let path = format!(r"{}\comdlg32.dll", String::from_utf16_lossy(&buf[..n]));
    let m = LoadLibraryW(wz(&path).as_ptr());
    if m == 0 {
        return Err(E_FAIL);
    }
    let f = GetProcAddress(m, c"DllGetClassObject".as_ptr() as *const u8);
    if f.is_null() {
        return Err(E_FAIL);
    }
    let get: unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(f);
    let clsid = if save { CLSID_FILESAVEDIALOG } else { CLSID_FILEOPENDIALOG };
    let mut cf: *mut c_void = std::ptr::null_mut();
    let hr = get(&clsid, &IID_ICLASSFACTORY, &mut cf);
    if hr < 0 || cf.is_null() {
        return Err(if hr < 0 { hr } else { E_FAIL });
    }
    let mut obj: *mut c_void = std::ptr::null_mut();
    let hr = vcall!(cf, 3, fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT, std::ptr::null_mut(), &IID_IUNKNOWN, &mut obj);
    release(cf);
    if hr < 0 || obj.is_null() {
        return Err(if hr < 0 { hr } else { E_FAIL });
    }
    Ok(obj)
}

unsafe extern "system" fn f_create(this: *mut c_void, outer: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if out.is_null() || riid.is_null() {
        return E_POINTER;
    }
    *out = std::ptr::null_mut();
    if !outer.is_null() {
        return CLASS_E_NOAGGREGATION;
    }
    let save = (*(this as *const Factory)).save;
    guard("CreateInstance", || {
        let inner = match create_inner(save) {
            Ok(i) => i,
            Err(e) => {
                log(&format!("could not create the Windows dialog: {:#x}", e));
                return e;
            }
        };
        let inner_dlg = query(inner, if save { &IID_IFILESAVEDIALOG } else { &IID_IFILEOPENDIALOG });
        if inner_dlg.is_null() {
            release(inner);
            return E_NOINTERFACE;
        }
        let proxy = Box::new(Proxy {
            vt_main: if save { &VT_SAVE.0 } else { &VT_OPEN.0 },
            vt_dlg2: &VT_DLG2.0,
            vt_cust: &VT_CUST.0,
            vt_olew: &VT_OLEW.0,
            refs: AtomicU32::new(1),
            save,
            inner,
            inner_dlg,
            inner_dlg2: query(inner, &IID_IFILEDIALOG2),
            inner_cust: query(inner, &IID_IFILEDIALOGCUSTOMIZE),
            st: RefCell::new(St { type_index: 1, ..Default::default() }),
            in_show: Cell::new(false),
        });
        let p = Box::into_raw(proxy) as *mut c_void;
        let hr = qi::<OFF_MAIN>(p, riid, out);
        rel::<OFF_MAIN>(p);
        hr
    })
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if clsid.is_null() || out.is_null() {
        return E_POINTER;
    }
    let f: &Factory = if *clsid == CLSID_FILEOPENDIALOG {
        &FACTORY_OPEN
    } else if *clsid == CLSID_FILESAVEDIALOG {
        &FACTORY_SAVE
    } else {
        *out = std::ptr::null_mut();
        return CLASS_E_CLASSNOTAVAILABLE;
    };
    f_qi(f as *const Factory as *mut c_void, riid, out)
}

/// Stay loaded: apps may keep using the dialog's objects (cheap, and safe).
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
