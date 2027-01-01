//! Hand written Win32 bindings. Only what Rusty Explorer needs, no external crates.
#![allow(non_snake_case, non_camel_case_types, non_upper_case_globals, dead_code, clippy::all)]

use core::ffi::c_void;

pub type HANDLE = isize;
pub type HWND = isize;
pub type HDC = isize;
pub type HINSTANCE = isize;
pub type HMODULE = isize;
pub type HICON = isize;
pub type HCURSOR = isize;
pub type HBRUSH = isize;
pub type HMENU = isize;
pub type HFONT = isize;
pub type HBITMAP = isize;
pub type HGDIOBJ = isize;
pub type HMONITOR = isize;
pub type HKEY = isize;
pub type HHOOK = isize;
pub type HIMAGELIST = isize;
pub type HGLOBAL = isize;
pub type HRGN = isize;
pub type HDROP = isize;
pub type BOOL = i32;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type HRESULT = i32;
pub type COLORREF = u32;

pub type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
pub type HOOKPROC = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;
pub type WNDENUMPROC = unsafe extern "system" fn(HWND, LPARAM) -> BOOL;
pub type MONITORENUMPROC = unsafe extern "system" fn(HMONITOR, HDC, *mut RECT, LPARAM) -> BOOL;
pub type SENDASYNCPROC = unsafe extern "system" fn(HWND, u32, usize, LRESULT);
pub type SUBCLASSPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM, usize, usize) -> LRESULT;
pub type COPYPROGRESSROUTINE =
    unsafe extern "system" fn(i64, i64, i64, i64, u32, u32, HANDLE, HANDLE, *mut c_void) -> u32;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}
