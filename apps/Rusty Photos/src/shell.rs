//! What the shell does for the app: dialogs, Recycle Bin, clipboard, opening and printing files,
//! the desktop background, and the window calls the shared window layer doesn't have.

use crate::call;
use crate::com::*;
use crate::gui::{wz, BOOL, HANDLE, HWND, POINT, RECT};
use crate::pic::{over, Pic};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

const IID_SHELL_ITEM: Guid = Guid(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);
const CLSID_FILE_OPERATION: Guid = Guid(0x3AD05575, 0x8857, 0x4850, [0x92, 0x77, 0x11, 0xB8, 0x5B, 0xDB, 0x8E, 0x09]);
const IID_FILE_OPERATION: Guid = Guid(0x947AAB5F, 0x0A5C, 0x4C13, [0xB4, 0xD6, 0x4B, 0xF7, 0x83, 0x6F, 0xC9, 0xF8]);
const CLSID_OPEN_DIALOG: Guid = Guid(0xDC1C5A9C, 0xE88A, 0x4DDE, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]);
const IID_OPEN_DIALOG: Guid = Guid(0xD57C7288, 0xD4AD, 0x4768, [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60]);
const CLSID_SAVE_DIALOG: Guid = Guid(0xC0B4E2F3, 0xBA21, 0x4773, [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B]);
const IID_SAVE_DIALOG: Guid = Guid(0x84BCCD23, 0x5FDE, 0x4CDB, [0xAE, 0xA4, 0xAF, 0x64, 0xB8, 0x3D, 0x78, 0xAB]);
const FILE_SYSTEM_PATH: u32 = 0x8005_8000; // SIGDN_FILESYSPATH

#[repr(C)]
struct ExecuteInfo {
    size: u32,
    mask: u32,
    hwnd: HWND,
    verb: *const u16,
    file: *const u16,
    params: *const u16,
    dir: *const u16,
    show: i32,
    inst: HANDLE,
    idlist: *mut c_void,
    class: *const u16,
    key: isize,
    hotkey: u32,
    icon: HANDLE,
    process: HANDLE,
}
#[repr(C)]
struct OpenAsInfo {
    file: *const u16,
    class: *const u16,
    flags: i32,
}
#[repr(C)]
struct WindowPlacement {
    length: u32,
    flags: u32,
    show: u32,
    min: POINT,
    max: POINT,
    normal: RECT,
}
#[repr(C)]
struct MonitorInfo {
    size: u32,
    monitor: RECT,
    work: RECT,
    flags: u32,
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn SHCreateItemFromParsingName(name: *const u16, ctx: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> i32;
    fn ShellExecuteExW(i: *mut ExecuteInfo) -> BOOL;
    fn SHOpenWithDialog(h: HWND, i: *const OpenAsInfo) -> i32;
    fn SHParseDisplayName(name: *const u16, ctx: *mut c_void, out: *mut *mut c_void, attrs: u32, got: *mut u32) -> i32;
    fn SHOpenFolderAndSelectItems(folder: *const c_void, n: u32, items: *const *const c_void, flags: u32) -> i32;
    fn DragAcceptFiles(h: HWND, on: BOOL);
    fn DragQueryFileW(drop: HANDLE, i: u32, out: *mut u16, n: u32) -> u32;
    fn DragFinish(drop: HANDLE);
}
#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn MessageBoxW(h: HWND, text: *const u16, title: *const u16, flags: u32) -> i32;
    fn SystemParametersInfoW(action: u32, n: u32, p: *mut c_void, flags: u32) -> BOOL;
    fn OpenClipboard(h: HWND) -> BOOL;
    fn CloseClipboard() -> BOOL;
    fn EmptyClipboard() -> BOOL;
    fn SetClipboardData(f: u32, h: HANDLE) -> HANDLE;
    fn SetWindowTextW(h: HWND, s: *const u16) -> BOOL;
    fn GetWindowPlacement(h: HWND, p: *mut WindowPlacement) -> BOOL;
    fn SetWindowPlacement(h: HWND, p: *const WindowPlacement) -> BOOL;
    fn GetWindowLongPtrW(h: HWND, i: i32) -> isize;
    fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize;
    fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, cy: i32, flags: u32) -> BOOL;
    fn MonitorFromWindow(h: HWND, flags: u32) -> HANDLE;
    fn GetMonitorInfoW(m: HANDLE, i: *mut MonitorInfo) -> BOOL;
    fn LoadCursorW(inst: HANDLE, name: usize) -> HANDLE;
    fn SetCursor(c: HANDLE) -> HANDLE;
    fn GetKeyState(k: i32) -> i16;
    fn GetDoubleClickTime() -> u32;
    fn ScreenToClient(h: HWND, p: *mut POINT) -> BOOL;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    fn GlobalAlloc(flags: u32, n: usize) -> HANDLE;
    fn GlobalLock(h: HANDLE) -> *mut c_void;
    fn GlobalUnlock(h: HANDLE) -> BOOL;
    fn GlobalFree(h: HANDLE) -> HANDLE;
    fn SetThreadExecutionState(flags: u32) -> u32;
}

