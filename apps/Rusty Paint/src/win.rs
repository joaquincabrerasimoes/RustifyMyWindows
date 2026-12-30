//! Win32 beyond shared/gui.rs, and the small wrappers over it.
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use crate::gui::{gpu, wz, BOOL, HANDLE, HDC, HGDIOBJ, HRESULT, HWND, LPARAM, PCWSTR, POINT, RECT};
use crate::pix::{Bitmap, Px};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

#[repr(C)]
#[derive(Default)]
struct BITMAPINFOHEADER {
    biSize: u32,
    biWidth: i32,
    biHeight: i32,
    biPlanes: u16,
    biBitCount: u16,
    biCompression: u32,
    biSizeImage: u32,
    biXPelsPerMeter: i32,
    biYPelsPerMeter: i32,
    biClrUsed: u32,
    biClrImportant: u32,
}
#[repr(C)]
struct SIZE {
    cx: i32,
    cy: i32,
}
#[repr(C)]
struct MONITORINFO {
    cbSize: u32,
    rcMonitor: RECT,
    rcWork: RECT,
    dwFlags: u32,
}
#[repr(C)]
struct MEMORYSTATUSEX {
    dwLength: u32,
    dwMemoryLoad: u32,
    /// Total and available: physical, page file, virtual; then available extended virtual.
    ull: [u64; 7],
}
#[repr(C)]
struct POINTER_INFO {
    pointerType: u32,
    pointerId: u32,
    frameId: u32,
    pointerFlags: u32,
    sourceDevice: HANDLE,
    hwndTarget: HWND,
    points: [POINT; 4],
    dwTime: u32,
    historyCount: u32,
    InputData: i32,
    dwKeyStates: u32,
    PerformanceCount: u64,
    ButtonChangeType: i32,
}
#[repr(C)]
struct POINTER_PEN_INFO {
    pointerInfo: POINTER_INFO,
    penFlags: u32,
    penMask: u32,
    pressure: u32,
    rotation: u32,
    tiltX: i32,
    tiltY: i32,
}
#[repr(C)]
struct SHELLEXECUTEINFOW {
    cbSize: u32,
    fMask: u32,
    hwnd: HWND,
    lpVerb: PCWSTR,
    lpFile: PCWSTR,
    lpParameters: PCWSTR,
    lpDirectory: PCWSTR,
    nShow: i32,
    hInstApp: HANDLE,
    lpIDList: *mut c_void,
    lpClass: PCWSTR,
    hkeyClass: HANDLE,
    dwHotKey: u32,
    hIcon: HANDLE,
    hProcess: HANDLE,
}
#[repr(C)]
struct LOGFONTW {
    head: [i32; 5],
    /// Italic, underline, strikeout, charset, then precisions, quality and pitch.
    bytes: [u8; 8],
    face: [u16; 32],
}

pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_RBUTTONDBLCLK: u32 = 0x0206;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_DROPFILES: u32 = 0x0233;
pub const WM_POINTERUPDATE: u32 = 0x0245;
pub const WM_POINTERDOWN: u32 = 0x0246;
pub const WM_POINTERUP: u32 = 0x0247;