#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: u32,
    pub style: u32,
    pub lpfnWndProc: Option<WNDPROC>,
    pub cbClsExtra: i32,
    pub cbWndExtra: i32,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: HICON,
}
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
pub struct PAINTSTRUCT {
    pub hdc: HDC,
    pub fErase: BOOL,
    pub rcPaint: RECT,
    pub fRestore: BOOL,
    pub fIncUpdate: BOOL,
    pub rgbReserved: [u8; 32],
}
#[repr(C)]
pub struct CREATESTRUCTW {
    pub lpCreateParams: *mut c_void,
    pub hInstance: HINSTANCE,
    pub hMenu: HMENU,
    pub hwndParent: HWND,
    pub cy: i32,
    pub cx: i32,
    pub y: i32,
    pub x: i32,
    pub style: i32,
    pub lpszName: *const u16,
    pub lpszClass: *const u16,
    pub dwExStyle: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FILETIME {
    pub lo: u32,
    pub hi: u32,
}
impl FILETIME {
    pub fn to_u64(self) -> u64 {
        ((self.hi as u64) << 32) | self.lo as u64
    }
    pub fn from_u64(v: u64) -> Self {
        FILETIME { lo: v as u32, hi: (v >> 32) as u32 }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SYSTEMTIME {
    pub wYear: u16,
    pub wMonth: u16,
    pub wDayOfWeek: u16,
    pub wDay: u16,
    pub wHour: u16,
    pub wMinute: u16,
    pub wSecond: u16,
    pub wMilliseconds: u16,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WIN32_FIND_DATAW {
    pub dwFileAttributes: u32,
    pub ftCreationTime: FILETIME,
    pub ftLastAccessTime: FILETIME,
    pub ftLastWriteTime: FILETIME,
    pub nFileSizeHigh: u32,
    pub nFileSizeLow: u32,
    pub dwReserved0: u32,
    pub dwReserved1: u32,
    pub cFileName: [u16; 260],
    pub cAlternateFileName: [u16; 14],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WIN32_FILE_ATTRIBUTE_DATA {
    pub dwFileAttributes: u32,
    pub ftCreationTime: FILETIME,
    pub ftLastAccessTime: FILETIME,
    pub ftLastWriteTime: FILETIME,
    pub nFileSizeHigh: u32,
    pub nFileSizeLow: u32,
}
#[repr(C)]
pub struct SHFILEINFOW {
    pub hIcon: HICON,
    pub iIcon: i32,
    pub dwAttributes: u32,
    pub szDisplayName: [u16; 260],
    pub szTypeName: [u16; 80],
}
#[repr(C)]
pub struct SHELLEXECUTEINFOW {
    pub cbSize: u32,
    pub fMask: u32,
    pub hwnd: HWND,
    pub lpVerb: *const u16,
    pub lpFile: *const u16,
    pub lpParameters: *const u16,
    pub lpDirectory: *const u16,
    pub nShow: i32,
    pub hInstApp: HINSTANCE,
    pub lpIDList: *mut c_void,
    pub lpClass: *const u16,
    pub hkeyClass: HKEY,
    pub dwHotKey: u32,
    pub hIconOrMonitor: HANDLE,
    pub hProcess: HANDLE,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
}
#[repr(C)]
pub struct TRACKMOUSEEVENT {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub hwndTrack: HWND,
    pub dwHoverTime: u32,
}
#[repr(C)]
pub struct KBDLLHOOKSTRUCT {
    pub vkCode: u32,
    pub scanCode: u32,
    pub flags: u32,
    pub time: u32,
    pub dwExtraInfo: usize,
}
#[repr(C)]
pub struct COPYDATASTRUCT {
    pub dwData: usize,
    pub cbData: u32,
    pub lpData: *mut c_void,
}
#[repr(C)]
pub struct NETRESOURCEW {
    pub dwScope: u32,
    pub dwType: u32,
    pub dwDisplayType: u32,
    pub dwUsage: u32,
    pub lpLocalName: *mut u16,
    pub lpRemoteName: *mut u16,
    pub lpComment: *mut u16,
    pub lpProvider: *mut u16,
}
#[repr(C)]
#[derive(Default)]
pub struct SYSTEM_POWER_STATUS {
    pub ACLineStatus: u8,
    pub BatteryFlag: u8,
    pub BatteryLifePercent: u8,
    pub SystemStatusFlag: u8,
    pub BatteryLifeTime: u32,
    pub BatteryFullLifeTime: u32,
}
#[repr(C)]
pub struct OVERLAPPED {
    pub Internal: usize,
    pub InternalHigh: usize,
    pub Offset: u32,
    pub OffsetHigh: u32,
    pub hEvent: HANDLE,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}
pub const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID {
    GUID { data1: d1, data2: d2, data3: d3, data4: d4 }
}
#[repr(C)]
pub struct CMINVOKECOMMANDINFOEX {
    pub cbSize: u32,
    pub fMask: u32,
    pub hwnd: HWND,
    pub lpVerb: *const u8,
    pub lpParameters: *const u8,
    pub lpDirectory: *const u8,
    pub nShow: i32,
    pub dwHotKey: u32,
    pub hIcon: HANDLE,
    pub lpTitle: *const u8,
    pub lpVerbW: *const u16,
    pub lpParametersW: *const u16,
    pub lpDirectoryW: *const u16,
    pub lpTitleW: *const u16,
    pub ptInvoke: POINT,
}
#[repr(C)]
pub struct STRRET {
    pub uType: u32,
    pub data: [u64; 33],
}
#[repr(C)]
pub struct DROPFILES {
    pub pFiles: u32,
    pub pt: POINT,
    pub fNC: BOOL,
    pub fWide: BOOL,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct LUID {
    pub LowPart: u32,
    pub HighPart: i32,
}
#[repr(C)]
pub struct TOKEN_PRIVILEGES {
    pub PrivilegeCount: u32,
    pub Luid: LUID,
    pub Attributes: u32,
}
#[repr(C)]
pub struct MINMAXINFO {
    pub ptReserved: POINT,
    pub ptMaxSize: POINT,
    pub ptMaxPosition: POINT,
    pub ptMinTrackSize: POINT,
    pub ptMaxTrackSize: POINT,
}
#[repr(C)]
pub struct WINDOWPOS {
    pub hwnd: HWND,
    pub hwndInsertAfter: HWND,
    pub x: i32,
    pub y: i32,
    pub cx: i32,
    pub cy: i32,
    pub flags: u32,
}
#[repr(C)]
pub struct SHARE_INFO_1 {
    pub shi1_netname: *mut u16,
    pub shi1_type: u32,
    pub shi1_remark: *mut u16,
}
#[repr(C)]
pub struct STORAGE_PROPERTY_QUERY {
    pub PropertyId: u32,
    pub QueryType: u32,
    pub AdditionalParameters: [u8; 4],
}
#[repr(C)]
#[derive(Default)]
pub struct DEVICE_SEEK_PENALTY_DESCRIPTOR {
    pub Version: u32,
    pub Size: u32,
    pub IncursSeekPenalty: u8,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct BITMAPINFOHEADER {
    pub biSize: u32,
    pub biWidth: i32,
    pub biHeight: i32,
    pub biPlanes: u16,
    pub biBitCount: u16,
    pub biCompression: u32,
    pub biSizeImage: u32,
    pub biXPelsPerMeter: i32,
    pub biYPelsPerMeter: i32,
    pub biClrUsed: u32,
    pub biClrImportant: u32,
}
#[repr(C)]
pub struct BITMAPINFO {
    pub bmiHeader: BITMAPINFOHEADER,
    pub bmiColors: [u32; 1],
}
#[repr(C)]
pub struct DATA_BLOB {
    pub cbData: u32,
    pub pbData: *mut u8,
}
#[repr(C)]
pub struct SHELLHOOKINFO {
    pub hwnd: HWND,
    pub rc: RECT,
}
#[repr(C)]
pub struct MINIMIZEDMETRICS {
    pub cbSize: u32,
    pub iWidth: i32,
    pub iHorzGap: i32,
    pub iVertGap: i32,
    pub iArrange: i32,
}
#[repr(C)]
pub struct OPENASINFO {
    pub pcszFile: *const u16,
    pub pcszClass: *const u16,
    pub oaifInFlags: u32,
}
#[repr(C)]
pub struct SID_AND_ATTRIBUTES {
    pub Sid: *mut c_void,
    pub Attributes: u32,
}
#[repr(C)]
pub struct BLENDFUNCTION {
    pub BlendOp: u8,
    pub BlendFlags: u8,
    pub SourceConstantAlpha: u8,
    pub AlphaFormat: u8,
}

// ---------------------------------------------------------------- messages
pub const WM_NULL: u32 = 0x0000;
pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_ENABLE: u32 = 0x000A;
pub const WM_SETREDRAW: u32 = 0x000B;
pub const WM_SETTEXT: u32 = 0x000C;
pub const WM_GETTEXT: u32 = 0x000D;
pub const WM_GETTEXTLENGTH: u32 = 0x000E;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_QUERYENDSESSION: u32 = 0x0011;
pub const WM_QUIT: u32 = 0x0012;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_ACTIVATEAPP: u32 = 0x001C;
pub const WM_TIMECHANGE: u32 = 0x001E;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_MOUSEACTIVATE: u32 = 0x0021;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_NEXTDLGCTL: u32 = 0x0028;
pub const WM_DRAWITEM: u32 = 0x002B;
pub const WM_MEASUREITEM: u32 = 0x002C;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_WINDOWPOSCHANGING: u32 = 0x0046;
pub const WM_WINDOWPOSCHANGED: u32 = 0x0047;
pub const WM_COPYDATA: u32 = 0x004A;
pub const WM_CONTEXTMENU: u32 = 0x007B;
pub const WM_DISPLAYCHANGE: u32 = 0x007E;
pub const WM_GETICON: u32 = 0x007F;
pub const WM_NCCREATE: u32 = 0x0081;
pub const WM_NCDESTROY: u32 = 0x0082;
pub const WM_NCHITTEST: u32 = 0x0084;
pub const WM_NCACTIVATE: u32 = 0x0086;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_SYSKEYUP: u32 = 0x0105;
pub const WM_SYSCHAR: u32 = 0x0106;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_INITMENUPOPUP: u32 = 0x0117;
pub const WM_MENUCHAR: u32 = 0x0120;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORLISTBOX: u32 = 0x0134;
pub const WM_CTLCOLORBTN: u32 = 0x0135;
pub const WM_CTLCOLORDLG: u32 = 0x0136;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_RBUTTONDBLCLK: u32 = 0x0206;
pub const WM_MBUTTONDOWN: u32 = 0x0207;
pub const WM_MBUTTONUP: u32 = 0x0208;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_XBUTTONUP: u32 = 0x020C;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_POWERBROADCAST: u32 = 0x0218;
pub const WM_DEVICECHANGE: u32 = 0x0219;
pub const WM_EXITSIZEMOVE: u32 = 0x0232;
pub const WM_DROPFILES: u32 = 0x0233;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_HOTKEY: u32 = 0x0312;
pub const WM_APPCOMMAND: u32 = 0x0319;
pub const WM_THEMECHANGED: u32 = 0x031A;
pub const WM_USER: u32 = 0x0400;
pub const WM_APP: u32 = 0x8000;

pub const WA_INACTIVE: u16 = 0;
pub const MA_NOACTIVATE: isize = 3;

// ---------------------------------------------------------------- styles
pub const WS_OVERLAPPED: u32 = 0;
pub const WS_POPUP: u32 = 0x8000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_MINIMIZE: u32 = 0x2000_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_DISABLED: u32 = 0x0800_0000;
pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_MAXIMIZE: u32 = 0x0100_0000;
pub const WS_CAPTION: u32 = 0x00C0_0000;
pub const WS_BORDER: u32 = 0x0080_0000;
pub const WS_VSCROLL: u32 = 0x0020_0000;
pub const WS_HSCROLL: u32 = 0x0010_0000;
pub const WS_SYSMENU: u32 = 0x0008_0000;
pub const WS_THICKFRAME: u32 = 0x0004_0000;
pub const WS_GROUP: u32 = 0x0002_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

pub const WS_EX_DLGMODALFRAME: u32 = 0x1;
pub const WS_EX_TOPMOST: u32 = 0x8;
pub const WS_EX_ACCEPTFILES: u32 = 0x10;
pub const WS_EX_TRANSPARENT: u32 = 0x20;
pub const WS_EX_TOOLWINDOW: u32 = 0x80;
pub const WS_EX_WINDOWEDGE: u32 = 0x100;
pub const WS_EX_CLIENTEDGE: u32 = 0x200;
pub const WS_EX_CONTROLPARENT: u32 = 0x10000;
pub const WS_EX_APPWINDOW: u32 = 0x40000;
pub const WS_EX_LAYERED: u32 = 0x80000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

pub const CS_VREDRAW: u32 = 1;
pub const CS_HREDRAW: u32 = 2;
pub const CS_DBLCLKS: u32 = 8;
pub const CS_DROPSHADOW: u32 = 0x20000;

pub const ES_LEFT: u32 = 0;
pub const ES_MULTILINE: u32 = 4;
pub const ES_PASSWORD: u32 = 0x20;
pub const ES_AUTOHSCROLL: u32 = 0x80;
pub const ES_NUMBER: u32 = 0x2000;
pub const EM_SETSEL: u32 = 0x00B1;
pub const EM_LIMITTEXT: u32 = 0x00C5;
pub const EM_SETCUEBANNER: u32 = 0x1501;
pub const EN_SETFOCUS: u16 = 0x0100;
pub const EN_KILLFOCUS: u16 = 0x0200;
pub const EN_CHANGE: u16 = 0x0300;
pub const BS_PUSHBUTTON: u32 = 0;
pub const BS_DEFPUSHBUTTON: u32 = 1;
pub const BS_AUTOCHECKBOX: u32 = 3;
pub const BM_GETCHECK: u32 = 0x00F0;
pub const BM_SETCHECK: u32 = 0x00F1;
pub const BN_CLICKED: u16 = 0;
pub const CBS_DROPDOWNLIST: u32 = 3;
pub const CBS_DROPDOWN: u32 = 2;
pub const CBS_AUTOHSCROLL: u32 = 0x40;
pub const CB_ADDSTRING: u32 = 0x0143;
pub const CB_GETCURSEL: u32 = 0x0147;
pub const CB_SETCURSEL: u32 = 0x014E;
pub const SS_LEFT: u32 = 0;
pub const SS_CENTERIMAGE: u32 = 0x200;
pub const IDOK: usize = 1;
pub const IDCANCEL: usize = 2;

pub const SWP_NOSIZE: u32 = 0x1;
pub const SWP_NOMOVE: u32 = 0x2;
pub const SWP_NOZORDER: u32 = 0x4;
pub const SWP_NOREDRAW: u32 = 0x8;
pub const SWP_NOACTIVATE: u32 = 0x10;
pub const SWP_FRAMECHANGED: u32 = 0x20;
pub const SWP_SHOWWINDOW: u32 = 0x40;
pub const SWP_HIDEWINDOW: u32 = 0x80;
pub const SWP_NOOWNERZORDER: u32 = 0x200;
pub const SWP_NOSENDCHANGING: u32 = 0x400;
pub const HWND_TOP: HWND = 0;
pub const HWND_BOTTOM: HWND = 1;
pub const HWND_TOPMOST: HWND = -1;
pub const HWND_NOTOPMOST: HWND = -2;
pub const HWND_BROADCAST: HWND = 0xFFFF;
pub const HWND_MESSAGE: HWND = -3;

pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_SHOWMINIMIZED: i32 = 2;
pub const SW_MAXIMIZE: i32 = 3;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const SW_SHOW: i32 = 5;
pub const SW_MINIMIZE: i32 = 6;
pub const SW_SHOWMINNOACTIVE: i32 = 7;
pub const SW_SHOWNA: i32 = 8;
pub const SW_RESTORE: i32 = 9;

pub const GWL_STYLE: i32 = -16;
pub const GWL_EXSTYLE: i32 = -20;
pub const GWLP_USERDATA: i32 = -21;
pub const GW_OWNER: u32 = 4;
pub const GA_ROOT: u32 = 2;
pub const GA_ROOTOWNER: u32 = 3;
pub const GCLP_HICON: i32 = -14;
pub const GCLP_HICONSM: i32 = -34;

pub const IDC_ARROW: usize = 32512;
pub const IDC_IBEAM: usize = 32513;
pub const IDC_WAIT: usize = 32514;
pub const IDC_SIZEWE: usize = 32644;
pub const IDC_SIZENS: usize = 32645;
pub const IDC_HAND: usize = 32649;
pub const IDC_APPSTARTING: usize = 32650;
pub const IDI_APPLICATION: usize = 32512;

pub const TPM_LEFTALIGN: u32 = 0;
pub const TPM_RIGHTBUTTON: u32 = 2;
pub const TPM_BOTTOMALIGN: u32 = 0x20;
pub const TPM_NONOTIFY: u32 = 0x80;
pub const TPM_RETURNCMD: u32 = 0x100;
pub const MF_STRING: u32 = 0;
pub const MF_GRAYED: u32 = 1;
pub const MF_CHECKED: u32 = 8;
pub const MF_POPUP: u32 = 0x10;
pub const MF_BYPOSITION: u32 = 0x400;
pub const MF_SEPARATOR: u32 = 0x800;

pub const HSHELL_WINDOWCREATED: usize = 1;
pub const HSHELL_WINDOWDESTROYED: usize = 2;
pub const HSHELL_ACTIVATESHELLWINDOW: usize = 3;
pub const HSHELL_WINDOWACTIVATED: usize = 4;
pub const HSHELL_GETMINRECT: usize = 5;
pub const HSHELL_REDRAW: usize = 6;
pub const HSHELL_TASKMAN: usize = 7;
pub const HSHELL_LANGUAGE: usize = 8;
/// A key such as volume up that no program took: the shell has to act on it.
pub const HSHELL_APPCOMMAND: usize = 12;
pub const HSHELL_WINDOWREPLACED: usize = 13;
pub const HSHELL_MONITORCHANGED: usize = 16;
pub const HSHELL_RUDEAPPACTIVATED: usize = 0x8004;
pub const HSHELL_FLASH: usize = 0x8006;

pub const WH_KEYBOARD_LL: i32 = 13;
pub const LLKHF_INJECTED: u32 = 0x10;

pub const VK_BACK: u32 = 0x08;
pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_SHIFT: i32 = 0x10;
pub const VK_CONTROL: i32 = 0x11;
pub const VK_MENU: i32 = 0x12;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_SPACE: u32 = 0x20;
pub const VK_PRIOR: u32 = 0x21;
pub const VK_NEXT: u32 = 0x22;
pub const VK_END: u32 = 0x23;
pub const VK_HOME: u32 = 0x24;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_APPS: u32 = 0x5D;
pub const VK_F2: u32 = 0x71;
pub const VK_F3: u32 = 0x72;
pub const VK_F4: u32 = 0x73;
pub const VK_F5: u32 = 0x74;
pub const VK_F6: u32 = 0x75;
pub const VK_BROWSER_BACK: u32 = 0xA6;
pub const VK_BROWSER_FORWARD: u32 = 0xA7;

pub const MK_SHIFT: usize = 4;
pub const MK_CONTROL: usize = 8;
pub const TME_LEAVE: u32 = 2;

pub const DT_LEFT: u32 = 0;
pub const DT_CENTER: u32 = 1;
pub const DT_RIGHT: u32 = 2;
pub const DT_VCENTER: u32 = 4;
pub const DT_BOTTOM: u32 = 8;
pub const DT_WORDBREAK: u32 = 0x10;
pub const DT_SINGLELINE: u32 = 0x20;
pub const DT_NOCLIP: u32 = 0x100;
pub const DT_CALCRECT: u32 = 0x400;
pub const DT_NOPREFIX: u32 = 0x800;
pub const DT_EDITCONTROL: u32 = 0x2000;
pub const DT_PATH_ELLIPSIS: u32 = 0x4000;
pub const DT_END_ELLIPSIS: u32 = 0x8000;
pub const DT_WORD_ELLIPSIS: u32 = 0x40000;

pub const TRANSPARENT: i32 = 1;
pub const SRCCOPY: u32 = 0x00CC_0020;
pub const HALFTONE: i32 = 4;
pub const NULL_BRUSH: i32 = 5;
pub const NULL_PEN: i32 = 8;
pub const DC_BRUSH: i32 = 18;
pub const DC_PEN: i32 = 19;
pub const PS_SOLID: i32 = 0;
pub const DIB_RGB_COLORS: u32 = 0;
pub const DI_NORMAL: u32 = 3;
pub const AC_SRC_OVER: u8 = 0;
pub const AC_SRC_ALPHA: u8 = 1;

pub const SMTO_BLOCK: u32 = 1;
pub const SMTO_ABORTIFHUNG: u32 = 2;
pub const WM_SETICON: u32 = 0x0080;
pub const ICON_SMALL: usize = 0;
pub const ICON_BIG: usize = 1;
pub const ICON_SMALL2: usize = 2;

pub const SPI_SETDESKWALLPAPER: u32 = 0x14;
pub const SPI_SETMINIMIZEDMETRICS: u32 = 0x2C;
pub const SPI_SETWORKAREA: u32 = 0x2F;
pub const SPI_GETWORKAREA: u32 = 0x30;
pub const SPI_GETDESKWALLPAPER: u32 = 0x73;
pub const SPIF_UPDATEINIFILE: u32 = 1;
pub const SPIF_SENDCHANGE: u32 = 2;
pub const ARW_HIDE: i32 = 8;

pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const SM_CXDRAG: i32 = 68;
pub const SM_CYDRAG: i32 = 69;
pub const SM_XVIRTUALSCREEN: i32 = 76;
pub const SM_YVIRTUALSCREEN: i32 = 77;
pub const SM_CXVIRTUALSCREEN: i32 = 78;
pub const SM_CYVIRTUALSCREEN: i32 = 79;
pub const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
pub const MONITORINFOF_PRIMARY: u32 = 1;

pub const CF_UNICODETEXT: u32 = 13;
pub const CF_HDROP: u32 = 15;
pub const GMEM_MOVEABLE: u32 = 2;
pub const GHND: u32 = 0x42;

pub const DBT_DEVNODES_CHANGED: usize = 7;
pub const DBT_DEVICEARRIVAL: usize = 0x8000;
pub const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;

pub const MB_OK: u32 = 0;
pub const MB_OKCANCEL: u32 = 1;
pub const MB_YESNOCANCEL: u32 = 3;
pub const MB_YESNO: u32 = 4;
pub const MB_ICONERROR: u32 = 0x10;
pub const MB_ICONQUESTION: u32 = 0x20;
pub const MB_ICONWARNING: u32 = 0x30;
pub const MB_ICONINFORMATION: u32 = 0x40;
pub const MB_TOPMOST: u32 = 0x40000;
pub const MB_SETFOREGROUND: u32 = 0x10000;
pub const IDYES: i32 = 6;
pub const IDNO: i32 = 7;

pub const EWX_LOGOFF: u32 = 0;
pub const EWX_SHUTDOWN: u32 = 1;
pub const EWX_REBOOT: u32 = 2;
pub const EWX_POWEROFF: u32 = 8;
pub const SHTDN_REASON_FLAG_PLANNED: u32 = 0x8000_0000;

// ---------------------------------------------------------------- files
pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;
pub const FILE_SHARE_READ: u32 = 1;
pub const FILE_SHARE_WRITE: u32 = 2;
pub const FILE_SHARE_DELETE: u32 = 4;
pub const CREATE_NEW: u32 = 1;
pub const CREATE_ALWAYS: u32 = 2;
pub const OPEN_EXISTING: u32 = 3;
pub const OPEN_ALWAYS: u32 = 4;
pub const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
pub const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
pub const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
pub const INVALID_HANDLE_VALUE: HANDLE = -1;
pub const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
pub const FILE_ATTRIBUTE_ARCHIVE: u32 = 0x20;
pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
pub const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
pub const FILE_ATTRIBUTE_OFFLINE: u32 = 0x1000;
pub const INVALID_FILE_ATTRIBUTES: u32 = 0xFFFF_FFFF;
pub const COPY_FILE_FAIL_IF_EXISTS: u32 = 1;
pub const COPY_FILE_ALLOW_DECRYPTED_DESTINATION: u32 = 8;
pub const COPY_FILE_NO_BUFFERING: u32 = 0x1000;
pub const PROGRESS_CONTINUE: u32 = 0;
pub const PROGRESS_CANCEL: u32 = 1;
pub const MOVEFILE_REPLACE_EXISTING: u32 = 1;
pub const MOVEFILE_COPY_ALLOWED: u32 = 2;
pub const FIND_EX_INFO_BASIC: i32 = 1;
pub const FIND_EX_SEARCH_NAME_MATCH: i32 = 0;
pub const FIND_FIRST_EX_LARGE_FETCH: u32 = 2;
pub const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 1;
pub const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 2;
pub const FILE_NOTIFY_CHANGE_ATTRIBUTES: u32 = 4;
pub const FILE_NOTIFY_CHANGE_SIZE: u32 = 8;
pub const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x10;
pub const WAIT_OBJECT_0: u32 = 0;
pub const WAIT_TIMEOUT: u32 = 258;
pub const INFINITE: u32 = 0xFFFF_FFFF;
pub const DRIVE_REMOVABLE: u32 = 2;
pub const DRIVE_FIXED: u32 = 3;
pub const DRIVE_REMOTE: u32 = 4;
pub const DRIVE_CDROM: u32 = 5;
pub const DRIVE_RAMDISK: u32 = 6;
pub const SEM_FAILCRITICALERRORS: u32 = 1;
pub const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;
pub const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_PATH_NOT_FOUND: u32 = 3;
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const ERROR_FILE_EXISTS: u32 = 80;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const ERROR_MORE_DATA: u32 = 234;
pub const ERROR_NO_MORE_ITEMS: u32 = 259;
pub const ERROR_REQUEST_ABORTED: u32 = 1235;
pub const ERROR_CANCELLED: u32 = 1223;

pub const PROCESS_TERMINATE: u32 = 0x1;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const EVENT_MODIFY_STATE: u32 = 0x2;
pub const TOKEN_QUERY: u32 = 8;
pub const TOKEN_ADJUST_PRIVILEGES: u32 = 0x20;
pub const SE_PRIVILEGE_ENABLED: u32 = 2;

pub const HKEY_CLASSES_ROOT: HKEY = 0x8000_0000u32 as i32 as isize;
pub const HKEY_CURRENT_USER: HKEY = 0x8000_0001u32 as i32 as isize;
pub const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002u32 as i32 as isize;
pub const KEY_READ: u32 = 0x20019;
pub const KEY_WRITE: u32 = 0x20006;
pub const KEY_ALL_ACCESS: u32 = 0xF003F;
pub const KEY_WOW64_32KEY: u32 = 0x200;
pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;

// ---------------------------------------------------------------- shell
pub const SHGFI_LARGEICON: u32 = 0x0;
pub const SHGFI_SMALLICON: u32 = 0x1;
pub const SHGFI_PIDL: u32 = 0x8;
pub const SHGFI_USEFILEATTRIBUTES: u32 = 0x10;
pub const SHGFI_ICON: u32 = 0x100;
pub const SHGFI_DISPLAYNAME: u32 = 0x200;
pub const SHGFI_TYPENAME: u32 = 0x400;
pub const SHGFI_SYSICONINDEX: u32 = 0x4000;
pub const SHIL_LARGE: i32 = 0;
pub const SHIL_SMALL: i32 = 1;
pub const SHIL_EXTRALARGE: i32 = 2;
pub const SHIL_JUMBO: i32 = 4;
pub const ILD_TRANSPARENT: u32 = 1;
pub const SEE_MASK_CLASSNAME: u32 = 0x1;
pub const SEE_MASK_IDLIST: u32 = 0x4;
pub const SEE_MASK_INVOKEIDLIST: u32 = 0xC;
pub const SEE_MASK_NOCLOSEPROCESS: u32 = 0x40;
pub const SEE_MASK_NOASYNC: u32 = 0x100;
pub const SEE_MASK_FLAG_NO_UI: u32 = 0x400;
pub const SHCNE_UPDATEDIR: i32 = 0x1000;
pub const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
pub const SHCNF_IDLIST: u32 = 0;
pub const SHCNF_PATHW: u32 = 5;
pub const SHACF_FILESYSTEM: u32 = 1;
pub const SHACF_URLALL: u32 = 6;
pub const SHOP_FILEPATH: u32 = 2;
pub const OAIF_ALLOW_REGISTRATION: u32 = 1;
pub const OAIF_EXEC: u32 = 4;
pub const CMF_NORMAL: u32 = 0;
pub const CMF_EXPLORE: u32 = 4;
pub const CMF_CANRENAME: u32 = 0x10;
pub const CMF_EXTENDEDVERBS: u32 = 0x100;
pub const CMIC_MASK_UNICODE: u32 = 0x4000;
pub const CMIC_MASK_SHIFT_DOWN: u32 = 0x1000_0000;
pub const CMIC_MASK_PTINVOKE: u32 = 0x2000_0000;
pub const CMIC_MASK_CONTROL_DOWN: u32 = 0x4000_0000;
pub const GCS_VERBW: u32 = 4;
pub const SHGDN_NORMAL: u32 = 0;
pub const SHGDN_INFOLDER: u32 = 1;
pub const SHGDN_FORPARSING: u32 = 0x8000;
pub const SHCONTF_FOLDERS: u32 = 0x20;
pub const SHCONTF_NONFOLDERS: u32 = 0x40;
pub const DROPEFFECT_NONE: u32 = 0;
pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;
pub const DROPEFFECT_LINK: u32 = 4;
pub const COINIT_APARTMENTTHREADED: u32 = 2;
pub const COINIT_DISABLE_OLE1DDE: u32 = 4;
pub const CLSCTX_INPROC_SERVER: u32 = 1;
pub const CLSCTX_ALL: u32 = 0x17;
pub const RESOURCETYPE_DISK: u32 = 1;
pub const RESOURCE_CONNECTED: u32 = 1;
pub const RESOURCE_REMEMBERED: u32 = 3;
pub const CONNECT_UPDATE_PROFILE: u32 = 1;
pub const CONNECT_INTERACTIVE: u32 = 8;
pub const DWMWA_CLOAKED: u32 = 14;
pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
pub const MSGFLT_ALLOW: u32 = 1;

pub const S_OK: HRESULT = 0;

// ---------------------------------------------------------------- imports
#[link(name = "user32")]
extern "system" {
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(ex: u32, class: *const u16, name: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HMENU, inst: HINSTANCE, param: *mut c_void) -> HWND;
    pub fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn CallWindowProcW(prev: isize, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn DestroyWindow(h: HWND) -> BOOL;
    pub fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
    pub fn ShowWindowAsync(h: HWND, cmd: i32) -> BOOL;
    pub fn UpdateWindow(h: HWND) -> BOOL;
    pub fn GetMessageW(m: *mut MSG, h: HWND, a: u32, b: u32) -> BOOL;
    pub fn PeekMessageW(m: *mut MSG, h: HWND, a: u32, b: u32, remove: u32) -> BOOL;
    pub fn TranslateMessage(m: *const MSG) -> BOOL;
    pub fn DispatchMessageW(m: *const MSG) -> LRESULT;
    pub fn IsDialogMessageW(h: HWND, m: *mut MSG) -> BOOL;
    pub fn PostQuitMessage(code: i32);
    pub fn PostMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> BOOL;
    pub fn PostThreadMessageW(tid: u32, m: u32, w: WPARAM, l: LPARAM) -> BOOL;
    pub fn SendMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn SendMessageTimeoutW(h: HWND, m: u32, w: WPARAM, l: LPARAM, flags: u32, timeout: u32, result: *mut usize) -> LRESULT;
    pub fn SendMessageCallbackW(h: HWND, m: u32, w: WPARAM, l: LPARAM, cb: SENDASYNCPROC, data: usize) -> BOOL;
    pub fn SetWindowLongPtrW(h: HWND, idx: i32, v: isize) -> isize;
    pub fn GetWindowLongPtrW(h: HWND, idx: i32) -> isize;
    pub fn GetClassLongPtrW(h: HWND, idx: i32) -> usize;
    pub fn SetClassLongPtrW(h: HWND, idx: i32, v: isize) -> usize;
    pub fn GetClientRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn GetWindowRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn InvalidateRect(h: HWND, r: *const RECT, erase: BOOL) -> BOOL;
    pub fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> BOOL;
    pub fn GetDC(h: HWND) -> HDC;
    pub fn ReleaseDC(h: HWND, dc: HDC) -> i32;
    pub fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> BOOL;
    pub fn MoveWindow(h: HWND, x: i32, y: i32, w: i32, hh: i32, repaint: BOOL) -> BOOL;
    pub fn SetTimer(h: HWND, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(h: HWND, id: usize) -> BOOL;
    pub fn LoadCursorW(inst: HINSTANCE, name: usize) -> HCURSOR;
    pub fn LoadIconW(inst: HINSTANCE, name: usize) -> HICON;
    pub fn LoadImageW(inst: HINSTANCE, name: usize, ty: u32, cx: i32, cy: i32, flags: u32) -> HANDLE;
    pub fn GetSystemMetricsForDpi(i: i32, dpi: u32) -> i32;
    pub fn SetCursor(c: HCURSOR) -> HCURSOR;
    pub fn GetCursorPos(p: *mut POINT) -> BOOL;
    pub fn ScreenToClient(h: HWND, p: *mut POINT) -> BOOL;
    pub fn ClientToScreen(h: HWND, p: *mut POINT) -> BOOL;
    pub fn SetCapture(h: HWND) -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn GetCapture() -> HWND;
    pub fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> BOOL;
    pub fn SetFocus(h: HWND) -> HWND;
    pub fn GetFocus() -> HWND;
    pub fn GetForegroundWindow() -> HWND;
    pub fn SetForegroundWindow(h: HWND) -> BOOL;
    pub fn SwitchToThisWindow(h: HWND, alt_tab: BOOL);
    pub fn BringWindowToTop(h: HWND) -> BOOL;
    pub fn AllowSetForegroundWindow(pid: u32) -> BOOL;
    pub fn GetLastActivePopup(h: HWND) -> HWND;
    pub fn IsWindow(h: HWND) -> BOOL;
    pub fn IsWindowVisible(h: HWND) -> BOOL;
    pub fn IsWindowEnabled(h: HWND) -> BOOL;
    pub fn EnableWindow(h: HWND, en: BOOL) -> BOOL;
    pub fn IsIconic(h: HWND) -> BOOL;
    pub fn IsZoomed(h: HWND) -> BOOL;
    pub fn IsHungAppWindow(h: HWND) -> BOOL;
    pub fn InternalGetWindowText(h: HWND, buf: *mut u16, max: i32) -> i32;
    pub fn GetWindowTextW(h: HWND, buf: *mut u16, max: i32) -> i32;
    pub fn GetWindowTextLengthW(h: HWND) -> i32;
    pub fn SetWindowTextW(h: HWND, s: *const u16) -> BOOL;
    pub fn GetClassNameW(h: HWND, buf: *mut u16, max: i32) -> i32;
    pub fn FindWindowW(class: *const u16, name: *const u16) -> HWND;
    pub fn FindWindowExW(parent: HWND, after: HWND, class: *const u16, name: *const u16) -> HWND;
    pub fn EnumWindows(f: WNDENUMPROC, l: LPARAM) -> BOOL;
    pub fn GetWindow(h: HWND, cmd: u32) -> HWND;
    pub fn GetAncestor(h: HWND, flags: u32) -> HWND;
    pub fn GetParent(h: HWND) -> HWND;
    pub fn WindowFromPoint(p: POINT) -> HWND;
    pub fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn GetAsyncKeyState(vk: i32) -> i16;
    pub fn CreatePopupMenu() -> HMENU;
    pub fn AppendMenuW(m: HMENU, flags: u32, id: usize, text: *const u16) -> BOOL;
    pub fn InsertMenuW(m: HMENU, pos: u32, flags: u32, id: usize, text: *const u16) -> BOOL;
    pub fn DestroyMenu(m: HMENU) -> BOOL;
    pub fn TrackPopupMenuEx(m: HMENU, flags: u32, x: i32, y: i32, h: HWND, p: *const c_void) -> BOOL;
    pub fn SetMenuDefaultItem(m: HMENU, item: u32, bypos: u32) -> BOOL;
    pub fn GetMenuItemCount(m: HMENU) -> i32;
    pub fn RegisterWindowMessageW(s: *const u16) -> u32;
    pub fn RegisterShellHookWindow(h: HWND) -> BOOL;
    pub fn DeregisterShellHookWindow(h: HWND) -> BOOL;
    pub fn SystemParametersInfoW(action: u32, param: u32, pv: *mut c_void, winini: u32) -> BOOL;
    pub fn MonitorFromWindow(h: HWND, flags: u32) -> HMONITOR;
    pub fn MonitorFromPoint(p: POINT, flags: u32) -> HMONITOR;
    pub fn GetMonitorInfoW(m: HMONITOR, mi: *mut MONITORINFO) -> BOOL;
    pub fn EnumDisplayMonitors(dc: HDC, clip: *const RECT, f: MONITORENUMPROC, l: LPARAM) -> BOOL;
    pub fn GetDpiForWindow(h: HWND) -> u32;
    pub fn GetDpiForSystem() -> u32;
    pub fn SetProcessDpiAwarenessContext(v: isize) -> BOOL;
    pub fn GetSystemMetrics(i: i32) -> i32;
    pub fn SetWindowsHookExW(id: i32, f: HOOKPROC, inst: HINSTANCE, tid: u32) -> HHOOK;
    pub fn UnhookWindowsHookEx(h: HHOOK) -> BOOL;
    pub fn CallNextHookEx(h: HHOOK, code: i32, w: WPARAM, l: LPARAM) -> LRESULT;
    #[link_name = "DrawIconEx"]
    fn raw_DrawIconEx(dc: HDC, x: i32, y: i32, icon: HICON, cx: i32, cy: i32, step: u32, brush: HBRUSH, flags: u32) -> BOOL;
    pub fn DestroyIcon(i: HICON) -> BOOL;
    pub fn CopyIcon(i: HICON) -> HICON;
    #[link_name = "FillRect"]
    fn raw_FillRect(dc: HDC, r: *const RECT, b: HBRUSH) -> i32;
    #[link_name = "DrawTextW"]
    fn raw_DrawTextW(dc: HDC, s: *const u16, n: i32, r: *mut RECT, f: u32) -> i32;
    pub fn OpenClipboard(h: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn SetClipboardData(fmt: u32, h: HANDLE) -> HANDLE;
    pub fn GetClipboardData(fmt: u32) -> HANDLE;
    pub fn IsClipboardFormatAvailable(fmt: u32) -> BOOL;
    pub fn RegisterClipboardFormatW(s: *const u16) -> u32;
    pub fn GetClipboardSequenceNumber() -> u32;
    pub fn MessageBoxW(h: HWND, text: *const u16, cap: *const u16, t: u32) -> i32;
    pub fn MessageBeep(t: u32) -> BOOL;
    pub fn LockWorkStation() -> BOOL;
    pub fn ExitWindowsEx(flags: u32, reason: u32) -> BOOL;
    pub fn GetDoubleClickTime() -> u32;
    pub fn GetSysColor(i: i32) -> u32;
    pub fn RedrawWindow(h: HWND, r: *const RECT, rgn: HRGN, flags: u32) -> BOOL;
    pub fn MapWindowPoints(from: HWND, to: HWND, p: *mut POINT, n: u32) -> i32;
    pub fn ChangeWindowMessageFilterEx(h: HWND, m: u32, action: u32, p: *mut c_void) -> BOOL;
    pub fn GetSystemMenu(h: HWND, revert: BOOL) -> HMENU;
    pub fn SetLayeredWindowAttributes(h: HWND, key: u32, alpha: u8, flags: u32) -> BOOL;
    pub fn GetWindowPlacement(h: HWND, p: *mut c_void) -> BOOL;
    pub fn RegisterHotKey(h: HWND, id: i32, mods: u32, vk: u32) -> BOOL;
    pub fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
    pub fn GetGUIThreadInfo(tid: u32, info: *mut c_void) -> BOOL;
}

#[link(name = "gdi32")]
extern "system" {
    pub fn CreateCompatibleDC(dc: HDC) -> HDC;
    pub fn CreateCompatibleBitmap(dc: HDC, w: i32, h: i32) -> HBITMAP;
    pub fn CreateDIBSection(dc: HDC, bi: *const BITMAPINFO, usage: u32, bits: *mut *mut c_void, sect: HANDLE, off: u32) -> HBITMAP;
    pub fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    pub fn DeleteObject(o: HGDIOBJ) -> BOOL;
    pub fn DeleteDC(dc: HDC) -> BOOL;
    #[link_name = "BitBlt"]
    fn raw_BitBlt(dc: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> BOOL;
    #[link_name = "StretchBlt"]
    fn raw_StretchBlt(dc: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, sw: i32, sh: i32, rop: u32) -> BOOL;
    pub fn SetStretchBltMode(dc: HDC, mode: i32) -> i32;
    pub fn SetBrushOrgEx(dc: HDC, x: i32, y: i32, p: *mut POINT) -> BOOL;
    pub fn CreateFontW(h: i32, w: i32, esc: i32, orient: i32, weight: i32, italic: u32, underline: u32, strike: u32, charset: u32, outp: u32, clip: u32, quality: u32, pitch: u32, face: *const u16) -> HFONT;
    pub fn SetTextColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn SetBkMode(dc: HDC, m: i32) -> i32;
    pub fn SetBkColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn GetStockObject(i: i32) -> HGDIOBJ;
    pub fn SetDCBrushColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn SetDCPenColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn RoundRect(dc: HDC, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> BOOL;
    pub fn Rectangle(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> BOOL;
    pub fn Ellipse(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> BOOL;
    pub fn MoveToEx(dc: HDC, x: i32, y: i32, p: *mut POINT) -> BOOL;
    pub fn LineTo(dc: HDC, x: i32, y: i32) -> BOOL;
    pub fn CreateSolidBrush(c: COLORREF) -> HBRUSH;
    pub fn CreatePen(style: i32, w: i32, c: COLORREF) -> HGDIOBJ;
    #[link_name = "GetTextExtentPoint32W"]
    pub fn raw_extent(dc: HDC, s: *const u16, n: i32, sz: *mut SIZE) -> BOOL;
    pub fn IntersectClipRect(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> i32;
    pub fn SelectClipRgn(dc: HDC, rgn: HRGN) -> i32;
    pub fn SaveDC(dc: HDC) -> i32;
    pub fn RestoreDC(dc: HDC, n: i32) -> BOOL;
    pub fn GdiFlush() -> BOOL;
}

#[link(name = "msimg32")]
extern "system" {
    #[link_name = "AlphaBlend"]
    fn raw_AlphaBlend(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, sw: i32, sh: i32, f: BLENDFUNCTION) -> BOOL;
}

#[link(name = "kernel32")]
extern "system" {
    pub fn GetModuleHandleW(name: *const u16) -> HMODULE;
    pub fn GetModuleFileNameW(m: HMODULE, buf: *mut u16, n: u32) -> u32;
    pub fn LoadLibraryW(name: *const u16) -> HMODULE;
    pub fn GetProcAddress(m: HMODULE, name: *const u8) -> *const c_void;
    pub fn GetLastError() -> u32;
    pub fn SetLastError(e: u32);
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn CreateFileW(name: *const u16, access: u32, share: u32, sec: *mut c_void, disp: u32, flags: u32, tmpl: HANDLE) -> HANDLE;
    pub fn ReadFile(h: HANDLE, buf: *mut u8, n: u32, read: *mut u32, ov: *mut OVERLAPPED) -> BOOL;
    pub fn WriteFile(h: HANDLE, buf: *const u8, n: u32, written: *mut u32, ov: *mut OVERLAPPED) -> BOOL;
    pub fn SetFilePointerEx(h: HANDLE, dist: i64, newp: *mut i64, method: u32) -> BOOL;
    pub fn SetEndOfFile(h: HANDLE) -> BOOL;
    pub fn GetFileSizeEx(h: HANDLE, size: *mut i64) -> BOOL;
    pub fn SetFileTime(h: HANDLE, c: *const FILETIME, a: *const FILETIME, w: *const FILETIME) -> BOOL;
    pub fn FindFirstFileExW(name: *const u16, level: i32, data: *mut WIN32_FIND_DATAW, op: i32, filter: *mut c_void, flags: u32) -> HANDLE;
    pub fn FindNextFileW(h: HANDLE, data: *mut WIN32_FIND_DATAW) -> BOOL;
    pub fn FindClose(h: HANDLE) -> BOOL;
    pub fn GetFileAttributesW(name: *const u16) -> u32;
    pub fn GetFileAttributesExW(name: *const u16, level: i32, data: *mut WIN32_FILE_ATTRIBUTE_DATA) -> BOOL;
    pub fn SetFileAttributesW(name: *const u16, attrs: u32) -> BOOL;
    pub fn DeleteFileW(name: *const u16) -> BOOL;
    pub fn RemoveDirectoryW(name: *const u16) -> BOOL;
    pub fn CreateDirectoryW(name: *const u16, sec: *mut c_void) -> BOOL;
    pub fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> BOOL;
    pub fn CopyFileExW(from: *const u16, to: *const u16, progress: Option<COPYPROGRESSROUTINE>, data: *mut c_void, cancel: *mut BOOL, flags: u32) -> BOOL;
    pub fn GetLogicalDrives() -> u32;
    pub fn GetDriveTypeW(root: *const u16) -> u32;
    pub fn GetVolumeInformationW(root: *const u16, name: *mut u16, namelen: u32, serial: *mut u32, maxcomp: *mut u32, flags: *mut u32, fs: *mut u16, fslen: u32) -> BOOL;
    pub fn GetDiskFreeSpaceExW(root: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> BOOL;
    pub fn GetVolumePathNameW(path: *const u16, out: *mut u16, n: u32) -> BOOL;
    pub fn FindFirstChangeNotificationW(path: *const u16, subtree: BOOL, filter: u32) -> HANDLE;
    pub fn FindNextChangeNotification(h: HANDLE) -> BOOL;
    pub fn FindCloseChangeNotification(h: HANDLE) -> BOOL;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn WaitForMultipleObjects(n: u32, h: *const HANDLE, all: BOOL, ms: u32) -> u32;
    pub fn CreateEventW(sec: *mut c_void, manual: BOOL, initial: BOOL, name: *const u16) -> HANDLE;
    pub fn OpenEventW(access: u32, inherit: BOOL, name: *const u16) -> HANDLE;
    pub fn SetEvent(h: HANDLE) -> BOOL;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn GetCurrentThreadId() -> u32;
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    pub fn TerminateProcess(h: HANDLE, code: u32) -> BOOL;
    pub fn QueryFullProcessImageNameW(h: HANDLE, flags: u32, buf: *mut u16, n: *mut u32) -> BOOL;
    pub fn FileTimeToSystemTime(ft: *const FILETIME, st: *mut SYSTEMTIME) -> BOOL;
    pub fn SystemTimeToFileTime(st: *const SYSTEMTIME, ft: *mut FILETIME) -> BOOL;
    pub fn SystemTimeToTzSpecificLocalTime(tz: *const c_void, utc: *const SYSTEMTIME, local: *mut SYSTEMTIME) -> BOOL;
    pub fn GetLocalTime(st: *mut SYSTEMTIME);
    pub fn GetSystemTimeAsFileTime(ft: *mut FILETIME);
    pub fn GetTimeFormatEx(loc: *const u16, flags: u32, t: *const SYSTEMTIME, fmt: *const u16, out: *mut u16, n: i32) -> i32;
    pub fn GetDateFormatEx(loc: *const u16, flags: u32, t: *const SYSTEMTIME, fmt: *const u16, out: *mut u16, n: i32, cal: *const u16) -> i32;
    pub fn ExpandEnvironmentStringsW(src: *const u16, dst: *mut u16, n: u32) -> u32;
    pub fn GetTempPathW(n: u32, buf: *mut u16) -> u32;
    pub fn DeviceIoControl(h: HANDLE, code: u32, inb: *const c_void, insz: u32, outb: *mut c_void, outsz: u32, ret: *mut u32, ov: *mut OVERLAPPED) -> BOOL;
    pub fn LocalFree(h: isize) -> isize;
    pub fn GlobalAlloc(flags: u32, n: usize) -> HGLOBAL;
    pub fn GlobalLock(h: HGLOBAL) -> *mut c_void;
    pub fn GlobalUnlock(h: HGLOBAL) -> BOOL;
    pub fn GlobalFree(h: HGLOBAL) -> HGLOBAL;
    pub fn GlobalSize(h: HGLOBAL) -> usize;
    pub fn GetSystemPowerStatus(s: *mut SYSTEM_POWER_STATUS) -> BOOL;
    pub fn SetErrorMode(m: u32) -> u32;
    pub fn FormatMessageW(flags: u32, src: *const c_void, id: u32, lang: u32, buf: *mut u16, n: u32, args: *mut c_void) -> u32;
    pub fn GetComputerNameW(buf: *mut u16, n: *mut u32) -> BOOL;
    pub fn GetTickCount64() -> u64;
    pub fn GetFullPathNameW(p: *const u16, n: u32, buf: *mut u16, part: *mut *mut u16) -> u32;
    pub fn SetProcessShutdownParameters(level: u32, flags: u32) -> BOOL;
    pub fn GetCommandLineW() -> *const u16;
}

#[link(name = "shell32")]
extern "system" {
    pub fn SHGetFileInfoW(path: *const u16, attrs: u32, sfi: *mut SHFILEINFOW, cb: u32, flags: u32) -> usize;
    pub fn ShellExecuteExW(info: *mut SHELLEXECUTEINFOW) -> BOOL;
    pub fn SHGetKnownFolderPath(id: *const GUID, flags: u32, token: HANDLE, out: *mut *mut u16) -> HRESULT;
    pub fn SHGetKnownFolderIDList(id: *const GUID, flags: u32, token: HANDLE, out: *mut *mut c_void) -> HRESULT;
    pub fn SHParseDisplayName(name: *const u16, bc: *mut c_void, pidl: *mut *mut c_void, sfgao: u32, out: *mut u32) -> HRESULT;
    pub fn SHBindToParent(pidl: *const c_void, riid: *const GUID, out: *mut *mut c_void, last: *mut *const c_void) -> HRESULT;
    pub fn SHGetDesktopFolder(out: *mut *mut c_void) -> HRESULT;
    pub fn ILFindLastID(pidl: *const c_void) -> *mut c_void;
    pub fn ILFree(pidl: *mut c_void);
    pub fn ILCombine(a: *const c_void, b: *const c_void) -> *mut c_void;
    pub fn SHGetPathFromIDListW(pidl: *const c_void, out: *mut u16) -> BOOL;
    pub fn SHGetImageList(i: i32, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn SHObjectProperties(h: HWND, t: u32, obj: *const u16, page: *const u16) -> BOOL;
    pub fn SHOpenWithDialog(h: HWND, info: *const OPENASINFO) -> HRESULT;
    pub fn DragQueryFileW(h: HDROP, i: u32, buf: *mut u16, n: u32) -> u32;
    pub fn DragQueryPoint(h: HDROP, p: *mut POINT) -> BOOL;
    pub fn DragFinish(h: HDROP);
    pub fn DragAcceptFiles(h: HWND, accept: BOOL);
    pub fn SHDoDragDrop(h: HWND, data: *mut c_void, src: *mut c_void, effects: u32, effect: *mut u32) -> HRESULT;
    pub fn SHChangeNotify(ev: i32, flags: u32, a: *const c_void, b: *const c_void);
    pub fn CommandLineToArgvW(cmd: *const u16, n: *mut i32) -> *mut *mut u16;
}

#[link(name = "shlwapi")]
extern "system" {
    pub fn StrCmpLogicalW(a: *const u16, b: *const u16) -> i32;
    pub fn SHAutoComplete(h: HWND, flags: u32) -> HRESULT;
    pub fn StrRetToStrW(s: *mut STRRET, pidl: *const c_void, out: *mut *mut u16) -> HRESULT;
}

#[link(name = "ole32")]
extern "system" {
    pub fn CoInitializeEx(r: *mut c_void, flags: u32) -> HRESULT;
    pub fn CoUninitialize();
    pub fn CoCreateInstance(clsid: *const GUID, outer: *mut c_void, ctx: u32, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn CoTaskMemFree(p: *mut c_void);
    pub fn OleInitialize(r: *mut c_void) -> HRESULT;
    pub fn OleUninitialize();
}

#[link(name = "comctl32")]
extern "system" {
    #[link_name = "ImageList_Draw"]
    fn raw_ImageList_Draw(il: HIMAGELIST, i: i32, dc: HDC, x: i32, y: i32, style: u32) -> BOOL;
    pub fn ImageList_GetIconSize(il: HIMAGELIST, cx: *mut i32, cy: *mut i32) -> BOOL;
    pub fn ImageList_GetIcon(il: HIMAGELIST, i: i32, flags: u32) -> HICON;
    pub fn SetWindowSubclass(h: HWND, f: SUBCLASSPROC, id: usize, data: usize) -> BOOL;
    pub fn DefSubclassProc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn RemoveWindowSubclass(h: HWND, f: SUBCLASSPROC, id: usize) -> BOOL;
}

#[link(name = "dwmapi")]
extern "system" {
    pub fn DwmSetWindowAttribute(h: HWND, attr: u32, v: *const c_void, n: u32) -> HRESULT;
    pub fn DwmGetWindowAttribute(h: HWND, attr: u32, v: *mut c_void, n: u32) -> HRESULT;
    pub fn DwmGetColorizationColor(c: *mut u32, opaque: *mut BOOL) -> HRESULT;
}

#[link(name = "uxtheme")]
extern "system" {
    pub fn SetWindowTheme(h: HWND, app: *const u16, idlist: *const u16) -> HRESULT;
}

#[link(name = "advapi32")]
extern "system" {
    pub fn RegOpenKeyExW(k: HKEY, sub: *const u16, opt: u32, sam: u32, out: *mut HKEY) -> i32;
    pub fn RegCreateKeyExW(k: HKEY, sub: *const u16, r: u32, class: *const u16, opt: u32, sam: u32, sec: *mut c_void, out: *mut HKEY, disp: *mut u32) -> i32;
    pub fn RegQueryValueExW(k: HKEY, name: *const u16, r: *mut u32, t: *mut u32, data: *mut u8, n: *mut u32) -> i32;
    pub fn RegSetValueExW(k: HKEY, name: *const u16, r: u32, t: u32, data: *const u8, n: u32) -> i32;
    pub fn RegDeleteValueW(k: HKEY, name: *const u16) -> i32;
    pub fn RegDeleteTreeW(k: HKEY, sub: *const u16) -> i32;
    pub fn RegEnumValueW(k: HKEY, i: u32, name: *mut u16, namelen: *mut u32, r: *mut u32, t: *mut u32, data: *mut u8, n: *mut u32) -> i32;
    pub fn RegCloseKey(k: HKEY) -> i32;
    pub fn OpenProcessToken(p: HANDLE, access: u32, out: *mut HANDLE) -> BOOL;
    pub fn GetTokenInformation(t: HANDLE, class: u32, info: *mut c_void, n: u32, ret: *mut u32) -> BOOL;
    pub fn ConvertSidToStringSidW(sid: *mut c_void, out: *mut *mut u16) -> BOOL;
    pub fn LookupPrivilegeValueW(sys: *const u16, name: *const u16, luid: *mut LUID) -> BOOL;
    pub fn AdjustTokenPrivileges(t: HANDLE, disable: BOOL, new: *const TOKEN_PRIVILEGES, n: u32, prev: *mut c_void, ret: *mut u32) -> BOOL;
    pub fn GetUserNameW(buf: *mut u16, n: *mut u32) -> BOOL;
}

#[link(name = "crypt32")]
extern "system" {
    pub fn CryptProtectData(input: *const DATA_BLOB, desc: *const u16, ent: *const DATA_BLOB, r: *mut c_void, prompt: *mut c_void, flags: u32, out: *mut DATA_BLOB) -> BOOL;
    pub fn CryptUnprotectData(input: *const DATA_BLOB, desc: *mut *mut u16, ent: *const DATA_BLOB, r: *mut c_void, prompt: *mut c_void, flags: u32, out: *mut DATA_BLOB) -> BOOL;
}

#[link(name = "mpr")]
extern "system" {
    pub fn WNetAddConnection2W(res: *const NETRESOURCEW, pass: *const u16, user: *const u16, flags: u32) -> u32;
    pub fn WNetCancelConnection2W(name: *const u16, flags: u32, force: BOOL) -> u32;
    pub fn WNetOpenEnumW(scope: u32, t: u32, usage: u32, res: *const NETRESOURCEW, out: *mut HANDLE) -> u32;
    pub fn WNetEnumResourceW(h: HANDLE, count: *mut u32, buf: *mut c_void, size: *mut u32) -> u32;
    pub fn WNetCloseEnum(h: HANDLE) -> u32;
    pub fn WNetGetConnectionW(local: *const u16, remote: *mut u16, n: *mut u32) -> u32;
}

#[link(name = "netapi32")]
extern "system" {
    pub fn NetShareEnum(server: *const u16, level: u32, buf: *mut *mut u8, max: u32, read: *mut u32, total: *mut u32, resume: *mut u32) -> u32;
    pub fn NetApiBufferFree(buf: *mut c_void) -> u32;
}

#[link(name = "powrprof")]
extern "system" {
    pub fn SetSuspendState(hibernate: u8, force: u8, wake_disabled: u8) -> u8;
}

/// Resolve a function exported by a system DLL at runtime (for exports that are
/// not in the SDK import libraries, or are only exported by ordinal).
pub fn dynproc(dll: &str, name: &[u8]) -> Option<*const c_void> {
    let w: Vec<u16> = dll.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut m = GetModuleHandleW(w.as_ptr());
        if m == 0 {
            m = LoadLibraryW(w.as_ptr());
        }
        if m == 0 {
            return None;
        }
        let p = GetProcAddress(m, name.as_ptr());
        if p.is_null() {
            None
        } else {
            Some(p)
        }
    }
}

pub fn dynord(dll: &str, ord: u16) -> Option<*const c_void> {
    let w: Vec<u16> = dll.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let mut m = GetModuleHandleW(w.as_ptr());
        if m == 0 {
            m = LoadLibraryW(w.as_ptr());
        }
        if m == 0 {
            return None;
        }
        let p = GetProcAddress(m, ord as usize as *const u8);
        if p.is_null() {
            None
        } else {
            Some(p)
        }
    }
}

pub fn zeroed<T>() -> T {
    unsafe { core::mem::zeroed() }
}

// ------------------------------------------------------------------ shell additions
pub const MA_ACTIVATE: isize = 1;
pub const DATE_LONGDATE: u32 = 2;
pub const DATE_YEARMONTH: u32 = 8;
pub const DT_TOP: u32 = 0;
pub const SC_CLOSE: usize = 0xF060;
pub const SC_TASKLIST: usize = 0xF130;
pub const GW_HWNDNEXT: u32 = 2;

#[link(name = "user32")]
extern "system" {
    pub fn GetPropW(h: HWND, name: *const u16) -> HANDLE;
    pub fn SetPropW(h: HWND, name: *const u16, data: HANDLE) -> BOOL;
    pub fn SetWindowRgn(h: HWND, rgn: HRGN, redraw: BOOL) -> i32;
    pub fn GetTopWindow(h: HWND) -> HWND;
    pub fn GetShellWindow() -> HWND;
}
#[link(name = "gdi32")]
extern "system" {
    pub fn CreateRectRgn(l: i32, t: i32, r: i32, b: i32) -> HRGN;
    pub fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> HRGN;
    #[link_name = "StretchDIBits"]
    fn raw_StretchDIBits(dc: HDC, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32, sw: i32, sh: i32, bits: *const c_void, bi: *const BITMAPINFO, usage: u32, rop: u32) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn GetLocaleInfoEx(locale: *const u16, lctype: u32, data: *mut u16, n: i32) -> i32;
}
#[link(name = "shell32")]
extern "system" {
    pub fn SHBindToObject(sf: *mut c_void, pidl: *const c_void, bc: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
    pub fn SHGetPropertyStoreForWindow(h: HWND, riid: *const GUID, out: *mut *mut c_void) -> HRESULT;
}
#[link(name = "ole32")]
extern "system" {
    pub fn PropVariantClear(pv: *mut c_void) -> HRESULT;
}
#[link(name = "shcore")]
extern "system" {
    pub fn GetDpiForMonitor(m: HMONITOR, kind: u32, x: *mut u32, y: *mut u32) -> HRESULT;
}
#[link(name = "iphlpapi")]
extern "system" {
    pub fn GetBestInterface(dest: u32, index: *mut u32) -> u32;
    pub fn GetIfEntry(row: *mut c_void) -> u32;
}
#[link(name = "user32")]
extern "system" {
    pub fn AttachThreadInput(attach: u32, to: u32, on: BOOL) -> BOOL;
}
#[link(name = "kernel32")]
extern "system" {
    pub fn SearchPathW(path: *const u16, file: *const u16, ext: *const u16, len: u32, buf: *mut u16, part: *mut *mut u16) -> u32;
}

// ---------------------------------------------------------------- drawing
// These go to the graphics card when the window is drawn with it (shared/gpu.rs), else straight to Windows. What it
// can't do itself is drawn by Windows and taken over.
use crate::gpu;

fn sides(r: &RECT) -> gpu::Rc {
    [r.left, r.top, r.right, r.bottom]
}
pub unsafe fn FillRect(dc: HDC, r: *const RECT, b: HBRUSH) -> i32 {
    if !gpu::on(dc) || r.is_null() {
        return raw_FillRect(dc, r, b);
    }
    let area = sides(&*r);
    if !gpu::fill_rect(dc, &area, b) {
        gpu::through(dc, &area, &mut || _ = raw_FillRect(dc, r, b));
    }
    1
}
pub unsafe fn DrawTextW(dc: HDC, s: *const u16, n: i32, r: *mut RECT, f: u32) -> i32 {
    // GDI has no colors for an emoji
    if n > 0 && !s.is_null() && !r.is_null() {
        let text = std::slice::from_raw_parts(s, n as usize);
        if crate::coloremoji::any(text) {
            let mut done = None;
            if gpu::on(dc) && f & DT_CALCRECT == 0 {
                let place = *r;
                let all = sides(&RECT { left: place.left - 4, top: place.top - 4, right: place.right + 4, bottom: place.bottom + 4 });
                gpu::through(dc, &all, &mut || {
                    let mut r = place;
                    done = crate::coloremoji::draw(dc, text, &mut r, f);
                });
            } else {
                done = crate::coloremoji::draw(dc, text, &mut *r, f);
            }
            if let Some(h) = done {
                return h;
            }
        }
    }
    if !gpu::on(dc) || f & DT_CALCRECT != 0 || n < 0 || s.is_null() || r.is_null() {
        return raw_DrawTextW(dc, s, n, r, f);
    }
    let area = sides(&*r);
    if !gpu::text(dc, std::slice::from_raw_parts(s, n as usize), &area, f) {
        let place = *r;
        // without a clip it can be anywhere
        let all = if f & DT_NOCLIP != 0 { [-20000, -20000, 20000, 20000] } else { area };
        gpu::through(dc, &all, &mut || {
            let mut r = place;
            raw_DrawTextW(dc, s, n, &mut r, f);
        });
    }
    1
}
pub unsafe fn GetTextExtentPoint32W(dc: HDC, s: *const u16, n: i32, sz: *mut SIZE) -> BOOL {
    if n > 0 && !s.is_null() && !sz.is_null() {
        let text = std::slice::from_raw_parts(s, n as usize);
        if crate::coloremoji::any(text) {
            if let Some((w, h)) = crate::coloremoji::extent(dc, text) {
                ((*sz).cx, (*sz).cy) = (w, h);
                return 1;
            }
        }
    }
    raw_extent(dc, s, n, sz)
}
pub unsafe fn DrawIconEx(dc: HDC, x: i32, y: i32, icon: HICON, cx: i32, cy: i32, step: u32, brush: HBRUSH, flags: u32) -> BOOL {
    if !gpu::on(dc) {
        return raw_DrawIconEx(dc, x, y, icon, cx, cy, step, brush, flags);
    }
    // 0: the icon's own size
    let size = |v: i32| if v > 0 { v } else { 256 };
    gpu::through(dc, &[x, y, x + size(cx), y + size(cy)], &mut || _ = raw_DrawIconEx(dc, x, y, icon, cx, cy, step, brush, flags));
    1
}
pub unsafe fn ImageList_Draw(il: HIMAGELIST, i: i32, dc: HDC, x: i32, y: i32, style: u32) -> BOOL {
    if !gpu::on(dc) {
        return raw_ImageList_Draw(il, i, dc, x, y, style);
    }
    let (mut w, mut h) = (0, 0);
    ImageList_GetIconSize(il, &mut w, &mut h);
    gpu::through(dc, &[x, y, x + w, y + h], &mut || _ = raw_ImageList_Draw(il, i, dc, x, y, style));
    1
}
pub unsafe fn BitBlt(dc: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> BOOL {
    if !gpu::on(dc) {
        return raw_BitBlt(dc, x, y, w, h, src, sx, sy, rop);
    }
    let area = [x, y, x + w, y + h];
    if rop != SRCCOPY || !gpu::blit(dc, &area, src, &[sx, sy, sx + w, sy + h], None) {
        gpu::through(dc, &area, &mut || _ = raw_BitBlt(dc, x, y, w, h, src, sx, sy, rop));
    }
    1
}
pub unsafe fn StretchBlt(dc: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, sw: i32, sh: i32, rop: u32) -> BOOL {
    if !gpu::on(dc) {
        return raw_StretchBlt(dc, x, y, w, h, src, sx, sy, sw, sh, rop);
    }
    let area = [x, y, x + w, y + h];
    if rop != SRCCOPY || !gpu::blit(dc, &area, src, &[sx, sy, sx + sw, sy + sh], None) {
        gpu::through(dc, &area, &mut || _ = raw_StretchBlt(dc, x, y, w, h, src, sx, sy, sw, sh, rop));
    }
    1
}
pub unsafe fn AlphaBlend(dc: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, sw: i32, sh: i32, f: BLENDFUNCTION) -> BOOL {
    if !gpu::on(dc) {
        return raw_AlphaBlend(dc, x, y, w, h, src, sx, sy, sw, sh, f);
    }
    let area = [x, y, x + w, y + h];
    if !gpu::blit(dc, &area, src, &[sx, sy, sx + sw, sy + sh], Some((f.SourceConstantAlpha, f.AlphaFormat != 0))) {
        let (flags, alpha, format) = (f.BlendFlags, f.SourceConstantAlpha, f.AlphaFormat);
        gpu::through(dc, &area, &mut || _ = raw_AlphaBlend(dc, x, y, w, h, src, sx, sy, sw, sh, BLENDFUNCTION { BlendOp: AC_SRC_OVER, BlendFlags: flags, SourceConstantAlpha: alpha, AlphaFormat: format }));
    }
    1
}
pub unsafe fn StretchDIBits(dc: HDC, x: i32, y: i32, w: i32, h: i32, sx: i32, sy: i32, sw: i32, sh: i32, bits: *const c_void, bi: *const BITMAPINFO, usage: u32, rop: u32) -> i32 {
    if !gpu::on(dc) {
        return raw_StretchDIBits(dc, x, y, w, h, sx, sy, sw, sh, bits, bi, usage, rop);
    }
    let area = [x, y, x + w, y + h];
    if !gpu::stretch_dib(dc, &area, &[sx, sy, sx + sw, sy + sh], bits, bi as *const c_void, rop) {
        gpu::through(dc, &area, &mut || _ = raw_StretchDIBits(dc, x, y, w, h, sx, sy, sw, sh, bits, bi, usage, rop));
    }
    sh
}