fn path_wz(p: &Path) -> Vec<u16> {
    wz(&p.to_string_lossy())
}

fn shell_item(p: &Path) -> Result<Com, Error> {
    let name = path_wz(p);
    create(tr!("Finding the file"), |out| unsafe { SHCreateItemFromParsingName(name.as_ptr(), null_mut(), &IID_SHELL_ITEM, out) })
}

// ---- questions ----

pub fn ask(hwnd: HWND, title: &str, text: &str) -> bool {
    // MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2; 6 = IDYES
    unsafe { MessageBoxW(hwnd, wz(text).as_ptr(), wz(title).as_ptr(), 0x4 | 0x30 | 0x100) == 6 }
}

/// Choose a folder. COM must be running on this thread.
pub fn pick_folder(hwnd: HWND) -> Option<PathBuf> {
    let d = instance("", &CLSID_OPEN_DIALOG, &IID_OPEN_DIALOG).ok()?;
    unsafe {
        call!(d, 9, 0x20 | 0x40 | 0x800 => u32); // FOS_PICKFOLDERS | FORCEFILESYSTEM | PATHMUSTEXIST
        call!(d, 17, wz("Add a folder to Rusty Photos").as_ptr() => *const u16);
        dialog_path(&d, hwnd)
    }
}

/// Where to save a picture; the dialog asks before an existing file is chosen.
pub fn pick_save(hwnd: HWND, dir: &Path, name: &str) -> Option<PathBuf> {
    let d = instance("", &CLSID_SAVE_DIALOG, &IID_SAVE_DIALOG).ok()?;
    let types = [(tr!("JPEG picture"), "*.jpg;*.jpeg"), (tr!("PNG picture"), "*.png"), (tr!("TIFF picture"), "*.tif;*.tiff"), (tr!("Bitmap"), "*.bmp")].map(|(a, b)| (wz(a), wz(b)));
    let spec: Vec<[*const u16; 2]> = types.iter().map(|(a, b)| [a.as_ptr(), b.as_ptr()]).collect();
    let ext = crate::files::extension(Path::new(name));
    let index = match ext.as_str() {
        "png" => 2,
        "tif" | "tiff" => 3,
        "bmp" | "dib" => 4,
        _ => 1,
    };
    unsafe {
        call!(d, 9, 0x2 | 0x40 | 0x800 => u32); // FOS_OVERWRITEPROMPT | FORCEFILESYSTEM | PATHMUSTEXIST
        call!(d, 4, spec.len() as u32 => u32, spec.as_ptr() => *const [*const u16; 2]);
        call!(d, 5, index => u32);
        call!(d, 22, wz(&ext).as_ptr() => *const u16);
        call!(d, 15, wz(name).as_ptr() => *const u16);
        if let Ok(f) = shell_item(dir) {
            call!(d, 12, f.0 => *mut c_void);
        }
        dialog_path(&d, hwnd)
    }
}