pub const CUR_ARROW: usize = 32512;
pub const CUR_IBEAM: usize = 32513;
pub const CUR_WAIT: usize = 32514;
pub const CUR_CROSS: usize = 32515;
pub const CUR_NWSE: usize = 32642;
pub const CUR_NESW: usize = 32643;
pub const CUR_WE: usize = 32644;
pub const CUR_NS: usize = 32645;
pub const CUR_MOVE: usize = 32646;
pub const CUR_HAND: usize = 32649;

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn SetWindowTextW(h: HWND, s: PCWSTR) -> BOOL;
    fn GetKeyState(vk: i32) -> i16;
    fn LoadCursorW(inst: HANDLE, name: usize) -> HANDLE;
    fn SetCursor(c: HANDLE) -> HANDLE;
    fn GetPointerPenInfo(id: u32, info: *mut POINTER_PEN_INFO) -> BOOL;
    fn OpenClipboard(h: HWND) -> BOOL;
    fn CloseClipboard() -> BOOL;
    fn EmptyClipboard() -> BOOL;
    fn SetClipboardData(f: u32, h: HANDLE) -> HANDLE;
    fn GetClipboardData(f: u32) -> HANDLE;
    fn RegisterClipboardFormatW(name: PCWSTR) -> u32;
    fn GetWindowLongPtrW(h: HWND, i: i32) -> isize;
    fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize;
    fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, cy: i32, flags: u32) -> BOOL;
    fn GetWindowRect(h: HWND, r: *mut RECT) -> BOOL;
    fn MonitorFromWindow(h: HWND, flags: u32) -> HANDLE;
    fn GetMonitorInfoW(m: HANDLE, i: *mut MONITORINFO) -> BOOL;
    fn ScreenToClient(h: HWND, p: *mut POINT) -> BOOL;
    fn SetForegroundWindow(h: HWND) -> BOOL;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    fn CreateCompatibleDC(dc: HDC) -> HDC;
    fn DeleteDC(dc: HDC) -> BOOL;
    fn DeleteObject(o: HGDIOBJ) -> BOOL;
    fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    fn CreateDIBSection(dc: HDC, bi: *const BITMAPINFOHEADER, usage: u32, bits: *mut *mut c_void, section: HANDLE, off: u32) -> HGDIOBJ;
    fn SetDIBitsToDevice(dc: HDC, x: i32, y: i32, w: u32, h: u32, sx: i32, sy: i32, start: u32, lines: u32, bits: *const c_void, bi: *const BITMAPINFOHEADER, usage: u32) -> i32;
    fn CreateFontW(h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strike: u32, charset: u32, outp: u32, clip: u32, quality: u32, pitch: u32, face: PCWSTR) -> HGDIOBJ;
    fn GetTextExtentPoint32W(dc: HDC, s: PCWSTR, n: i32, size: *mut SIZE) -> BOOL;
    fn TextOutW(dc: HDC, x: i32, y: i32, s: PCWSTR, n: i32) -> BOOL;
    fn SetTextColor(dc: HDC, c: u32) -> u32;
    fn SetBkMode(dc: HDC, m: i32) -> i32;
    fn GdiFlush() -> BOOL;
    fn EnumFontFamiliesExW(dc: HDC, lf: *const LOGFONTW, f: unsafe extern "system" fn(*const LOGFONTW, *const c_void, u32, LPARAM) -> i32, lp: LPARAM, flags: u32) -> i32;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GlobalAlloc(flags: u32, n: usize) -> HANDLE;
    fn GlobalLock(h: HANDLE) -> *mut c_void;
    fn GlobalUnlock(h: HANDLE) -> BOOL;
    fn GlobalSize(h: HANDLE) -> usize;
    fn GlobalFree(h: HANDLE) -> HANDLE;
    fn GlobalMemoryStatusEx(m: *mut MEMORYSTATUSEX) -> BOOL;
    fn ReplaceFileW(to: PCWSTR, from: PCWSTR, backup: PCWSTR, flags: u32, a: *mut c_void, b: *mut c_void) -> BOOL;
    fn MoveFileExW(from: PCWSTR, to: PCWSTR, flags: u32) -> BOOL;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn DragAcceptFiles(h: HWND, on: BOOL);
    fn DragQueryFileW(d: HANDLE, i: u32, s: *mut u16, n: u32) -> u32;
    fn DragFinish(d: HANDLE);
    fn ShellExecuteExW(i: *mut SHELLEXECUTEINFOW) -> BOOL;
    fn SHCreateItemFromParsingName(path: PCWSTR, bc: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(r: *mut c_void, flags: u32) -> HRESULT;
    fn CoUninitialize();
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> HRESULT;
    fn CoTaskMemFree(p: *mut c_void);
}

// ---- COM ---------------------------------------------------------------------------------------

