//! The Windows calls of Rusty Notepad that shared/gui.rs doesn't have.
#![allow(non_snake_case, clippy::upper_case_acronyms)]

use crate::gui::{wz, BOOL, HANDLE, HDC, HGDIOBJ, HRESULT, HWND, LPARAM, LRESULT, PCWSTR, POINT, RECT, WPARAM};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: u32,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: u32,
    pub pt: POINT,
    pub lPrivate: u32,
}
#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: WNDPROC,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HANDLE,
    pub hIcon: HANDLE,
    pub hCursor: HANDLE,
    pub hbrBackground: HANDLE,
    pub lpszMenuName: PCWSTR,
    pub lpszClassName: PCWSTR,
    pub hIconSm: HANDLE,
}
#[repr(C)]
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [u8; 32],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ACCEL {
    pub fVirt: u8,
    pub key: u16,
    pub cmd: u16,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WINDOWPLACEMENT {
    pub length: u32,
    pub flags: u32,
    pub showCmd: u32,
    pub ptMinPosition: POINT,
    pub ptMaxPosition: POINT,
    pub rcNormalPosition: RECT,
}
#[repr(C)]
pub struct MINMAXINFO {
    pub reserved: POINT,
    pub max_size: POINT,
    pub max_position: POINT,
    pub min_track: POINT,
    pub max_track: POINT,
}
#[repr(C)]
pub struct COPYDATASTRUCT {
    pub dwData: usize,
    pub cbData: u32,
    pub lpData: *const c_void,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LOGFONTW {
    pub lfHeight: i32,
    pub lfWidth: i32,
    pub lfEscapement: i32,
    pub lfOrientation: i32,
    pub lfWeight: i32,
    pub lfItalic: u8,
    pub lfUnderline: u8,
    pub lfStrikeOut: u8,
    pub lfCharSet: u8,
    pub lfOutPrecision: u8,
    pub lfClipPrecision: u8,
    pub lfQuality: u8,
    pub lfPitchAndFamily: u8,
    pub lfFaceName: [u16; 32],
}
#[repr(C)]
#[derive(Default)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}
#[repr(C)]
struct MENUBARINFO {
    cbSize: u32,
    rcBar: RECT,
    hMenu: HANDLE,
    hwndMenu: HWND,
    flags: u32,
}
/// What Windows sends to draw the menu bar (WM_UAHDRAWMENU, WM_UAHDRAWMENUITEM).
#[repr(C)]
pub struct UahMenu {
    pub hmenu: HANDLE,
    pub hdc: HDC,
    pub flags: u32,
}
#[repr(C)]
pub struct UahItem {
    pub CtlType: u32,
    pub CtlID: u32,
    pub itemID: u32,
    pub itemAction: u32,
    pub itemState: u32,
    pub hwndItem: HWND,
    pub hDC: HDC,
    pub rcItem: RECT,
    pub itemData: usize,
    pub menu: UahMenu,
    pub position: i32,
}
#[repr(C)]
pub struct CHOOSEFONTW {
    pub lStructSize: u32,
    pub hwndOwner: HWND,
    pub hDC: HDC,
    pub lpLogFont: *mut LOGFONTW,
    pub iPointSize: i32,
    pub Flags: u32,
    pub rgbColors: u32,
    pub lCustData: LPARAM,
    pub lpfnHook: usize,
    pub lpTemplateName: PCWSTR,
    pub hInstance: HANDLE,
    pub lpszStyle: *mut u16,
    pub nFontType: u16,
    pub missing: u16,
    pub nSizeMin: i32,
    pub nSizeMax: i32,
}
#[repr(C)]
pub struct PRINTDLGW {
    pub lStructSize: u32,
    pub hwndOwner: HWND,
    pub hDevMode: HANDLE,
    pub hDevNames: HANDLE,
    pub hDC: HDC,
    pub Flags: u32,
    pub nFromPage: u16,
    pub nToPage: u16,
    pub nMinPage: u16,
    pub nMaxPage: u16,
    pub nCopies: u16,
    pub hInstance: HANDLE,
    pub lCustData: LPARAM,
    pub lpfnPrintHook: usize,
    pub lpfnSetupHook: usize,
    pub lpPrintTemplateName: PCWSTR,
    pub lpSetupTemplateName: PCWSTR,
    pub hPrintTemplate: HANDLE,
    pub hSetupTemplate: HANDLE,
}
#[repr(C)]
pub struct PAGESETUPDLGW {
    pub lStructSize: u32,
    pub hwndOwner: HWND,
    pub hDevMode: HANDLE,
    pub hDevNames: HANDLE,
    pub Flags: u32,
    pub ptPaperSize: POINT,
    pub rtMinMargin: RECT,
    pub rtMargin: RECT,
    pub hInstance: HANDLE,
    pub lCustData: LPARAM,
    pub lpfnPageSetupHook: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> usize>,
    pub lpfnPagePaintHook: usize,
    pub lpPageSetupTemplateName: PCWSTR,
    pub hPageSetupTemplate: HANDLE,
}
#[repr(C)]
pub struct DOCINFOW {
    pub cbSize: i32,
    pub lpszDocName: PCWSTR,
    pub lpszOutput: PCWSTR,
    pub lpszDatatype: PCWSTR,
    pub fwType: u32,
}

pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_COPYDATA: u32 = 0x004A;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_NCPAINT: u32 = 0x0085;
pub const WM_NCACTIVATE: u32 = 0x0086;
pub const WM_UAHDRAWMENU: u32 = 0x0091;
pub const WM_UAHDRAWMENUITEM: u32 = 0x0092;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_INITDIALOG: u32 = 0x0110;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_INITMENUPOPUP: u32 = 0x0117;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORBTN: u32 = 0x0135;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_DROPFILES: u32 = 0x0233;
pub const WM_PASTE: u32 = 0x0302;
pub const WM_UNDO: u32 = 0x0304;
pub const EM_GETSEL: u32 = 0x00B0;
pub const EM_SETSEL: u32 = 0x00B1;
pub const EM_LINESCROLL: u32 = 0x00B6;
pub const EM_SCROLLCARET: u32 = 0x00B7;
pub const EM_GETHANDLE: u32 = 0x00BD;
pub const EM_REPLACESEL: u32 = 0x00C2;
pub const EM_SETLIMITTEXT: u32 = 0x00C5;
pub const EM_CANUNDO: u32 = 0x00C6;
pub const EM_UNDO: u32 = 0x00C7;
pub const EM_GETFIRSTVISIBLELINE: u32 = 0x00CE;
pub const EM_LINEFROMCHAR: u32 = 0x00C9;
pub const EM_SETEXTENDEDSTYLE: u32 = 0x150A;
pub const EM_GETEXTENDEDSTYLE: u32 = 0x150B;
pub const EM_SETENDOFLINE: u32 = 0x150C;

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(ex: u32, cls: PCWSTR, title: PCWSTR, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HANDLE, inst: HANDLE, param: *mut c_void) -> HWND;
    pub fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn CallWindowProcW(f: isize, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn GetMessageW(m: *mut MSG, h: HWND, a: u32, b: u32) -> BOOL;
    pub fn PeekMessageW(m: *mut MSG, h: HWND, a: u32, b: u32, remove: u32) -> BOOL;
    pub fn TranslateMessage(m: *const MSG) -> BOOL;
    pub fn DispatchMessageW(m: *const MSG) -> LRESULT;
    pub fn IsDialogMessageW(h: HWND, m: *const MSG) -> BOOL;
    pub fn PostQuitMessage(code: i32);
    pub fn SendMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn SendMessageTimeoutW(h: HWND, m: u32, w: WPARAM, l: LPARAM, flags: u32, ms: u32, r: *mut usize) -> LRESULT;
    pub fn RegisterWindowMessageW(s: PCWSTR) -> u32;
    pub fn CreateAcceleratorTableW(a: *const ACCEL, n: i32) -> HANDLE;
    pub fn TranslateAcceleratorW(h: HWND, a: HANDLE, m: *const MSG) -> i32;
    pub fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> BOOL;
    pub fn InvalidateRect(h: HWND, r: *const RECT, erase: BOOL) -> BOOL;
    pub fn GetClientRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn GetWindowRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn MapWindowPoints(from: HWND, to: HWND, p: *mut c_void, n: u32) -> i32;
    pub fn AdjustWindowRectExForDpi(r: *mut RECT, style: u32, menu: BOOL, ex: u32, dpi: u32) -> BOOL;
    pub fn MoveWindow(h: HWND, x: i32, y: i32, w: i32, cy: i32, repaint: BOOL) -> BOOL;
    pub fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, w: i32, cy: i32, flags: u32) -> BOOL;
    pub fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
    pub fn GetWindowPlacement(h: HWND, p: *mut WINDOWPLACEMENT) -> BOOL;
    pub fn SetWindowPlacement(h: HWND, p: *const WINDOWPLACEMENT) -> BOOL;
    pub fn MonitorFromRect(r: *const RECT, flags: u32) -> HANDLE;
    pub fn GetWindowLongPtrW(h: HWND, i: i32) -> isize;
    pub fn SetWindowLongPtrW(h: HWND, i: i32, v: isize) -> isize;
    pub fn SetWindowTextW(h: HWND, s: PCWSTR) -> BOOL;
    pub fn GetWindowTextW(h: HWND, s: *mut u16, n: i32) -> i32;
    pub fn GetWindowTextLengthW(h: HWND) -> i32;
    pub fn GetDpiForWindow(h: HWND) -> u32;
    pub fn GetDpiForSystem() -> u32;
    pub fn LoadCursorW(inst: HANDLE, name: usize) -> HANDLE;
    pub fn SetCursor(c: HANDLE) -> HANDLE;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn GetFocus() -> HWND;
    pub fn SetFocus(h: HWND) -> HWND;
    pub fn EnableWindow(h: HWND, on: BOOL) -> BOOL;
    pub fn IsWindowEnabled(h: HWND) -> BOOL;
    pub fn IsWindow(h: HWND) -> BOOL;
    pub fn IsIconic(h: HWND) -> BOOL;
    pub fn IsChild(parent: HWND, h: HWND) -> BOOL;
    pub fn SetForegroundWindow(h: HWND) -> BOOL;
    pub fn FindWindowExW(parent: HWND, after: HWND, cls: PCWSTR, title: PCWSTR) -> HWND;
    pub fn GetDlgItem(h: HWND, id: i32) -> HWND;
    pub fn GetWindow(h: HWND, cmd: u32) -> HWND;
    pub fn GetDC(h: HWND) -> HDC;
    pub fn GetWindowDC(h: HWND) -> HDC;
    pub fn ReleaseDC(h: HWND, dc: HDC) -> i32;
    pub fn DrawTextW(dc: HDC, s: PCWSTR, n: i32, r: *mut RECT, fmt: u32) -> i32;
    pub fn MessageBeep(kind: u32) -> BOOL;
    pub fn CreateMenu() -> HANDLE;
    pub fn CreatePopupMenu() -> HANDLE;
    pub fn AppendMenuW(m: HANDLE, flags: u32, id: usize, s: PCWSTR) -> BOOL;
    pub fn SetMenu(h: HWND, m: HANDLE) -> BOOL;
    pub fn DrawMenuBar(h: HWND) -> BOOL;
    pub fn EnableMenuItem(m: HANDLE, id: u32, flags: u32) -> i32;
    pub fn CheckMenuItem(m: HANDLE, id: u32, flags: u32) -> u32;
    fn GetMenuBarInfo(h: HWND, object: i32, item: i32, i: *mut MENUBARINFO) -> BOOL;
    pub fn SetCapture(h: HWND) -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn GetTabbedTextExtentW(dc: HDC, s: PCWSTR, n: i32, tabs: i32, stops: *const i32) -> u32;
    pub fn TabbedTextOutW(dc: HDC, x: i32, y: i32, s: PCWSTR, n: i32, tabs: i32, stops: *const i32, origin: i32) -> i32;
    pub fn PrintWindow(h: HWND, dc: HDC, flags: u32) -> BOOL;
}
#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    pub fn CreateCompatibleDC(dc: HDC) -> HDC;
    pub fn CreateCompatibleBitmap(dc: HDC, w: i32, h: i32) -> HGDIOBJ;
    pub fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    pub fn BitBlt(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> BOOL;
    pub fn DeleteObject(o: HGDIOBJ) -> BOOL;
    pub fn DeleteDC(dc: HDC) -> BOOL;
    pub fn CreateFontIndirectW(f: *const LOGFONTW) -> HGDIOBJ;
    pub fn CreateSolidBrush(c: u32) -> HGDIOBJ;
    pub fn SetTextColor(dc: HDC, c: u32) -> u32;
    pub fn SetBkColor(dc: HDC, c: u32) -> u32;
    pub fn SetBkMode(dc: HDC, m: i32) -> i32;
    pub fn GetDeviceCaps(dc: HDC, i: i32) -> i32;
    pub fn GetTextExtentPoint32W(dc: HDC, s: PCWSTR, n: i32, size: *mut SIZE) -> BOOL;
    pub fn TextOutW(dc: HDC, x: i32, y: i32, s: PCWSTR, n: i32) -> BOOL;
    pub fn CreateDCW(driver: PCWSTR, device: PCWSTR, port: PCWSTR, mode: *const c_void) -> HDC;
    pub fn StartDocW(dc: HDC, d: *const DOCINFOW) -> i32;
    pub fn EndDoc(dc: HDC) -> i32;
    pub fn AbortDoc(dc: HDC) -> i32;
    pub fn StartPage(dc: HDC) -> i32;
    pub fn EndPage(dc: HDC) -> i32;
    pub fn GetDIBits(dc: HDC, b: HGDIOBJ, start: u32, lines: u32, bits: *mut c_void, bi: *mut u8, usage: u32) -> i32;
}
#[link(name = "uxtheme", kind = "raw-dylib")]
extern "system" {
    fn SetWindowTheme(h: HWND, app: PCWSTR, ids: PCWSTR) -> HRESULT;
}
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn GetModuleHandleW(name: PCWSTR) -> HANDLE;
    fn LoadLibraryW(name: PCWSTR) -> HANDLE;
    fn GetProcAddress(m: HANDLE, name: *const u8) -> *const c_void;
    fn LocalLock(h: HANDLE) -> *mut c_void;
    fn LocalUnlock(h: HANDLE) -> BOOL;
    fn LocalSize(h: HANDLE) -> usize;
    pub fn GlobalFree(h: HANDLE) -> HANDLE;
    fn GetTimeFormatEx(locale: PCWSTR, flags: u32, t: *const c_void, f: PCWSTR, out: *mut u16, n: i32) -> i32;
    fn GetDateFormatEx(locale: PCWSTR, flags: u32, t: *const c_void, f: PCWSTR, out: *mut u16, n: i32, cal: PCWSTR) -> i32;
    fn GetLocaleInfoEx(locale: PCWSTR, what: u32, out: *mut u16, n: i32) -> i32;
    fn ReplaceFileW(to: PCWSTR, from: PCWSTR, backup: PCWSTR, flags: u32, a: *mut c_void, b: *mut c_void) -> BOOL;
}
#[link(name = "comdlg32", kind = "raw-dylib")]
extern "system" {
    pub fn ChooseFontW(c: *mut CHOOSEFONTW) -> BOOL;
    pub fn PrintDlgW(p: *mut PRINTDLGW) -> BOOL;
    pub fn PageSetupDlgW(p: *mut PAGESETUPDLGW) -> BOOL;
    pub fn CommDlgExtendedError() -> u32;
}
#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    fn DragQueryFileW(d: HANDLE, i: u32, s: *mut u16, n: u32) -> u32;
    fn DragFinish(d: HANDLE);
    fn ShellExecuteW(h: HWND, verb: PCWSTR, file: PCWSTR, args: PCWSTR, dir: PCWSTR, show: i32) -> isize;
    fn SHCreateItemFromParsingName(path: PCWSTR, bc: *mut c_void, iid: *const Guid, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    fn CoInitializeEx(r: *mut c_void, flags: u32) -> HRESULT;
    fn CoCreateInstance(clsid: *const Guid, outer: *mut c_void, ctx: u32, iid: *const Guid, out: *mut *mut c_void) -> HRESULT;
    fn CoTaskMemFree(p: *mut c_void);
}