unsafe fn dialog_path(d: &Com, hwnd: HWND) -> Option<PathBuf> {
    if call!(d, 3, hwnd => HWND) != 0 {
        return None;
    }
    let item = create("", |p| call!(d, 20, p => *mut *mut c_void)).ok()?;
    let mut s = null_mut::<u16>();
    if call!(item, 5, FILE_SYSTEM_PATH => u32, &mut s => *mut *mut u16) < 0 {
        return None;
    }
    let p = wide(s);
    CoTaskMemFree(s as *mut c_void);
    (!p.is_empty()).then(|| p.into())
}

// ---- files ----

/// Move files to the Recycle Bin. Windows asks when one would be deleted for good instead (on a
/// network drive, for example). Gives the files that are gone.
pub fn recycle(hwnd: HWND, paths: Vec<PathBuf>) -> (Vec<PathBuf>, Option<String>) {
    let _com = Apartment::single();
    let run = || unsafe {
        let op = instance(tr!("Starting the delete"), &CLSID_FILE_OPERATION, &IID_FILE_OPERATION)?;
        // FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING
        check(call!(op, 5, 0x40 | 0x10 | 0x4000 => u32), tr!("Starting the delete"))?;
        call!(op, 9, hwnd => HWND);
        for p in &paths {
            if let Ok(i) = shell_item(p) {
                check(call!(op, 18, i.0 => *mut c_void, null_mut() => *mut c_void), tr!("Deleting"))?;
            }
        }
        check(call!(op, 21), tr!("Deleting"))
    };
    let r: Result<(), Error> = run();
    let left = paths.iter().filter(|p| p.exists()).count();
    let error = match r {
        Err(e) if left > 0 => Some(e.0),
        _ => None,
    };
    (paths.into_iter().filter(|p| !p.exists()).collect(), error)
}

/// Run a verb of a file ("open", "print").
pub fn execute(hwnd: HWND, verb: &str, target: &str) -> bool {
    let (v, f) = (wz(verb), wz(target));
    let mut i = ExecuteInfo {
        size: std::mem::size_of::<ExecuteInfo>() as u32,
        // SEE_MASK_INVOKEIDLIST for files, to reach verbs of shell extensions; no error boxes
        mask: 0x400 | if target.contains(':') && !target.starts_with("ms-") { 0xC } else { 0 },
        hwnd,
        verb: v.as_ptr(),
        file: f.as_ptr(),
        params: null(),
        dir: null(),
        show: 1,
        inst: 0,
        idlist: null_mut(),
        class: null(),
        key: 0,
        hotkey: 0,
        icon: 0,
        process: 0,
    };
    unsafe { ShellExecuteExW(&mut i) != 0 }
}

pub fn open_with(hwnd: HWND, p: &Path) {
    let f = path_wz(p);
    // OAIF_ALLOW_REGISTRATION | OAIF_EXEC
    let i = OpenAsInfo { file: f.as_ptr(), class: null(), flags: 0x1 | 0x4 };
    unsafe { SHOpenWithDialog(hwnd, &i) };
}

/// Open the file's folder with the file selected.
pub fn show_in_folder(p: &Path) -> bool {
    unsafe {
        let mut id = null_mut();
        if SHParseDisplayName(path_wz(p).as_ptr(), null_mut(), &mut id, 0, null_mut()) < 0 {
            return false;
        }
        let r = SHOpenFolderAndSelectItems(id, 0, null(), 0);
        CoTaskMemFree(id);
        r >= 0
    }
}

pub fn set_background(p: &Path) -> bool {
    let mut f = path_wz(p);
    // SPI_SETDESKWALLPAPER; SPIF_UPDATEINIFILE | SPIF_SENDCHANGE
    unsafe { SystemParametersInfoW(0x14, 0, f.as_mut_ptr() as *mut c_void, 3) != 0 }
}