/// COM on this thread, until dropped.
pub struct ComThread(bool);
impl ComThread {
    pub fn multi() -> ComThread {
        ComThread(unsafe { CoInitializeEx(null_mut(), 0) } >= 0)
    }
    fn apartment() -> ComThread {
        ComThread(unsafe { CoInitializeEx(null_mut(), 2 | 4) } >= 0)
    }
}
impl Drop for ComThread {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

/// An owned COM pointer.
pub struct Com(pub *mut c_void);
impl Com {
    /// The method at a vtable index.
    ///
    /// # Safety
    /// `T` must be the type of that method.
    pub unsafe fn f<T: Copy>(&self, i: usize) -> T {
        let vtable = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*vtable.add(i))
    }
    /// The object a call returns through its last parameter.
    pub fn from(f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, HRESULT> {
        let mut p = null_mut();
        let hr = f(&mut p);
        if hr < 0 || p.is_null() {
            return Err(if hr < 0 { hr } else { -1 });
        }
        Ok(Com(p))
    }
    pub fn create(clsid: &Guid, iid: &Guid) -> Result<Com, HRESULT> {
        Com::from(|p| unsafe { CoCreateInstance(clsid, null_mut(), 1, iid, p) })
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { self.f::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
    }
}

pub const OPEN_DIALOG: (Guid, Guid) = (Guid(0xDC1C5A9C, 0xE88A, 0x4DDE, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]), Guid(0xD57C7288, 0xD4AD, 0x4768, [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60]));
pub const SAVE_DIALOG: (Guid, Guid) = (Guid(0xC0B4E2F3, 0xBA21, 0x4773, [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B]), Guid(0x84BCCD23, 0x5FDE, 0x4CDB, [0xAE, 0xA4, 0xAF, 0x64, 0xB8, 0x3D, 0x78, 0xAB]));
const IID_SHELL_ITEM: Guid = Guid(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);

pub struct FileDialog<'a> {
    pub save: bool,
    /// (name, patterns)
    pub types: &'a [(&'a str, &'a str)],
    pub index: usize,
    pub folder: Option<PathBuf>,
    pub name: String,
}

/// Windows' Open or Save As dialog. Runs its own message loop: call it on a thread of its own.
/// Returns the file and the chosen type.
pub fn file_dialog(owner: HWND, d: &FileDialog) -> Result<Option<(PathBuf, usize)>, String> {
    let _com = ComThread::apartment();
    let fail = |what: &str, hr: HRESULT| format!("{what} (0x{:08X})", hr as u32);
    let ids = if d.save { SAVE_DIALOG } else { OPEN_DIALOG };
    let dlg = Com::create(&ids.0, &ids.1).map_err(|e| fail(tr!("Windows couldn't open its file dialog"), e))?;
    let names: Vec<(Vec<u16>, Vec<u16>)> = d.types.iter().map(|t| (wz(t.0), wz(t.1))).collect();
    let specs: Vec<[PCWSTR; 2]> = names.iter().map(|t| [t.0.as_ptr(), t.1.as_ptr()]).collect();
    let p = dlg.0;
    unsafe {
        type U = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
        type P = unsafe extern "system" fn(*mut c_void, *const c_void) -> HRESULT;
        dlg.f::<unsafe extern "system" fn(*mut c_void, u32, *const [PCWSTR; 2]) -> HRESULT>(4)(p, specs.len() as u32, specs.as_ptr());
        dlg.f::<U>(5)(p, d.index as u32 + 1);
        // file system only, existing paths; ask before replacing, or only existing files
        dlg.f::<U>(9)(p, 0x40 | 0x800 | 0x8 | if d.save { 0x2 } else { 0x1000 });
        if let Some(f) = &d.folder {
            let f = wz(&f.to_string_lossy());
            if let Ok(item) = Com::from(|o| SHCreateItemFromParsingName(f.as_ptr(), null_mut(), &IID_SHELL_ITEM, o)) {
                dlg.f::<P>(12)(p, item.0);
            }
        }
        if d.save {
            dlg.f::<P>(15)(p, wz(&d.name).as_ptr() as *const c_void);
            // makes the dialog add the extension of the chosen type
            dlg.f::<P>(22)(p, wz("png").as_ptr() as *const c_void);
        }
        let hr = dlg.f::<unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT>(3)(p, owner);
        if hr as u32 == 0x8007_04C7 {
            return Ok(None); // cancelled
        }
        if hr < 0 {
            return Err(fail(tr!("The file dialog failed"), hr));
        }
        let item = Com::from(|o| dlg.f::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT>(20)(p, o)).map_err(|e| fail(tr!("The file dialog gave no file"), e))?;
        let mut s: *mut u16 = null_mut();
        let hr = item.f::<unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> HRESULT>(5)(item.0, 0x8005_8000, &mut s);
        if hr < 0 || s.is_null() {
            return Err(fail(tr!("That place isn't a folder on a disk"), hr));
        }
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        use std::os::windows::ffi::OsStringExt;
        let path = PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(s, n)));
        CoTaskMemFree(s as *mut c_void);
        let mut i = 0u32;
        dlg.f::<unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT>(6)(p, &mut i);
        Ok(Some((path, (i as usize).saturating_sub(1))))
    }
}