pub fn send(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { SendMessageW(h, m, w, l) }
}
pub fn key_down(vk: i32) -> bool {
    unsafe { GetKeyState(vk) < 0 }
}
pub fn client_rect(h: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe { GetClientRect(h, &mut r) };
    r
}
pub fn window_text(h: HWND) -> Vec<u16> {
    unsafe {
        let mut b = vec![0u16; GetWindowTextLengthW(h).max(0) as usize + 1];
        let n = GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32);
        b.truncate(n.max(0) as usize);
        b
    }
}
pub fn set_text(h: HWND, s: &str) {
    unsafe { SetWindowTextW(h, wz(s).as_ptr()) };
}

// ---- dark mode ---------------------------------------------------------------------------------

/// Menus, scroll bars and buttons may be dark (uxtheme.dll, by number: 135 SetPreferredAppMode, 136
/// FlushMenuThemes, on Windows 10 1903 and later). Without them they stay light.
pub fn allow_dark(dark: bool) {
    unsafe {
        let m = LoadLibraryW(wz("uxtheme.dll").as_ptr());
        let (mode, flush) = (GetProcAddress(m, 135 as *const u8), GetProcAddress(m, 136 as *const u8));
        if !mode.is_null() && !flush.is_null() {
            let mode: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(mode);
            let flush: unsafe extern "system" fn() = std::mem::transmute(flush);
            // ForceDark, ForceLight
            mode(if dark { 2 } else { 3 });
            flush();
        }
    }
}
pub fn dark_control(h: HWND, dark: bool, name: &str) {
    let n = wz(if dark { name } else { "Explorer" });
    unsafe { SetWindowTheme(h, n.as_ptr(), null()) };
}
/// The menu bar in the window's coordinates.
pub fn menu_bar(h: HWND) -> Option<RECT> {
    unsafe {
        let mut i: MENUBARINFO = std::mem::zeroed();
        i.cbSize = std::mem::size_of::<MENUBARINFO>() as u32;
        // OBJID_MENU
        if GetMenuBarInfo(h, -3, 0, &mut i) == 0 {
            return None;
        }
        let mut w = RECT::default();
        GetWindowRect(h, &mut w);
        let r = i.rcBar;
        Some(RECT::new(r.left - w.left, r.top - w.top, r.right - w.left, r.bottom - w.top))
    }
}
/// The current controls (the manifest asks for version 6 of this DLL), before the first one is made.
pub fn load_controls() {
    unsafe { LoadLibraryW(wz("comctl32.dll").as_ptr()) };
}