// ---- clipboard ----

pub const CF_DIB: u32 = 8;
pub const CF_HDROP: u32 = 15;

/// A picture as a device independent bitmap: 24 bits, bottom-up, which every program reads.
pub fn dib(p: &Pic) -> Vec<u8> {
    let (w, h) = (p.w as usize, p.h as usize);
    let stride = (w * 3 + 3) & !3;
    let mut d = Vec::with_capacity(40 + stride * h);
    for v in [40, p.w, p.h, 1 | 24 << 16, 0, (stride * h) as u32, 3780, 3780, 0, 0] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    for row in p.px.chunks_exact(w.max(1)).rev() {
        let start = d.len();
        for c in row {
            d.extend_from_slice(&over(*c, 0xFFFF_FFFF).to_le_bytes()[..3]);
        }
        d.resize(start + stride, 0);
    }
    d
}

/// Files, the way Explorer copies them (DROPFILES).
pub fn file_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut d = vec![];
    for v in [20u32, 0, 0, 0, 1] {
        d.extend_from_slice(&v.to_le_bytes());
    }
    for p in paths {
        path_wz(p).iter().for_each(|c| d.extend_from_slice(&c.to_le_bytes()));
    }
    d.extend_from_slice(&[0, 0]);
    d
}

pub fn set_clipboard(hwnd: HWND, data: &[(u32, Vec<u8>)]) -> bool {
    unsafe {
        if OpenClipboard(hwnd) == 0 {
            return false;
        }
        EmptyClipboard();
        let mut ok = true;
        for (format, bytes) in data {
            let h = GlobalAlloc(2, bytes.len());
            let p = if h != 0 { GlobalLock(h) } else { null_mut() };
            if p.is_null() {
                ok = false;
                continue;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
            GlobalUnlock(h);
            if SetClipboardData(*format, h) == 0 {
                GlobalFree(h);
                ok = false;
            }
        }
        CloseClipboard();
        ok
    }
}

// ---- window ----

pub fn set_title(hwnd: HWND, s: &str) {
    unsafe { SetWindowTextW(hwnd, wz(s).as_ptr()) };
}

pub fn accept_files(hwnd: HWND) {
    unsafe { DragAcceptFiles(hwnd, 1) };
}

/// The files of a WM_DROPFILES.
pub fn dropped(drop: HANDLE) -> Vec<PathBuf> {
    unsafe {
        let n = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
        let v = (0..n).map(|i| {
            let len = DragQueryFileW(drop, i, null_mut(), 0);
            let mut s = vec![0u16; len as usize + 1];
            DragQueryFileW(drop, i, s.as_mut_ptr(), len + 1);
            PathBuf::from(String::from_utf16_lossy(&s[..len as usize]))
        });
        let v = v.collect();
        DragFinish(drop);
        v
    }
}

/// The window's size when it isn't maximized, in pixels, and whether it is.
pub fn placement(hwnd: HWND) -> Option<(i32, i32, bool)> {
    unsafe {
        let mut p: WindowPlacement = std::mem::zeroed();
        p.length = std::mem::size_of::<WindowPlacement>() as u32;
        (GetWindowPlacement(hwnd, &mut p) != 0).then(|| (p.normal.w(), p.normal.h(), p.show == 3))
    }
}

pub fn maximize(hwnd: HWND) {
    unsafe {
        let mut p: WindowPlacement = std::mem::zeroed();
        p.length = std::mem::size_of::<WindowPlacement>() as u32;
        if GetWindowPlacement(hwnd, &mut p) != 0 {
            p.show = 3;
            SetWindowPlacement(hwnd, &p);
        }
    }
}

/// How a window was before it filled the screen.
pub struct Before {
    style: isize,
    place: WindowPlacement,
}

const FRAME_STYLE: isize = 0x00CF_0000; // WS_OVERLAPPEDWINDOW

pub fn full_screen(hwnd: HWND) -> Option<Before> {
    unsafe {
        let mut place: WindowPlacement = std::mem::zeroed();
        place.length = std::mem::size_of::<WindowPlacement>() as u32;
        let mut m: MonitorInfo = std::mem::zeroed();
        m.size = std::mem::size_of::<MonitorInfo>() as u32;
        if GetWindowPlacement(hwnd, &mut place) == 0 || GetMonitorInfoW(MonitorFromWindow(hwnd, 2), &mut m) == 0 {
            return None;
        }
        let style = GetWindowLongPtrW(hwnd, -16);
        SetWindowLongPtrW(hwnd, -16, style & !FRAME_STYLE);
        let r = m.monitor;
        // SWP_NOOWNERZORDER | SWP_FRAMECHANGED
        SetWindowPos(hwnd, 0, r.left, r.top, r.w(), r.h(), 0x220);
        Some(Before { style, place })
    }
}

pub fn leave_full_screen(hwnd: HWND, b: &Before) {
    unsafe {
        SetWindowLongPtrW(hwnd, -16, b.style);
        SetWindowPlacement(hwnd, &b.place);
        // SWP_NOMOVE | NOSIZE | NOZORDER | NOOWNERZORDER | FRAMECHANGED
        SetWindowPos(hwnd, 0, 0, 0, 0, 0, 0x227);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Cursor {
    Arrow = 32512,
    Cross = 32515,
    /// Along the diagonal from the top left.
    Falling = 32642,
    Rising = 32643,
    Horizontal = 32644,
    Vertical = 32645,
    Move = 32646,
    Text = 32513,
}

pub fn set_cursor(c: Cursor) {
    unsafe { SetCursor(LoadCursorW(0, c as usize)) };
}

pub fn key_down(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}

pub fn double_click_ms() -> u32 {
    unsafe { GetDoubleClickTime() }
}

pub fn to_client(hwnd: HWND, x: i32, y: i32) -> (i32, i32) {
    let mut p = POINT { x, y };
    unsafe { ScreenToClient(hwnd, &mut p) };
    (p.x, p.y)
}

/// Keep the screen on, for a slideshow or a video.
pub fn keep_awake(on: bool) {
    // ES_CONTINUOUS, with ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    unsafe { SetThreadExecutionState(if on { 0x8000_0003 } else { 0x8000_0000 }) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_formats() {
        let d = dib(&Pic { w: 1, h: 2, px: vec![0xFF01_0203, 0] });
        assert_eq!(d.len(), 40 + 8);
        // bottom row first: transparent becomes white
        assert_eq!(d[40..], [255, 255, 255, 0, 3, 2, 1, 0]);
        let f = file_list(&[PathBuf::from("C:\\a"), PathBuf::from("C:\\b")]);
        assert_eq!(f.len(), 20 + 5 * 2 * 2 + 2);
        assert_eq!(f[0], 20);
        assert_eq!(f[f.len() - 4..], [0; 4]);
    }

    #[test]
    fn struct_sizes() {
        // shellapi.h and winuser.h, 64-bit
        assert_eq!(std::mem::size_of::<ExecuteInfo>(), 112);
        assert_eq!(std::mem::size_of::<OpenAsInfo>(), 24);
        assert_eq!(std::mem::size_of::<WindowPlacement>(), 44);
        assert_eq!(std::mem::size_of::<MonitorInfo>(), 40);
    }

    /// Moves a file it makes to the Recycle Bin, so it only runs when asked for.
    #[test]
    #[ignore]
    fn to_the_recycle_bin() {
        let f = std::env::temp_dir().join("rusty-photos-recycle-test.txt");
        std::fs::write(&f, "x").unwrap();
        let (gone, e) = recycle(0, vec![f.clone()]);
        assert_eq!((gone, e.is_none()), (vec![f.clone()], true));
        assert!(!f.exists());
    }
}