// ---- window ------------------------------------------------------------------------------------

pub fn set_title(h: HWND, s: &str) {
    unsafe { SetWindowTextW(h, wz(s).as_ptr()) };
}
pub fn key_down(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}
pub fn set_cursor(id: usize) {
    unsafe { SetCursor(LoadCursorW(0, id)) };
}
pub fn to_front(h: HWND) {
    unsafe { SetForegroundWindow(h) };
}
pub fn client_point(h: HWND, x: i32, y: i32) -> (i32, i32) {
    let mut p = POINT { x, y };
    unsafe { ScreenToClient(h, &mut p) };
    (p.x, p.y)
}

/// Pressure (0..=1) and whether the eraser end is used, when this pointer is a pen.
pub fn pen(wp: usize) -> Option<(f32, bool)> {
    unsafe {
        let mut i: POINTER_PEN_INFO = std::mem::zeroed();
        if GetPointerPenInfo((wp & 0xFFFF) as u32, &mut i) == 0 {
            return None;
        }
        let p = if i.penMask & 1 != 0 { i.pressure as f32 / 1024.0 } else { 1.0 };
        Some((p, i.penFlags & 6 != 0))
    }
}

/// Cover the monitor without a frame; returns what `leave_full_screen` needs.
pub fn full_screen(h: HWND) -> (isize, RECT) {
    unsafe {
        let style = GetWindowLongPtrW(h, -16);
        let mut r = RECT::default();
        GetWindowRect(h, &mut r);
        let mut m: MONITORINFO = std::mem::zeroed();
        m.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(h, 2), &mut m);
        SetWindowLongPtrW(h, -16, style & !0x00CF_0000);
        let a = m.rcMonitor;
        SetWindowPos(h, 0, a.left, a.top, a.w(), a.h(), 0x20 | 0x200);
        (style, r)
    }
}
pub fn leave_full_screen(h: HWND, was: (isize, RECT)) {
    unsafe {
        SetWindowLongPtrW(h, -16, was.0);
        let r = was.1;
        SetWindowPos(h, 0, r.left, r.top, r.w(), r.h(), 0x20 | 0x200 | 4);
    }
}

pub fn accept_files(h: HWND) {
    unsafe { DragAcceptFiles(h, 1) };
}
pub fn dropped_file(wp: usize) -> Option<PathBuf> {
    unsafe {
        let d = wp as HANDLE;
        let f = drop_name(d);
        DragFinish(d);
        f
    }
}
unsafe fn drop_name(d: HANDLE) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let n = DragQueryFileW(d, 0, null_mut(), 0);
    let mut s = vec![0u16; n as usize + 1];
    let n = DragQueryFileW(d, 0, s.as_mut_ptr(), n + 1);
    (n > 0).then(|| PathBuf::from(std::ffi::OsString::from_wide(&s[..n as usize])))
}

/// Run a file's verb ("print") through the shell.
pub fn shell_verb(verb: &str, file: &Path) -> bool {
    let (v, f) = (wz(verb), wz(&file.to_string_lossy()));
    let _com = ComThread::apartment();
    unsafe {
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = 0x100 | 0x400;
        i.lpVerb = v.as_ptr();
        i.lpFile = f.as_ptr();
        i.nShow = 1;
        ShellExecuteExW(&mut i) != 0
    }
}