// ---- the text control --------------------------------------------------------------------------

/// Look at the text of an edit control, where it keeps it.
pub fn with_text<R>(edit: HWND, f: impl FnOnce(&[u16]) -> R) -> R {
    unsafe {
        let n = GetWindowTextLengthW(edit).max(0) as usize;
        let h = SendMessageW(edit, EM_GETHANDLE, 0, 0);
        let p = if h != 0 { LocalLock(h) as *const u16 } else { null() };
        if !p.is_null() {
            if LocalSize(h) / 2 >= n {
                let r = f(std::slice::from_raw_parts(p, n));
                LocalUnlock(h);
                return r;
            }
            LocalUnlock(h);
        }
        f(&window_text(edit))
    }
}
pub fn selection(edit: HWND) -> (usize, usize) {
    let (mut a, mut b) = (0u32, 0u32);
    send(edit, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize);
    (a as usize, b as usize)
}
pub fn select(edit: HWND, a: usize, b: usize) {
    send(edit, EM_SETSEL, a, b as isize);
    send(edit, EM_SCROLLCARET, 0, 0);
}
pub fn replace_selection(edit: HWND, with: &[u16]) {
    let z: Vec<u16> = with.iter().copied().chain([0]).collect();
    send(edit, EM_REPLACESEL, 1, z.as_ptr() as isize);
}