pub fn physical_memory() -> u64 {
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) == 0 {
            return 4 << 30;
        }
        m.ull[0]
    }
}

/// Put a finished file in the place of another, or where none was. The old file stays as it was
/// when this fails.
pub fn swap_file(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let w = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (f, t) = (w(from), w(to));
    unsafe {
        // keeps the old file's permissions and attributes
        if to.exists() && ReplaceFileW(t.as_ptr(), f.as_ptr(), null(), 2, null_mut(), null_mut()) != 0 {
            return Ok(());
        }
        // replace, and write through
        if MoveFileExW(f.as_ptr(), t.as_ptr(), 1 | 8) != 0 {
            return Ok(());
        }
    }
    Err(std::io::Error::last_os_error())
}

// ---- clipboard ---------------------------------------------------------------------------------

/// What an image paste can come from.
pub enum Clip {
    Png(Vec<u8>),
    Dib(Vec<u8>),
    File(PathBuf),
}

pub fn clipboard_image(h: HWND) -> Option<Clip> {
    unsafe {
        if OpenClipboard(h) == 0 {
            return None;
        }
        let bytes = |f: u32| {
            let g = GetClipboardData(f);
            let p = if g != 0 { GlobalLock(g) as *const u8 } else { null() };
            if p.is_null() {
                return None;
            }
            let v = std::slice::from_raw_parts(p, GlobalSize(g)).to_vec();
            GlobalUnlock(g);
            Some(v)
        };
        // CF_DIBV5 is always there with CF_DIB (Windows converts), and only it can carry alpha
        let mut out = bytes(RegisterClipboardFormatW(wz("PNG").as_ptr())).map(Clip::Png).or_else(|| bytes(17).map(Clip::Dib)).or_else(|| bytes(8).map(Clip::Dib));
        if out.is_none() {
            let d = GetClipboardData(15);
            if d != 0 {
                out = drop_name(d).map(Clip::File);
            }
        }
        CloseClipboard();
        out
    }
}

/// Copy as PNG (exact, with transparency) and as a bitmap for the other programs.
pub fn copy_image(h: HWND, b: &Bitmap, png: Option<Vec<u8>>) -> bool {
    unsafe {
        if OpenClipboard(h) == 0 {
            return false;
        }
        EmptyClipboard();
        let put = |f: u32, head: &[u8], write: &dyn Fn(&mut [u8]), n: usize| {
            let g = GlobalAlloc(2, head.len() + n);
            let p = if g != 0 { GlobalLock(g) as *mut u8 } else { null_mut() };
            if p.is_null() {
                return false;
            }
            std::ptr::copy_nonoverlapping(head.as_ptr(), p, head.len());
            write(std::slice::from_raw_parts_mut(p.add(head.len()), n));
            GlobalUnlock(g);
            let ok = SetClipboardData(f, g) != 0;
            if !ok {
                GlobalFree(g);
            }
            ok
        };
        if let Some(png) = png {
            put(RegisterClipboardFormatW(wz("PNG").as_ptr()), &png, &|_| (), 0);
        }
        let row = b.w as usize * 4;
        let ok = put(17, &dib_header(b.w, b.h), &|out| {
            // bottom up
            let mut line = vec![[0u8; 4]; b.w as usize];
            for (y, o) in out.chunks_exact_mut(row).enumerate() {
                b.row(b.h - 1 - y as i32, &mut line);
                for (o, p) in o.chunks_exact_mut(4).zip(&line) {
                    o.copy_from_slice(p);
                }
            }
        }, row * b.h as usize);
        CloseClipboard();
        ok
    }
}