// ---- date and time -----------------------------------------------------------------------------

/// Now, as the user's Windows writes it: (time, short date, long date).
pub fn now() -> (String, String, String) {
    let mut b = [0u16; 128];
    let mut text = |f: &dyn Fn(*mut u16) -> i32| {
        let n = f(b.as_mut_ptr());
        String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
    };
    unsafe {
        // TIME_NOSECONDS, DATE_SHORTDATE, DATE_LONGDATE
        let time = text(&|p| GetTimeFormatEx(null(), 2, null(), null(), p, 128));
        let short = text(&|p| GetDateFormatEx(null(), 1, null(), null(), p, 128, null()));
        let long = text(&|p| GetDateFormatEx(null(), 2, null(), null(), p, 128, null()));
        (time, short, long)
    }
}
pub fn uses_inches() -> bool {
    let mut b = [0u16; 4];
    // LOCALE_IMEASURE: 1 = U.S.
    unsafe { GetLocaleInfoEx(null(), 0x0D, b.as_mut_ptr(), 4) };
    b[0] == b'1' as u16
}

// ---- files -------------------------------------------------------------------------------------

pub fn path_wz(p: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    p.as_os_str().encode_wide().chain([0]).collect()
}
fn from_wide(s: &[u16]) -> PathBuf {
    use std::os::windows::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_wide(s))
}
/// Put a finished file in the place of another, which keeps its permissions and attributes.
pub fn swap_file(from: &Path, to: &Path) -> bool {
    // without REPLACEFILE_IGNORE_*: when it can't keep them it fails, and the file is written in place
    unsafe { ReplaceFileW(path_wz(to).as_ptr(), path_wz(from).as_ptr(), null(), 0, null_mut(), null_mut()) != 0 }
}
pub fn dropped_files(wp: usize) -> Vec<PathBuf> {
    unsafe {
        let d = wp as HANDLE;
        let n = DragQueryFileW(d, u32::MAX, null_mut(), 0);
        let v = (0..n)
            .map(|i| {
                let mut s = vec![0u16; DragQueryFileW(d, i, null_mut(), 0) as usize + 1];
                let n = DragQueryFileW(d, i, s.as_mut_ptr(), s.len() as u32);
                from_wide(&s[..n as usize])
            })
            .collect();
        DragFinish(d);
        v
    }
}
pub fn open_url(h: HWND, url: &str) {
    unsafe { ShellExecuteW(h, null(), wz(url).as_ptr(), null(), null(), 1) };
}