/// BITMAPV5HEADER for 32-bit pixels with alpha, sRGB.
fn dib_header(w: i32, h: i32) -> Vec<u8> {
    let mut v = Vec::with_capacity(124);
    for x in [124u32, w as u32, h as u32, 1 | 32 << 16, 3, (w as u32).wrapping_mul(h as u32).wrapping_mul(4), 0, 0, 0, 0, 0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000, 0x7352_4742] {
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.resize(108, 0);
    v.extend_from_slice(&4u32.to_le_bytes()); // intent: LCS_GM_IMAGES
    v.resize(124, 0);
    v
}

/// A 32-bit clipboard bitmap; None when it is another kind (WIC reads those).
pub fn read_dib(d: &[u8]) -> Option<Bitmap> {
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (size, w, h) = (u(0)? as usize, u(4)? as i32, u(8)? as i32);
    let (bits, comp) = (u(12)? >> 16, u(16)?);
    if bits != 32 || size < 40 || (comp != 0 && comp != 3) {
        return None;
    }
    crate::files::check_size(w as i64, h.unsigned_abs() as i64).ok()?;
    let masks_after = if comp == 3 && size == 40 { 12 } else { 0 };
    if comp == 3 && (u(40)?, u(44)?, u(48)?) != (0x00FF_0000, 0xFF00, 0xFF) {
        return None;
    }
    let mut px = d.get(size + masks_after..)?;
    let need = w as usize * h.unsigned_abs() as usize * 4;
    // some programs put the masks after a long header too
    if comp == 3 && size > 40 && px.len() >= need + 12 && px[..12] == d[40..52] {
        px = &px[12..];
    }
    let px = px.get(..need)?;
    // most programs leave the fourth byte at 0 without meaning transparent
    let alpha = px.chunks_exact(4).any(|p| p[3] != 0) && (size < 56 || comp == 0 || u(52)? == 0xFF00_0000);
    let rows = h.unsigned_abs() as usize;
    Some(Bitmap::build(w, rows as i32, |x, y| {
        let y = if h > 0 { rows - 1 - y as usize } else { y as usize };
        let i = (y * w as usize + x as usize) * 4;
        [px[i], px[i + 1], px[i + 2], if alpha { px[i + 3] } else { 255 }]
    }))
}

/// A whole .bmp file around a clipboard bitmap.
pub fn dib_file(d: &[u8]) -> Option<Vec<u8>> {
    let u = |o: usize| d.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (size, bits, comp, used) = (u(0)?, u(12)? >> 16, u(16)?, u(32)?);
    let colors = if used > 0 { used.min(256) } else if bits <= 8 { 1 << bits } else { 0 };
    let masks = if comp == 3 && size == 40 { 12 } else { 0 };
    let mut f = b"BM".to_vec();
    f.extend_from_slice(&(14 + d.len() as u32).to_le_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&(14u32.checked_add(size)? + masks + colors * 4).to_le_bytes());
    f.extend_from_slice(d);
    Some(f)
}

// ---- drawing -----------------------------------------------------------------------------------

fn bmi(w: i32, h: i32) -> BITMAPINFOHEADER {
    BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }
}

/// Copy opaque pixels to the screen as they are.
pub fn blit(dc: HDC, x: i32, y: i32, w: i32, h: i32, px: &[Px]) {
    if w > 0 && h > 0 && px.len() >= w as usize * h as usize {
        let r = [x, y, x + w, y + h];
        let draw = || _ = unsafe { SetDIBitsToDevice(dc, x, y, w as u32, h as u32, 0, 0, 0, h as u32, px.as_ptr() as *const c_void, &bmi(w, h), 0) };
        if !gpu::on(dc) {
            draw();
        } else if !gpu::picture_bytes(dc, &r, w, h, px.as_flattened(), true) {
            gpu::through(dc, &r, &mut || draw());
        }
    }
}