#[repr(C)]
pub struct Guid(u32, u16, u16, [u8; 8]);
const CLSID_OPEN: Guid = Guid(0xDC1C5A9C, 0xE88A, 0x4DDE, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]);
const IID_OPEN: Guid = Guid(0xD57C7288, 0xD4AD, 0x4768, [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60]);
const CLSID_SAVE: Guid = Guid(0xC0B4E2F3, 0xBA21, 0x4773, [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B]);
const IID_SAVE: Guid = Guid(0x84BCCD23, 0x5FDE, 0x4CDB, [0xAE, 0xA4, 0xAF, 0x64, 0xB8, 0x3D, 0x78, 0xAB]);
const IID_CUSTOMIZE: Guid = Guid(0xE6FDD21A, 0x163F, 0x4975, [0x9C, 0x8C, 0xA6, 0x9F, 0x1B, 0xA3, 0x70, 0x34]);
const IID_SHELL_ITEM: Guid = Guid(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);

/// An owned COM interface; methods are called by their place in the vtable.
struct Com(*mut c_void);
impl Com {
    unsafe fn f<T: Copy>(&self, i: usize) -> T {
        let vtable = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*vtable.add(i))
    }
    fn from(f: impl FnOnce(*mut *mut c_void) -> HRESULT) -> Result<Com, HRESULT> {
        let mut p = null_mut();
        match f(&mut p) {
            hr if hr < 0 => Err(hr),
            _ if p.is_null() => Err(-1),
            _ => Ok(Com(p)),
        }
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { self.f::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
    }
}