/// A memory picture GDI can draw on.
pub struct Surface {
    pub dc: HDC,
    bmp: HGDIOBJ,
    old: HGDIOBJ,
    bits: *mut Px,
    pub w: i32,
    pub h: i32,
}
impl Surface {
    pub fn new(w: i32, h: i32) -> Option<Surface> {
        unsafe {
            let dc = CreateCompatibleDC(0);
            let mut bits = null_mut();
            let bmp = CreateDIBSection(dc, &bmi(w.max(1), h.max(1)), 0, &mut bits, 0, 0);
            if bmp == 0 || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            Some(Surface { dc, bmp, old, bits: bits as *mut Px, w: w.max(1), h: h.max(1) })
        }
    }
    pub fn pixels(&mut self) -> &mut [Px] {
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.w as usize * self.h as usize)
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// A font on a DC of its own, to measure and draw the text tool's text.
pub struct Font {
    dc: HDC,
    font: HGDIOBJ,
    old: HGDIOBJ,
}
impl Font {
    pub fn new(face: &str, size: i32, bold: bool, italic: bool) -> Font {
        unsafe {
            let dc = CreateCompatibleDC(0);
            // grey antialiasing: ClearType has a colour for each side
            let font = CreateFontW(-size, 0, 0, 0, if bold { 700 } else { 400 }, italic as u32, 0, 0, 1, 0, 0, 4, 0, wz(face).as_ptr());
            let old = SelectObject(dc, font);
            Font { dc, font, old }
        }
    }
    pub fn size(&self, s: &[u16]) -> (i32, i32) {
        // an empty line is as high as any other
        let one = [32u16];
        let t = if s.is_empty() { &one[..] } else { s };
        let mut z = SIZE { cx: 0, cy: 0 };
        unsafe { GetTextExtentPoint32W(self.dc, t.as_ptr(), t.len() as i32, &mut z) };
        (if s.is_empty() { 0 } else { z.cx }, z.cy.max(1))
    }
    pub fn draw(&self, on: &Surface, x: i32, y: i32, s: &[u16]) {
        if s.is_empty() {
            return;
        }
        unsafe {
            let old = SelectObject(on.dc, self.font);
            SetTextColor(on.dc, 0x00FF_FFFF);
            SetBkMode(on.dc, 1);
            TextOutW(on.dc, x, y, s.as_ptr(), s.len() as i32);
            SelectObject(on.dc, old);
        }
    }
}
impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.font);
            DeleteDC(self.dc);
        }
    }
}

unsafe extern "system" fn font_name(lf: *const LOGFONTW, _: *const c_void, _: u32, lp: LPARAM) -> i32 {
    let out = &mut *(lp as *mut Vec<String>);
    let f = &(*lf).face;
    let s = String::from_utf16_lossy(&f[..f.iter().position(|&c| c == 0).unwrap_or(32)]);
    // @ marks the vertical variant
    if !s.starts_with('@') {
        out.push(s);
    }
    1
}

/// The installed font families.
pub fn fonts() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    unsafe {
        let dc = CreateCompatibleDC(0);
        let mut lf: LOGFONTW = std::mem::zeroed();
        lf.bytes[3] = 1; // DEFAULT_CHARSET: every font
        EnumFontFamiliesExW(dc, &lf, font_name, &mut out as *mut _ as LPARAM, 0);
        DeleteDC(dc);
    }
    out.sort_by_key(|s| s.to_lowercase());
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn struct_sizes() {
        // 64-bit sizes from the Windows SDK's headers
        assert_eq!(size_of::<POINTER_INFO>(), 96);
        assert_eq!(size_of::<POINTER_PEN_INFO>(), 120);
        assert_eq!(size_of::<SHELLEXECUTEINFOW>(), 112);
        assert_eq!(size_of::<LOGFONTW>(), 92);
        assert_eq!(size_of::<MEMORYSTATUSEX>(), 64);
        assert_eq!(size_of::<MONITORINFO>(), 40);
        assert_eq!(dib_header(3, 4).len(), 124);
    }

    #[test]
    fn dib_with_and_without_alpha() {
        let b = Bitmap::build(5, 3, |x, y| [x as u8 * 9, y as u8 * 7, 3, 100 + x as u8]);
        let mut d = dib_header(5, 3);
        for y in (0..3).rev() {
            for x in 0..5 {
                d.extend_from_slice(&b.get(x, y));
            }
        }
        let r = read_dib(&d).unwrap();
        assert!((0..3).all(|y| (0..5).all(|x| r.get(x, y) == b.get(x, y))));
        // an unused fourth byte is not transparency
        d[124..].chunks_exact_mut(4).for_each(|p| p[3] = 0);
        assert_eq!(read_dib(&d).unwrap().get(1, 1), [9, 7, 3, 255]);
        assert!(read_dib(&d[..100]).is_none() && read_dib(&d[..140]).is_none());
    }
}