/// Windows' Open or Save As dialog with the list of encodings: the file and what is chosen in the list.
pub fn file_dialog(owner: HWND, save: bool, folder: Option<&Path>, name: &str, list: &[&str], chosen: usize) -> Result<Option<(PathBuf, usize)>, String> {
    type U = unsafe extern "system" fn(*mut c_void, u32) -> HRESULT;
    type P = unsafe extern "system" fn(*mut c_void, *const c_void) -> HRESULT;
    let fail = |hr: HRESULT| tf!("Windows couldn't open its file window (0x{0}).", format!("{:08X}", hr as u32));
    unsafe {
        // COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE; it stays for the life of the process
        CoInitializeEx(null_mut(), 2 | 4);
        let (clsid, iid) = if save { (CLSID_SAVE, IID_SAVE) } else { (CLSID_OPEN, IID_OPEN) };
        let d = Com::from(|p| CoCreateInstance(&clsid, null_mut(), 1, &iid, p)).map_err(fail)?;
        let p = d.0;
        let texts = [[tr!("Text Documents (*.txt)"), "*.txt"], [tr!("All Files (*.*)"), "*.*"]].map(|t| t.map(wz));
        let specs = [[texts[0][0].as_ptr(), texts[0][1].as_ptr()], [texts[1][0].as_ptr(), texts[1][1].as_ptr()]];
        d.f::<unsafe extern "system" fn(*mut c_void, u32, *const [PCWSTR; 2]) -> HRESULT>(4)(p, 2, specs.as_ptr());
        // a file with another ending is shown, and saved again, among all files
        let text = name.is_empty() || name.to_ascii_lowercase().ends_with(".txt") || !name.contains('.');
        d.f::<U>(5)(p, if text { 1 } else { 2 });
        // FORCEFILESYSTEM | PATHMUSTEXIST, OVERWRITEPROMPT or FILEMUSTEXIST
        d.f::<U>(9)(p, 0x40 | 0x800 | if save { 0x2 } else { 0x1000 });
        if let Some(f) = folder {
            if let Ok(item) = Com::from(|o| SHCreateItemFromParsingName(path_wz(f).as_ptr(), null_mut(), &IID_SHELL_ITEM, o)) {
                d.f::<P>(12)(p, item.0);
            }
        }
        if save {
            d.f::<P>(15)(p, wz(if name.is_empty() { tr!("Untitled") } else { name }).as_ptr() as *const c_void);
            if text {
                d.f::<P>(22)(p, wz("txt").as_ptr() as *const c_void);
            }
        }
        const GROUP: u32 = 1;
        const COMBO: u32 = 2;
        let custom = Com::from(|o| d.f::<unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> HRESULT>(0)(p, &IID_CUSTOMIZE, o)).ok();
        if let Some(c) = &custom {
            c.f::<unsafe extern "system" fn(*mut c_void, u32, PCWSTR) -> HRESULT>(26)(c.0, GROUP, wz(tr!("Encoding:")).as_ptr());
            c.f::<U>(6)(c.0, COMBO);
            for (i, s) in list.iter().enumerate() {
                c.f::<unsafe extern "system" fn(*mut c_void, u32, u32, PCWSTR) -> HRESULT>(19)(c.0, COMBO, i as u32, wz(s).as_ptr());
            }
            c.f::<unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT>(25)(c.0, COMBO, chosen as u32);
            c.f::<unsafe extern "system" fn(*mut c_void) -> HRESULT>(27)(c.0);
            c.f::<U>(28)(c.0, GROUP);
        }
        let hr = d.f::<unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT>(3)(p, owner);
        if hr as u32 == 0x8007_04C7 {
            return Ok(None); // cancelled
        }
        if hr < 0 {
            return Err(fail(hr));
        }
        let item = Com::from(|o| d.f::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT>(20)(p, o)).map_err(fail)?;
        let mut s: *mut u16 = null_mut();
        // SIGDN_FILESYSPATH
        let hr = item.f::<unsafe extern "system" fn(*mut c_void, u32, *mut *mut u16) -> HRESULT>(5)(item.0, 0x8005_8000, &mut s);
        if hr < 0 || s.is_null() {
            return Err(tr!("That place isn't a folder on a disk.").into());
        }
        let n = (0..).take_while(|&i| *s.add(i) != 0).count();
        let path = from_wide(std::slice::from_raw_parts(s, n));
        CoTaskMemFree(s as *mut c_void);
        let mut item = chosen as u32;
        if let Some(c) = &custom {
            c.f::<unsafe extern "system" fn(*mut c_void, u32, *mut u32) -> HRESULT>(24)(c.0, COMBO, &mut item);
        }
        Ok(Some((path, (item as usize).min(list.len() - 1))))
    }
}
