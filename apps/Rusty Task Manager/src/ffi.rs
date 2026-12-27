//! Hand-written Win32 / NT FFI. Everything is linked with `raw-dylib`, so no import
//! libraries or binding crates are needed — only DLLs that ship with Windows.
#![allow(non_snake_case, non_camel_case_types, dead_code, clippy::upper_case_acronyms)]

use core::ffi::c_void;

pub type BOOL = i32;
pub type HANDLE = isize;
pub type HWND = isize;
pub type HDC = isize;
pub type HGDIOBJ = isize;
pub type HFONT = isize;
pub type HBITMAP = isize;
pub type HBRUSH = isize;
pub type HPEN = isize;
pub type HICON = isize;
pub type HCURSOR = isize;
pub type HMENU = isize;
pub type HINSTANCE = isize;
pub type HKEY = isize;
pub type HRGN = isize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type NTSTATUS = i32;
pub type COLORREF = u32;
pub type PCWSTR = *const u16;
pub type PWSTR = *mut u16;
pub type WNDPROC = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

pub const INVALID_HANDLE_VALUE: HANDLE = -1;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}
#[repr(C)]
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
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: PCWSTR,
    pub lpszClassName: PCWSTR,
    pub hIconSm: HICON,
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
pub struct NCCALCSIZE_PARAMS {
    pub rgrc: [RECT; 3],
    pub lppos: *mut c_void,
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
pub struct TRACKMOUSEEVENT {
    pub cbSize: u32,
    pub dwFlags: u32,
    pub hwndTrack: HWND,
    pub dwHoverTime: u32,
}
#[repr(C)]
pub struct WINDOWPLACEMENT {
    pub length: u32,
    pub flags: u32,
    pub showCmd: u32,
    pub ptMinPosition: POINT,
    pub ptMaxPosition: POINT,
    pub rcNormalPosition: RECT,
}
#[repr(C)]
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
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
}
#[repr(C)]
pub struct TEXTMETRICW {
    pub tmHeight: i32,
    pub tmAscent: i32,
    pub tmDescent: i32,
    pub tmInternalLeading: i32,
    pub tmExternalLeading: i32,
    pub tmAveCharWidth: i32,
    pub tmMaxCharWidth: i32,
    pub tmWeight: i32,
    pub tmOverhang: i32,
    pub tmDigitizedAspectX: i32,
    pub tmDigitizedAspectY: i32,
    pub tmFirstChar: u16,
    pub tmLastChar: u16,
    pub tmDefaultChar: u16,
    pub tmBreakChar: u16,
    pub tmItalic: u8,
    pub tmUnderlined: u8,
    pub tmStruckOut: u8,
    pub tmPitchAndFamily: u8,
    pub tmCharSet: u8,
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
    pub lpVerb: PCWSTR,
    pub lpFile: PCWSTR,
    pub lpParameters: PCWSTR,
    pub lpDirectory: PCWSTR,
    pub nShow: i32,
    pub hInstApp: HINSTANCE,
    pub lpIDList: *mut c_void,
    pub lpClass: PCWSTR,
    pub hkeyClass: HKEY,
    pub dwHotKey: u32,
    pub hIconOrMonitor: HANDLE,
    pub hProcess: HANDLE,
}
#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cbSize: u32,
    pub hWnd: HWND,
    pub uID: u32,
    pub uFlags: u32,
    pub uCallbackMessage: u32,
    pub hIcon: HICON,
    pub szTip: [u16; 128],
    pub dwState: u32,
    pub dwStateMask: u32,
    pub szInfo: [u16; 256],
    pub uVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
    pub guidItem: GUID,
    pub hBalloonIcon: HICON,
}
#[repr(C)]
pub struct ICONINFO {
    pub fIcon: BOOL,
    pub xHotspot: u32,
    pub yHotspot: u32,
    pub hbmMask: HBITMAP,
    pub hbmColor: HBITMAP,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct GUID {
    pub d1: u32,
    pub d2: u16,
    pub d3: u16,
    pub d4: [u8; 8],
}
impl GUID {
    pub const fn new(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> Self {
        GUID { d1, d2, d3, d4 }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FILETIME {
    pub lo: u32,
    pub hi: u32,
}
#[repr(C)]
#[derive(Default)]
pub struct MEMORYSTATUSEX {
    pub dwLength: u32,
    pub dwMemoryLoad: u32,
    pub ullTotalPhys: u64,
    pub ullAvailPhys: u64,
    pub ullTotalPageFile: u64,
    pub ullAvailPageFile: u64,
    pub ullTotalVirtual: u64,
    pub ullAvailVirtual: u64,
    pub ullAvailExtendedVirtual: u64,
}
#[repr(C)]
#[derive(Default)]
pub struct PERFORMANCE_INFORMATION {
    pub cb: u32,
    pub CommitTotal: usize,
    pub CommitLimit: usize,
    pub CommitPeak: usize,
    pub PhysicalTotal: usize,
    pub PhysicalAvailable: usize,
    pub SystemCache: usize,
    pub KernelTotal: usize,
    pub KernelPaged: usize,
    pub KernelNonpaged: usize,
    pub PageSize: usize,
    pub HandleCount: u32,
    pub ProcessCount: u32,
    pub ThreadCount: u32,
}
#[repr(C)]
pub struct SYSTEM_INFO {
    pub wProcessorArchitecture: u16,
    pub wReserved: u16,
    pub dwPageSize: u32,
    pub lpMinimumApplicationAddress: *mut c_void,
    pub lpMaximumApplicationAddress: *mut c_void,
    pub dwActiveProcessorMask: usize,
    pub dwNumberOfProcessors: u32,
    pub dwProcessorType: u32,
    pub dwAllocationGranularity: u32,
    pub wProcessorLevel: u16,
    pub wProcessorRevision: u16,
}
#[repr(C)]
pub struct UNICODE_STRING {
    pub Length: u16,
    pub MaximumLength: u16,
    pub Buffer: *mut u16,
}
#[repr(C)]
pub struct PROCESS_POWER_THROTTLING_STATE {
    pub Version: u32,
    pub ControlMask: u32,
    pub StateMask: u32,
}
#[repr(C)]
pub struct SERVICE_STATUS {
    pub dwServiceType: u32,
    pub dwCurrentState: u32,
    pub dwControlsAccepted: u32,
    pub dwWin32ExitCode: u32,
    pub dwServiceSpecificExitCode: u32,
    pub dwCheckPoint: u32,
    pub dwWaitHint: u32,
}
#[repr(C)]
pub struct SERVICE_STATUS_PROCESS {
    pub dwServiceType: u32,
    pub dwCurrentState: u32,
    pub dwControlsAccepted: u32,
    pub dwWin32ExitCode: u32,
    pub dwServiceSpecificExitCode: u32,
    pub dwCheckPoint: u32,
    pub dwWaitHint: u32,
    pub dwProcessId: u32,
    pub dwServiceFlags: u32,
}
#[repr(C)]
pub struct ENUM_SERVICE_STATUS_PROCESSW {
    pub lpServiceName: PWSTR,
    pub lpDisplayName: PWSTR,
    pub ServiceStatusProcess: SERVICE_STATUS_PROCESS,
}
#[repr(C)]
pub struct QUERY_SERVICE_CONFIGW {
    pub dwServiceType: u32,
    pub dwStartType: u32,
    pub dwErrorControl: u32,
    pub lpBinaryPathName: PWSTR,
    pub lpLoadOrderGroup: PWSTR,
    pub dwTagId: u32,
    pub lpDependencies: PWSTR,
    pub lpServiceStartName: PWSTR,
    pub lpDisplayName: PWSTR,
}
#[repr(C)]
pub struct WTS_SESSION_INFOW {
    pub SessionId: u32,
    pub pWinStationName: PWSTR,
    pub State: u32,
}
#[repr(C)]
pub struct MODULEENTRY32W {
    pub dwSize: u32,
    pub th32ModuleID: u32,
    pub th32ProcessID: u32,
    pub GlblcntUsage: u32,
    pub ProccntUsage: u32,
    pub modBaseAddr: *mut u8,
    pub modBaseSize: u32,
    pub hModule: isize,
    pub szModule: [u16; 256],
    pub szExePath: [u16; 260],
}
#[repr(C)]
pub struct VS_FIXEDFILEINFO {
    pub dwSignature: u32,
    pub dwStrucVersion: u32,
    pub dwFileVersionMS: u32,
    pub dwFileVersionLS: u32,
    pub dwProductVersionMS: u32,
    pub dwProductVersionLS: u32,
    pub dwFileFlagsMask: u32,
    pub dwFileFlags: u32,
    pub dwFileOS: u32,
    pub dwFileType: u32,
    pub dwFileSubtype: u32,
    pub dwFileDateMS: u32,
    pub dwFileDateLS: u32,
}
#[repr(C)]
pub struct OPENFILENAMEW {
    pub lStructSize: u32,
    pub hwndOwner: HWND,
    pub hInstance: HINSTANCE,
    pub lpstrFilter: PCWSTR,
    pub lpstrCustomFilter: PWSTR,
    pub nMaxCustFilter: u32,
    pub nFilterIndex: u32,
    pub lpstrFile: PWSTR,
    pub nMaxFile: u32,
    pub lpstrFileTitle: PWSTR,
    pub nMaxFileTitle: u32,
    pub lpstrInitialDir: PCWSTR,
    pub lpstrTitle: PCWSTR,
    pub Flags: u32,
    pub nFileOffset: u16,
    pub nFileExtension: u16,
    pub lpstrDefExt: PCWSTR,
    pub lCustData: LPARAM,
    pub lpfnHook: *mut c_void,
    pub lpTemplateName: PCWSTR,
    pub pvReserved: *mut c_void,
    pub dwReserved: u32,
    pub FlagsEx: u32,
}

// ---------------------------------------------------------------------------------------------
// IP helper
// ---------------------------------------------------------------------------------------------
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MIB_IF_ROW2 {
    pub InterfaceLuid: u64,
    pub InterfaceIndex: u32,
    pub InterfaceGuid: GUID,
    pub Alias: [u16; 257],
    pub Description: [u16; 257],
    pub PhysicalAddressLength: u32,
    pub PhysicalAddress: [u8; 32],
    pub PermanentPhysicalAddress: [u8; 32],
    pub Mtu: u32,
    pub Type: u32,
    pub TunnelType: u32,
    pub MediaType: u32,
    pub PhysicalMediumType: u32,
    pub AccessType: u32,
    pub DirectionType: u32,
    pub InterfaceAndOperStatusFlags: u8,
    pub OperStatus: u32,
    pub AdminStatus: u32,
    pub MediaConnectState: u32,
    pub NetworkGuid: GUID,
    pub ConnectionType: u32,
    pub TransmitLinkSpeed: u64,
    pub ReceiveLinkSpeed: u64,
    pub InOctets: u64,
    pub InUcastPkts: u64,
    pub InNUcastPkts: u64,
    pub InDiscards: u64,
    pub InErrors: u64,
    pub InUnknownProtos: u64,
    pub InUcastOctets: u64,
    pub InMulticastOctets: u64,
    pub InBroadcastOctets: u64,
    pub OutOctets: u64,
    pub OutUcastPkts: u64,
    pub OutNUcastPkts: u64,
    pub OutDiscards: u64,
    pub OutErrors: u64,
    pub OutUcastOctets: u64,
    pub OutMulticastOctets: u64,
    pub OutBroadcastOctets: u64,
    pub OutQLen: u64,
}
#[repr(C)]
pub struct MIB_IF_TABLE2 {
    pub NumEntries: u32,
    pub Table: [MIB_IF_ROW2; 1],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct MIB_UNICASTIPADDRESS_ROW {
    pub Address: [u8; 28], // SOCKADDR_INET
    pub InterfaceLuid: u64,
    pub InterfaceIndex: u32,
    pub PrefixOrigin: u32,
    pub SuffixOrigin: u32,
    pub ValidLifetime: u32,
    pub PreferredLifetime: u32,
    pub OnLinkPrefixLength: u8,
    pub SkipAsSource: u8,
    pub DadState: u32,
    pub ScopeId: u32,
    pub CreationTimeStamp: i64,
}
#[repr(C)]
pub struct MIB_UNICASTIPADDRESS_TABLE {
    pub NumEntries: u32,
    pub Table: [MIB_UNICASTIPADDRESS_ROW; 1],
}

// ---------------------------------------------------------------------------------------------
// PDH
// ---------------------------------------------------------------------------------------------
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PDH_FMT_COUNTERVALUE {
    pub CStatus: u32,
    pub value: f64, // union; we always request PDH_FMT_DOUBLE
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PDH_FMT_COUNTERVALUE_ITEM_W {
    pub szName: *const u16,
    pub FmtValue: PDH_FMT_COUNTERVALUE,
}
pub const PDH_FMT_DOUBLE: u32 = 0x0000_0200;
pub const PDH_FMT_LARGE: u32 = 0x0000_0400;
pub const PDH_FMT_NOCAP100: u32 = 0x0000_8000;
pub const PDH_MORE_DATA: u32 = 0x8000_07D2;

// ---------------------------------------------------------------------------------------------
// ETW
// ---------------------------------------------------------------------------------------------
#[repr(C)]
pub struct WNODE_HEADER {
    pub BufferSize: u32,
    pub ProviderId: u32,
    pub HistoricalContext: u64,
    pub TimeStamp: i64,
    pub Guid: GUID,
    pub ClientContext: u32,
    pub Flags: u32,
}
#[repr(C)]
pub struct EVENT_TRACE_PROPERTIES {
    pub Wnode: WNODE_HEADER,
    pub BufferSize: u32,
    pub MinimumBuffers: u32,
    pub MaximumBuffers: u32,
    pub MaximumFileSize: u32,
    pub LogFileMode: u32,
    pub FlushTimer: u32,
    pub EnableFlags: u32,
    pub AgeLimit: i32,
    pub NumberOfBuffers: u32,
    pub FreeBuffers: u32,
    pub EventsLost: u32,
    pub BuffersWritten: u32,
    pub LogBuffersLost: u32,
    pub RealTimeBuffersLost: u32,
    pub LoggerThreadId: HANDLE,
    pub LogFileNameOffset: u32,
    pub LoggerNameOffset: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct EVENT_DESCRIPTOR {
    pub Id: u16,
    pub Version: u8,
    pub Channel: u8,
    pub Level: u8,
    pub Opcode: u8,
    pub Task: u16,
    pub Keyword: u64,
}
#[repr(C)]
pub struct EVENT_HEADER {
    pub Size: u16,
    pub HeaderType: u16,
    pub Flags: u16,
    pub EventProperty: u16,
    pub ThreadId: u32,
    pub ProcessId: u32,
    pub TimeStamp: i64,
    pub ProviderId: GUID,
    pub EventDescriptor: EVENT_DESCRIPTOR,
    pub ProcessorTime: u64,
    pub ActivityId: GUID,
}
#[repr(C)]
pub struct ETW_BUFFER_CONTEXT {
    pub ProcessorNumber: u8,
    pub Alignment: u8,
    pub LoggerId: u16,
}
#[repr(C)]
pub struct EVENT_RECORD {
    pub EventHeader: EVENT_HEADER,
    pub BufferContext: ETW_BUFFER_CONTEXT,
    pub ExtendedDataCount: u16,
    pub UserDataLength: u16,
    pub ExtendedData: *mut c_void,
    pub UserData: *const u8,
    pub UserContext: *mut c_void,
}
#[repr(C)]
pub struct EVENT_TRACE_HEADER_RAW {
    pub _data: [u8; 48],
}
#[repr(C)]
pub struct EVENT_TRACE_RAW {
    pub Header: EVENT_TRACE_HEADER_RAW,
    pub InstanceId: u32,
    pub ParentInstanceId: u32,
    pub ParentGuid: GUID,
    pub MofData: *mut c_void,
    pub MofLength: u32,
    pub ClientContext: u32,
}
#[repr(C)]
pub struct TRACE_LOGFILE_HEADER_RAW {
    pub _data: [u8; 280],
}
#[repr(C)]
pub struct EVENT_TRACE_LOGFILEW {
    pub LogFileName: PWSTR,
    pub LoggerName: PWSTR,
    pub CurrentTime: i64,
    pub BuffersRead: u32,
    pub ProcessTraceMode: u32,
    pub CurrentEvent: EVENT_TRACE_RAW,
    pub LogfileHeader: TRACE_LOGFILE_HEADER_RAW,
    pub BufferCallback: *mut c_void,
    pub BufferSize: u32,
    pub Filled: u32,
    pub EventsLost: u32,
    pub EventRecordCallback: Option<unsafe extern "system" fn(*mut EVENT_RECORD)>,
    pub IsKernelTrace: u32,
    pub Context: *mut c_void,
}

// ---------------------------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------------------------
pub const WM_CREATE: u32 = 0x0001;
pub const WM_DESTROY: u32 = 0x0002;
pub const WM_MOVE: u32 = 0x0003;
pub const WM_SIZE: u32 = 0x0005;
pub const WM_ACTIVATE: u32 = 0x0006;
pub const WM_SETFOCUS: u32 = 0x0007;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_PAINT: u32 = 0x000F;
pub const WM_CLOSE: u32 = 0x0010;
pub const WM_ERASEBKGND: u32 = 0x0014;
pub const WM_SHOWWINDOW: u32 = 0x0018;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_SETCURSOR: u32 = 0x0020;
pub const WM_GETMINMAXINFO: u32 = 0x0024;
pub const WM_SETFONT: u32 = 0x0030;
pub const WM_NCCALCSIZE: u32 = 0x0083;
pub const WM_NCHITTEST: u32 = 0x0084;
pub const WM_NCACTIVATE: u32 = 0x0086;
pub const WM_NCMOUSEMOVE: u32 = 0x00A0;
pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
pub const WM_NCLBUTTONUP: u32 = 0x00A2;
pub const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
pub const WM_NCRBUTTONUP: u32 = 0x00A5;
pub const WM_NCMOUSELEAVE: u32 = 0x02A2;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_KEYUP: u32 = 0x0101;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_SYSKEYDOWN: u32 = 0x0104;
pub const WM_COMMAND: u32 = 0x0111;
pub const WM_SYSCOMMAND: u32 = 0x0112;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_INITMENUPOPUP: u32 = 0x0117;
pub const WM_CTLCOLOREDIT: u32 = 0x0133;
pub const WM_CTLCOLORSTATIC: u32 = 0x0138;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_LBUTTONDBLCLK: u32 = 0x0203;
pub const WM_RBUTTONDOWN: u32 = 0x0204;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_MOUSEHWHEEL: u32 = 0x020E;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_MOUSELEAVE: u32 = 0x02A3;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_THEMECHANGED: u32 = 0x031A;
pub const WM_APP: u32 = 0x8000;
pub const WM_USER: u32 = 0x0400;

pub const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
pub const WS_TABSTOP: u32 = 0x0001_0000;
pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const ES_AUTOHSCROLL: u32 = 0x0080;
pub const ES_LEFT: u32 = 0;
pub const EM_SETCUEBANNER: u32 = 0x1501;
pub const EM_SETSEL: u32 = 0x00B1;
pub const EM_SETMARGINS: u32 = 0x00D3;

pub const CS_HREDRAW: u32 = 0x0002;
pub const CS_VREDRAW: u32 = 0x0001;
pub const CS_DBLCLKS: u32 = 0x0008;
pub const CW_USEDEFAULT: i32 = 0x8000_0000u32 as i32;
pub const SW_SHOW: i32 = 5;
pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_MAXIMIZE: i32 = 3;
pub const SW_MINIMIZE: i32 = 6;
pub const SW_RESTORE: i32 = 9;
pub const SWP_NOSIZE: u32 = 0x0001;
pub const SWP_NOMOVE: u32 = 0x0002;
pub const SWP_NOZORDER: u32 = 0x0004;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const SWP_FRAMECHANGED: u32 = 0x0020;
pub const HWND_TOPMOST: HWND = -1;
pub const HWND_NOTOPMOST: HWND = -2;
pub const IDC_ARROW: usize = 32512;
pub const IDC_SIZEWE: usize = 32644;
pub const IDC_HAND: usize = 32649;
pub const IDI_APPLICATION: usize = 32512;
pub const HTCLIENT: isize = 1;
pub const HTCAPTION: isize = 2;
pub const HTMINBUTTON: isize = 8;
pub const HTMAXBUTTON: isize = 9;
pub const HTLEFT: isize = 10;
pub const HTRIGHT: isize = 11;
pub const HTTOP: isize = 12;
pub const HTTOPLEFT: isize = 13;
pub const HTTOPRIGHT: isize = 14;
pub const HTBOTTOM: isize = 15;
pub const HTBOTTOMLEFT: isize = 16;
pub const HTBOTTOMRIGHT: isize = 17;
pub const HTCLOSE: isize = 20;
pub const SC_MINIMIZE: usize = 0xF020;
pub const SC_MAXIMIZE: usize = 0xF030;
pub const SC_RESTORE: usize = 0xF120;
pub const SC_CLOSE: usize = 0xF060;
pub const SC_KEYMENU: usize = 0xF100;
pub const TME_LEAVE: u32 = 0x0002;
pub const TME_NONCLIENT: u32 = 0x0010;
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
pub const VK_F1: u32 = 0x70;
pub const VK_F5: u32 = 0x74;
pub const MK_LBUTTON: usize = 0x0001;

pub const MF_STRING: u32 = 0;
pub const MF_GRAYED: u32 = 0x0001;
pub const MF_CHECKED: u32 = 0x0008;
pub const MF_POPUP: u32 = 0x0010;
pub const MF_SEPARATOR: u32 = 0x0800;
pub const MF_DEFAULT: u32 = 0x1000;
pub const MFT_RADIOCHECK: u32 = 0x0200;
pub const TPM_RETURNCMD: u32 = 0x0100;
pub const TPM_RIGHTBUTTON: u32 = 0x0002;
pub const TPM_LEFTALIGN: u32 = 0;
pub const TPM_TOPALIGN: u32 = 0;

pub const DT_LEFT: u32 = 0x0000;
pub const DT_CENTER: u32 = 0x0001;
pub const DT_RIGHT: u32 = 0x0002;
pub const DT_VCENTER: u32 = 0x0004;
pub const DT_BOTTOM: u32 = 0x0008;
pub const DT_WORDBREAK: u32 = 0x0010;
pub const DT_SINGLELINE: u32 = 0x0020;
pub const DT_NOCLIP: u32 = 0x0100;
pub const DT_CALCRECT: u32 = 0x0400;
pub const DT_NOPREFIX: u32 = 0x0800;
pub const DT_END_ELLIPSIS: u32 = 0x8000;
pub const DT_PATH_ELLIPSIS: u32 = 0x4000;
pub const DT_EDITCONTROL: u32 = 0x2000;

pub const TRANSPARENT: i32 = 1;
pub const DC_BRUSH: i32 = 18;
pub const DC_PEN: i32 = 19;
pub const NULL_PEN: i32 = 8;
pub const NULL_BRUSH: i32 = 5;
pub const SRCCOPY: u32 = 0x00CC_0020;
pub const PS_SOLID: u32 = 0;
pub const PS_DOT: u32 = 2;
pub const PS_GEOMETRIC: u32 = 0x0001_0000;
pub const PS_ENDCAP_FLAT: u32 = 0x0000_0200;
pub const PS_JOIN_MITER: u32 = 0x0000_2000;
pub const FW_NORMAL: i32 = 400;
pub const FW_SEMIBOLD: i32 = 600;
pub const FW_BOLD: i32 = 700;
pub const FW_LIGHT: i32 = 300;
pub const CLEARTYPE_QUALITY: u8 = 5;
pub const DI_NORMAL: u32 = 0x0003;
pub const DIB_RGB_COLORS: u32 = 0;
pub const COLOR_WINDOW: i32 = 5;
pub const MONITOR_DEFAULTTONEAREST: u32 = 2;
pub const AC_SRC_OVER: u8 = 0;

pub const PROCESS_TERMINATE: u32 = 0x0001;
pub const PROCESS_VM_READ: u32 = 0x0010;
pub const PROCESS_DUP_HANDLE: u32 = 0x0040;
pub const PROCESS_SET_INFORMATION: u32 = 0x0200;
pub const PROCESS_QUERY_INFORMATION: u32 = 0x0400;
pub const PROCESS_SUSPEND_RESUME: u32 = 0x0800;
pub const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
pub const SYNCHRONIZE: u32 = 0x0010_0000;
pub const DUPLICATE_SAME_ACCESS: u32 = 0x2;
pub const TOKEN_QUERY: u32 = 0x0008;
pub const TOKEN_ADJUST_PRIVILEGES: u32 = 0x0020;
pub const TH32CS_SNAPMODULE: u32 = 0x08;
pub const TH32CS_SNAPMODULE32: u32 = 0x10;
pub const GENERIC_READ: u32 = 0x8000_0000;
pub const GENERIC_WRITE: u32 = 0x4000_0000;
pub const FILE_SHARE_READ: u32 = 1;
pub const FILE_SHARE_WRITE: u32 = 2;
pub const FILE_SHARE_DELETE: u32 = 4;
pub const OPEN_EXISTING: u32 = 3;
pub const CREATE_ALWAYS: u32 = 2;
pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
pub const FILE_TYPE_DISK: u32 = 1;

pub const HKEY_CLASSES_ROOT: HKEY = 0x8000_0000u32 as i32 as isize;
pub const HKEY_CURRENT_USER: HKEY = 0x8000_0001u32 as i32 as isize;
pub const HKEY_LOCAL_MACHINE: HKEY = 0x8000_0002u32 as i32 as isize;
pub const KEY_READ: u32 = 0x20019;
pub const KEY_WRITE: u32 = 0x20006;
pub const KEY_WOW64_64KEY: u32 = 0x0100;
pub const KEY_WOW64_32KEY: u32 = 0x0200;
pub const REG_SZ: u32 = 1;
pub const REG_EXPAND_SZ: u32 = 2;
pub const REG_BINARY: u32 = 3;
pub const REG_DWORD: u32 = 4;
pub const REG_MULTI_SZ: u32 = 7;
pub const REG_QWORD: u32 = 11;
pub const RRF_RT_ANY: u32 = 0x0000_ffff;

pub const SC_MANAGER_CONNECT: u32 = 0x0001;
pub const SC_MANAGER_ENUMERATE_SERVICE: u32 = 0x0004;
pub const SERVICE_QUERY_CONFIG: u32 = 0x0001;
pub const SERVICE_QUERY_STATUS: u32 = 0x0004;
pub const SERVICE_START: u32 = 0x0010;
pub const SERVICE_STOP: u32 = 0x0020;
pub const SERVICE_CONTROL_STOP: u32 = 1;
pub const SERVICE_WIN32: u32 = 0x30;
pub const SERVICE_DRIVER: u32 = 0x0B;
pub const SERVICE_STATE_ALL: u32 = 3;
pub const SC_ENUM_PROCESS_INFO: u32 = 0;
pub const SERVICE_STOPPED: u32 = 1;
pub const SERVICE_START_PENDING: u32 = 2;
pub const SERVICE_STOP_PENDING: u32 = 3;
pub const SERVICE_RUNNING: u32 = 4;
pub const SERVICE_CONTINUE_PENDING: u32 = 5;
pub const SERVICE_PAUSE_PENDING: u32 = 6;
pub const SERVICE_PAUSED: u32 = 7;
pub const SC_STATUS_PROCESS_INFO: u32 = 0;

pub const SEE_MASK_INVOKEIDLIST: u32 = 0x0000_000C;
pub const SEE_MASK_NOCLOSEPROCESS: u32 = 0x0000_0040;
pub const SHGFI_ICON: u32 = 0x0000_0100;
pub const SHGFI_SMALLICON: u32 = 0x0000_0001;
pub const SHGFI_LARGEICON: u32 = 0;
pub const SHGFI_USEFILEATTRIBUTES: u32 = 0x0000_0010;
pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIF_MESSAGE: u32 = 1;
pub const NIF_ICON: u32 = 2;
pub const NIF_TIP: u32 = 4;
pub const NIF_SHOWTIP: u32 = 0x80;

pub const CF_UNICODETEXT: u32 = 13;
pub const GMEM_MOVEABLE: u32 = 0x0002;
pub const MB_OK: u32 = 0;
pub const MB_OKCANCEL: u32 = 1;
pub const MB_YESNO: u32 = 4;
pub const MB_ICONERROR: u32 = 0x10;
pub const MB_ICONWARNING: u32 = 0x30;
pub const MB_ICONINFORMATION: u32 = 0x40;
pub const MB_ICONQUESTION: u32 = 0x20;
pub const IDOK: i32 = 1;
pub const IDYES: i32 = 6;

pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
pub const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
pub const DWMWA_CAPTION_COLOR: u32 = 35;
pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
pub const DWMWA_CLOAKED: u32 = 14;
pub const GWL_STYLE: i32 = -16;
pub const GWL_EXSTYLE: i32 = -20;
pub const GW_OWNER: u32 = 4;
pub const WS_EX_TOOLWINDOW: u32 = 0x80;
pub const SM_CXSCREEN: i32 = 0;
pub const SM_CXFRAME: i32 = 32;
pub const SM_CYFRAME: i32 = 33;
pub const SM_CXPADDEDBORDER: i32 = 92;
pub const SM_CXICON: i32 = 11;
pub const SM_CXSMICON: i32 = 49;

pub const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC000_0004u32 as i32;
pub const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023u32 as i32;
pub const ERROR_SUCCESS: u32 = 0;
pub const ERROR_MORE_DATA: u32 = 234;
pub const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
pub const ERROR_ALREADY_EXISTS: u32 = 183;
pub const ERROR_ACCESS_DENIED: u32 = 5;

pub const EVENT_TRACE_REAL_TIME_MODE: u32 = 0x0000_0100;
pub const EVENT_TRACE_SYSTEM_LOGGER_MODE: u32 = 0x0200_0000;
pub const EVENT_TRACE_CONTROL_STOP: u32 = 1;
pub const WNODE_FLAG_TRACED_GUID: u32 = 0x0002_0000;
pub const PROCESS_TRACE_MODE_REAL_TIME: u32 = 0x0000_0100;
pub const PROCESS_TRACE_MODE_EVENT_RECORD: u32 = 0x1000_0000;
pub const EVENT_TRACE_FLAG_DISK_IO: u32 = 0x0000_0100;
pub const EVENT_TRACE_FLAG_DISK_FILE_IO: u32 = 0x0000_0200;
pub const EVENT_TRACE_FLAG_MEMORY_HARD_FAULTS: u32 = 0x0000_2000;
pub const EVENT_TRACE_FLAG_NETWORK_TCPIP: u32 = 0x0001_0000;
pub const EVENT_TRACE_FLAG_FILE_IO: u32 = 0x0200_0000;
pub const INVALID_PROCESSTRACE_HANDLE: u64 = u64::MAX;

// ---------------------------------------------------------------------------------------------
// DLL imports
// ---------------------------------------------------------------------------------------------
#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn GetModuleHandleW(name: PCWSTR) -> HINSTANCE;
    pub fn GetLastError() -> u32;
    pub fn CloseHandle(h: HANDLE) -> BOOL;
    pub fn OpenProcess(access: u32, inherit: BOOL, pid: u32) -> HANDLE;
    pub fn GetCurrentProcess() -> HANDLE;
    pub fn GetCurrentProcessId() -> u32;
    pub fn TerminateProcess(h: HANDLE, code: u32) -> BOOL;
    pub fn QueryFullProcessImageNameW(h: HANDLE, flags: u32, buf: PWSTR, size: *mut u32) -> BOOL;
    pub fn IsWow64Process2(h: HANDLE, process_machine: *mut u16, native_machine: *mut u16) -> BOOL;
    pub fn GetPriorityClass(h: HANDLE) -> u32;
    pub fn SetPriorityClass(h: HANDLE, class: u32) -> BOOL;
    pub fn GetProcessAffinityMask(h: HANDLE, pmask: *mut usize, smask: *mut usize) -> BOOL;
    pub fn SetProcessAffinityMask(h: HANDLE, mask: usize) -> BOOL;
    pub fn SetProcessInformation(h: HANDLE, class: u32, info: *const c_void, size: u32) -> BOOL;
    pub fn GetProcessInformation(h: HANDLE, class: u32, info: *mut c_void, size: u32) -> BOOL;
    pub fn GetTickCount64() -> u64;
    pub fn QueryPerformanceCounter(v: *mut i64) -> BOOL;
    pub fn QueryPerformanceFrequency(v: *mut i64) -> BOOL;
    pub fn GlobalMemoryStatusEx(m: *mut MEMORYSTATUSEX) -> BOOL;
    pub fn K32GetPerformanceInfo(p: *mut PERFORMANCE_INFORMATION, cb: u32) -> BOOL;
    pub fn GetPhysicallyInstalledSystemMemory(kb: *mut u64) -> BOOL;
    pub fn GetLogicalProcessorInformationEx(rel: u32, buf: *mut u8, len: *mut u32) -> BOOL;
    pub fn GetActiveProcessorCount(group: u16) -> u32;
    pub fn GetNativeSystemInfo(si: *mut SYSTEM_INFO);
    pub fn IsProcessorFeaturePresent(f: u32) -> BOOL;
    pub fn GetSystemFirmwareTable(sig: u32, id: u32, buf: *mut u8, size: u32) -> u32;
    pub fn GetLogicalDrives() -> u32;
    pub fn GetDiskFreeSpaceExW(root: PCWSTR, avail: *mut u64, total: *mut u64, free: *mut u64) -> BOOL;
    pub fn GetDriveTypeW(root: PCWSTR) -> u32;
    pub fn GetVolumeInformationW(root: PCWSTR, name: PWSTR, nsize: u32, serial: *mut u32, maxlen: *mut u32, flags: *mut u32, fs: PWSTR, fssize: u32) -> BOOL;
    pub fn QueryDosDeviceW(dev: PCWSTR, target: PWSTR, max: u32) -> u32;
    pub fn CreateFileW(name: PCWSTR, access: u32, share: u32, sa: *mut c_void, disp: u32, flags: u32, tmpl: HANDLE) -> HANDLE;
    pub fn WriteFile(h: HANDLE, buf: *const u8, n: u32, written: *mut u32, ov: *mut c_void) -> BOOL;
    pub fn DeviceIoControl(h: HANDLE, code: u32, inb: *const c_void, insz: u32, outb: *mut c_void, outsz: u32, ret: *mut u32, ov: *mut c_void) -> BOOL;
    pub fn GetFileType(h: HANDLE) -> u32;
    pub fn GetFinalPathNameByHandleW(h: HANDLE, buf: PWSTR, len: u32, flags: u32) -> u32;
    pub fn DuplicateHandle(sp: HANDLE, sh: HANDLE, tp: HANDLE, th: *mut HANDLE, access: u32, inherit: BOOL, opts: u32) -> BOOL;
    pub fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> HANDLE;
    pub fn Module32FirstW(snap: HANDLE, me: *mut MODULEENTRY32W) -> BOOL;
    pub fn Module32NextW(snap: HANDLE, me: *mut MODULEENTRY32W) -> BOOL;
    pub fn GetEnvironmentVariableW(name: PCWSTR, buf: PWSTR, size: u32) -> u32;
    pub fn ExpandEnvironmentStringsW(src: PCWSTR, dst: PWSTR, size: u32) -> u32;
    pub fn GetWindowsDirectoryW(buf: PWSTR, size: u32) -> u32;
    pub fn GetSystemTimeAsFileTime(ft: *mut FILETIME);
    pub fn FileTimeToLocalFileTime(ft: *const FILETIME, lft: *mut FILETIME) -> BOOL;
    pub fn GlobalAlloc(flags: u32, size: usize) -> isize;
    pub fn GlobalLock(h: isize) -> *mut c_void;
    pub fn GlobalUnlock(h: isize) -> BOOL;
    pub fn LoadLibraryW(name: PCWSTR) -> HINSTANCE;
    pub fn GetProcAddress(m: HINSTANCE, name: *const u8) -> *const c_void;
    pub fn Sleep(ms: u32);
    pub fn CreateEventW(sa: *mut c_void, manual: BOOL, initial: BOOL, name: PCWSTR) -> HANDLE;
    pub fn SetEvent(h: HANDLE) -> BOOL;
    pub fn WaitForSingleObject(h: HANDLE, ms: u32) -> u32;
    pub fn GetUserDefaultLocaleName(buf: PWSTR, len: i32) -> i32;
    pub fn GetComputerNameW(buf: PWSTR, size: *mut u32) -> BOOL;
    pub fn ProcessIdToSessionId(pid: u32, sid: *mut u32) -> BOOL;
    pub fn WTSGetActiveConsoleSessionId() -> u32;
    pub fn K32GetProcessMemoryInfo(h: HANDLE, pmc: *mut u8, cb: u32) -> BOOL;
    pub fn GetProcessHandleCount(h: HANDLE, count: *mut u32) -> BOOL;
    pub fn GetProcessTimes(h: HANDLE, c: *mut FILETIME, e: *mut FILETIME, k: *mut FILETIME, u: *mut FILETIME) -> BOOL;
    pub fn GetProcessIoCounters(h: HANDLE, io: *mut u64) -> BOOL;
    pub fn GetExitCodeProcess(h: HANDLE, code: *mut u32) -> BOOL;
    pub fn MulDiv(a: i32, b: i32, c: i32) -> i32;
}

#[link(name = "ntdll", kind = "raw-dylib")]
extern "system" {
    pub fn NtQuerySystemInformation(class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> NTSTATUS;
    pub fn NtQueryInformationProcess(h: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> NTSTATUS;
    pub fn NtQueryObject(h: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> NTSTATUS;
    pub fn NtSuspendProcess(h: HANDLE) -> NTSTATUS;
    pub fn NtResumeProcess(h: HANDLE) -> NTSTATUS;
    pub fn RtlGetVersion(info: *mut u32) -> NTSTATUS;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    pub fn RegisterClassExW(wc: *const WNDCLASSEXW) -> u16;
    pub fn CreateWindowExW(ex: u32, class: PCWSTR, title: PCWSTR, style: u32, x: i32, y: i32, w: i32, h: i32, parent: HWND, menu: HMENU, inst: HINSTANCE, param: *mut c_void) -> HWND;
    pub fn DestroyWindow(h: HWND) -> BOOL;
    pub fn DefWindowProcW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn GetMessageW(msg: *mut MSG, h: HWND, a: u32, b: u32) -> BOOL;
    pub fn TranslateMessage(msg: *const MSG) -> BOOL;
    pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
    pub fn PostQuitMessage(code: i32);
    pub fn PostMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> BOOL;
    pub fn SendMessageW(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
    pub fn ShowWindow(h: HWND, cmd: i32) -> BOOL;
    pub fn UpdateWindow(h: HWND) -> BOOL;
    pub fn InvalidateRect(h: HWND, r: *const RECT, erase: BOOL) -> BOOL;
    pub fn BeginPaint(h: HWND, ps: *mut PAINTSTRUCT) -> HDC;
    pub fn EndPaint(h: HWND, ps: *const PAINTSTRUCT) -> BOOL;
    pub fn GetDC(h: HWND) -> HDC;
    pub fn ReleaseDC(h: HWND, dc: HDC) -> i32;
    pub fn GetClientRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn GetWindowRect(h: HWND, r: *mut RECT) -> BOOL;
    pub fn SetWindowPos(h: HWND, after: HWND, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> BOOL;
    pub fn MoveWindow(h: HWND, x: i32, y: i32, w: i32, hgt: i32, repaint: BOOL) -> BOOL;
    pub fn GetWindowPlacement(h: HWND, wp: *mut WINDOWPLACEMENT) -> BOOL;
    pub fn SetWindowPlacement(h: HWND, wp: *const WINDOWPLACEMENT) -> BOOL;
    pub fn IsZoomed(h: HWND) -> BOOL;
    pub fn IsIconic(h: HWND) -> BOOL;
    pub fn IsWindowVisible(h: HWND) -> BOOL;
    pub fn IsHungAppWindow(h: HWND) -> BOOL;
    pub fn SetTimer(h: HWND, id: usize, ms: u32, f: *const c_void) -> usize;
    pub fn KillTimer(h: HWND, id: usize) -> BOOL;
    pub fn LoadCursorW(inst: HINSTANCE, name: usize) -> HCURSOR;
    pub fn RegisterWindowMessageW(s: PCWSTR) -> u32;
    pub fn ChangeWindowMessageFilterEx(h: HWND, m: u32, action: u32, status: *mut c_void) -> BOOL;
    pub fn LoadImageW(inst: HINSTANCE, name: usize, ty: u32, cx: i32, cy: i32, flags: u32) -> HANDLE;
    pub fn SetCursor(c: HCURSOR) -> HCURSOR;
    pub fn GetCursorPos(p: *mut POINT) -> BOOL;
    pub fn ScreenToClient(h: HWND, p: *mut POINT) -> BOOL;
    pub fn ClientToScreen(h: HWND, p: *mut POINT) -> BOOL;
    pub fn SetCapture(h: HWND) -> HWND;
    pub fn ReleaseCapture() -> BOOL;
    pub fn GetCapture() -> HWND;
    pub fn TrackMouseEvent(t: *mut TRACKMOUSEEVENT) -> BOOL;
    pub fn GetKeyState(vk: i32) -> i16;
    pub fn MessageBeep(t: u32) -> BOOL;
    pub fn SetFocus(h: HWND) -> HWND;
    pub fn GetFocus() -> HWND;
    pub fn FillRect(dc: HDC, r: *const RECT, b: HBRUSH) -> i32;
    pub fn DrawTextW(dc: HDC, s: PCWSTR, n: i32, r: *mut RECT, fmt: u32) -> i32;
    pub fn DrawIconEx(dc: HDC, x: i32, y: i32, icon: HICON, cx: i32, cy: i32, step: u32, br: HBRUSH, flags: u32) -> BOOL;
    pub fn DestroyIcon(i: HICON) -> BOOL;
    pub fn CreateIconIndirect(ii: *const ICONINFO) -> HICON;
    pub fn CreatePopupMenu() -> HMENU;
    pub fn AppendMenuW(m: HMENU, flags: u32, id: usize, s: PCWSTR) -> BOOL;
    pub fn TrackPopupMenu(m: HMENU, flags: u32, x: i32, y: i32, r: i32, h: HWND, rc: *const RECT) -> BOOL;
    pub fn DestroyMenu(m: HMENU) -> BOOL;
    pub fn MessageBoxW(h: HWND, text: PCWSTR, cap: PCWSTR, ty: u32) -> i32;
    pub fn EnumWindows(cb: unsafe extern "system" fn(HWND, LPARAM) -> BOOL, l: LPARAM) -> BOOL;
    pub fn GetWindowThreadProcessId(h: HWND, pid: *mut u32) -> u32;
    pub fn GetWindowTextW(h: HWND, s: PWSTR, n: i32) -> i32;
    pub fn GetWindowTextLengthW(h: HWND) -> i32;
    pub fn SetWindowTextW(h: HWND, s: PCWSTR) -> BOOL;
    pub fn GetWindow(h: HWND, cmd: u32) -> HWND;
    pub fn GetWindowLongPtrW(h: HWND, idx: i32) -> isize;
    pub fn SetWindowLongPtrW(h: HWND, idx: i32, v: isize) -> isize;
    pub fn SetForegroundWindow(h: HWND) -> BOOL;
    pub fn GetForegroundWindow() -> HWND;
    pub fn GetDpiForWindow(h: HWND) -> u32;
    pub fn GetSystemMetricsForDpi(idx: i32, dpi: u32) -> i32;
    pub fn GetSystemMetrics(idx: i32) -> i32;
    pub fn SetProcessDpiAwarenessContext(ctx: isize) -> BOOL;
    pub fn AdjustWindowRectExForDpi(r: *mut RECT, style: u32, menu: BOOL, ex: u32, dpi: u32) -> BOOL;
    pub fn MonitorFromWindow(h: HWND, flags: u32) -> isize;
    pub fn GetMonitorInfoW(m: isize, mi: *mut MONITORINFO) -> BOOL;
    pub fn OpenClipboard(h: HWND) -> BOOL;
    pub fn CloseClipboard() -> BOOL;
    pub fn EmptyClipboard() -> BOOL;
    pub fn SetClipboardData(fmt: u32, h: isize) -> HANDLE;
    pub fn GetGuiResources(h: HANDLE, flags: u32) -> u32;
    pub fn GetSysColor(idx: i32) -> u32;
    pub fn SystemParametersInfoW(action: u32, p: u32, pv: *mut c_void, wi: u32) -> BOOL;
    pub fn GetDoubleClickTime() -> u32;
    pub fn PrivateExtractIconsW(file: PCWSTR, idx: i32, cx: i32, cy: i32, icons: *mut HICON, ids: *mut u32, n: u32, flags: u32) -> u32;
    pub fn EnumDisplayDevicesW(dev: PCWSTR, n: u32, dd: *mut u8, flags: u32) -> BOOL;
    pub fn SetLayeredWindowAttributes(h: HWND, key: u32, alpha: u8, flags: u32) -> BOOL;
    pub fn RedrawWindow(h: HWND, r: *const RECT, rgn: HRGN, flags: u32) -> BOOL;
    pub fn WindowFromPoint(p: POINT) -> HWND;
    pub fn GetParent(h: HWND) -> HWND;
    pub fn EnableWindow(h: HWND, en: BOOL) -> BOOL;
    pub fn SetWindowRgn(h: HWND, rgn: HRGN, redraw: BOOL) -> i32;
    pub fn FindWindowW(cls: PCWSTR, name: PCWSTR) -> HWND;
    pub fn CallWindowProcW(prev: isize, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT;
}

#[link(name = "gdi32", kind = "raw-dylib")]
extern "system" {
    pub fn CreateCompatibleDC(dc: HDC) -> HDC;
    pub fn CreateCompatibleBitmap(dc: HDC, w: i32, h: i32) -> HBITMAP;
    pub fn CreateDIBSection(dc: HDC, bmi: *const BITMAPINFO, usage: u32, bits: *mut *mut c_void, sec: HANDLE, off: u32) -> HBITMAP;
    pub fn DeleteDC(dc: HDC) -> BOOL;
    pub fn DeleteObject(o: HGDIOBJ) -> BOOL;
    pub fn SelectObject(dc: HDC, o: HGDIOBJ) -> HGDIOBJ;
    pub fn GetStockObject(i: i32) -> HGDIOBJ;
    pub fn SetDCBrushColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn SetDCPenColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn SetTextColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn SetBkMode(dc: HDC, m: i32) -> i32;
    pub fn SetBkColor(dc: HDC, c: COLORREF) -> COLORREF;
    pub fn BitBlt(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, rop: u32) -> BOOL;
    pub fn PatBlt(dc: HDC, x: i32, y: i32, w: i32, h: i32, rop: u32) -> BOOL;
    pub fn CreateFontIndirectW(lf: *const LOGFONTW) -> HFONT;
    pub fn CreatePen(style: u32, w: i32, c: COLORREF) -> HPEN;
    pub fn ExtCreatePen(style: u32, w: u32, lb: *const u32, n: u32, st: *const u32) -> HPEN;
    pub fn MoveToEx(dc: HDC, x: i32, y: i32, old: *mut POINT) -> BOOL;
    pub fn LineTo(dc: HDC, x: i32, y: i32) -> BOOL;
    pub fn Polyline(dc: HDC, pts: *const POINT, n: i32) -> BOOL;
    pub fn Polygon(dc: HDC, pts: *const POINT, n: i32) -> BOOL;
    pub fn Rectangle(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> BOOL;
    pub fn RoundRect(dc: HDC, l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> BOOL;
    pub fn Ellipse(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> BOOL;
    pub fn GetTextExtentPoint32W(dc: HDC, s: PCWSTR, n: i32, sz: *mut SIZE) -> BOOL;
    pub fn GetTextMetricsW(dc: HDC, tm: *mut TEXTMETRICW) -> BOOL;
    pub fn IntersectClipRect(dc: HDC, l: i32, t: i32, r: i32, b: i32) -> i32;
    pub fn SelectClipRgn(dc: HDC, rgn: HRGN) -> i32;
    pub fn SaveDC(dc: HDC) -> i32;
    pub fn RestoreDC(dc: HDC, n: i32) -> BOOL;
    pub fn CreateRoundRectRgn(l: i32, t: i32, r: i32, b: i32, w: i32, h: i32) -> HRGN;
    pub fn ExtTextOutW(dc: HDC, x: i32, y: i32, opts: u32, r: *const RECT, s: PCWSTR, n: u32, dx: *const i32) -> BOOL;
    pub fn GdiFlush() -> BOOL;
    pub fn EnumFontFamiliesExW(dc: HDC, lf: *const LOGFONTW, cb: unsafe extern "system" fn(*const LOGFONTW, *const c_void, u32, LPARAM) -> i32, l: LPARAM, f: u32) -> i32;
    pub fn GetDIBits(dc: HDC, bm: HBITMAP, start: u32, lines: u32, bits: *mut c_void, bmi: *mut BITMAPINFO, usage: u32) -> i32;
}

#[link(name = "msimg32", kind = "raw-dylib")]
extern "system" {
    pub fn AlphaBlend(dst: HDC, x: i32, y: i32, w: i32, h: i32, src: HDC, sx: i32, sy: i32, sw: i32, sh: i32, bf: u32) -> BOOL;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    pub fn OpenProcessToken(p: HANDLE, access: u32, tok: *mut HANDLE) -> BOOL;
    pub fn GetTokenInformation(t: HANDLE, class: u32, buf: *mut c_void, len: u32, ret: *mut u32) -> BOOL;
    pub fn LookupAccountSidW(sys: PCWSTR, sid: *const c_void, name: PWSTR, nlen: *mut u32, dom: PWSTR, dlen: *mut u32, use_: *mut u32) -> BOOL;
    pub fn LookupPrivilegeValueW(sys: PCWSTR, name: PCWSTR, luid: *mut u64) -> BOOL;
    pub fn AdjustTokenPrivileges(t: HANDLE, disable: BOOL, new: *const c_void, len: u32, prev: *mut c_void, ret: *mut u32) -> BOOL;
    pub fn RegOpenKeyExW(k: HKEY, sub: PCWSTR, opts: u32, sam: u32, out: *mut HKEY) -> u32;
    pub fn RegCloseKey(k: HKEY) -> u32;
    pub fn RegQueryValueExW(k: HKEY, name: PCWSTR, res: *mut u32, ty: *mut u32, data: *mut u8, len: *mut u32) -> u32;
    pub fn RegEnumValueW(k: HKEY, idx: u32, name: PWSTR, nlen: *mut u32, res: *mut u32, ty: *mut u32, data: *mut u8, dlen: *mut u32) -> u32;
    pub fn RegEnumKeyExW(k: HKEY, idx: u32, name: PWSTR, nlen: *mut u32, res: *mut u32, cls: PWSTR, clen: *mut u32, ft: *mut FILETIME) -> u32;
    pub fn RegSetValueExW(k: HKEY, name: PCWSTR, res: u32, ty: u32, data: *const u8, len: u32) -> u32;
    pub fn RegCreateKeyExW(k: HKEY, sub: PCWSTR, res: u32, cls: PWSTR, opts: u32, sam: u32, sa: *mut c_void, out: *mut HKEY, disp: *mut u32) -> u32;
    pub fn OpenSCManagerW(machine: PCWSTR, db: PCWSTR, access: u32) -> HANDLE;
    pub fn OpenServiceW(scm: HANDLE, name: PCWSTR, access: u32) -> HANDLE;
    pub fn CloseServiceHandle(h: HANDLE) -> BOOL;
    pub fn EnumServicesStatusExW(scm: HANDLE, level: u32, ty: u32, state: u32, buf: *mut u8, size: u32, needed: *mut u32, count: *mut u32, resume: *mut u32, group: PCWSTR) -> BOOL;
    pub fn QueryServiceConfigW(svc: HANDLE, cfg: *mut u8, size: u32, needed: *mut u32) -> BOOL;
    pub fn QueryServiceStatusEx(svc: HANDLE, level: u32, buf: *mut u8, size: u32, needed: *mut u32) -> BOOL;
    pub fn StartServiceW(svc: HANDLE, argc: u32, argv: *const PCWSTR) -> BOOL;
    pub fn ControlService(svc: HANDLE, ctl: u32, st: *mut SERVICE_STATUS) -> BOOL;
    pub fn StartTraceW(h: *mut u64, name: PCWSTR, props: *mut EVENT_TRACE_PROPERTIES) -> u32;
    pub fn ControlTraceW(h: u64, name: PCWSTR, props: *mut EVENT_TRACE_PROPERTIES, code: u32) -> u32;
    pub fn OpenTraceW(lf: *mut EVENT_TRACE_LOGFILEW) -> u64;
    pub fn ProcessTrace(h: *const u64, n: u32, start: *const FILETIME, end: *const FILETIME) -> u32;
    pub fn CloseTrace(h: u64) -> u32;
    pub fn TraceSetInformation(h: u64, class: u32, info: *const c_void, len: u32) -> u32;
}

#[link(name = "shell32", kind = "raw-dylib")]
extern "system" {
    pub fn SHGetFileInfoW(path: PCWSTR, attr: u32, sfi: *mut SHFILEINFOW, cb: u32, flags: u32) -> usize;
    pub fn ShellExecuteW(h: HWND, op: PCWSTR, file: PCWSTR, params: PCWSTR, dir: PCWSTR, show: i32) -> HINSTANCE;
    pub fn ShellExecuteExW(info: *mut SHELLEXECUTEINFOW) -> BOOL;
    pub fn Shell_NotifyIconW(msg: u32, data: *mut NOTIFYICONDATAW) -> BOOL;
    pub fn IsUserAnAdmin() -> BOOL;
    pub fn CommandLineToArgvW(cmd: PCWSTR, argc: *mut i32) -> *mut PWSTR;
}

#[link(name = "version", kind = "raw-dylib")]
extern "system" {
    pub fn GetFileVersionInfoSizeW(file: PCWSTR, h: *mut u32) -> u32;
    pub fn GetFileVersionInfoW(file: PCWSTR, h: u32, len: u32, data: *mut c_void) -> BOOL;
    pub fn VerQueryValueW(block: *const c_void, sub: PCWSTR, buf: *mut *mut c_void, len: *mut u32) -> BOOL;
}

#[link(name = "iphlpapi", kind = "raw-dylib")]
extern "system" {
    pub fn GetIfTable2(table: *mut *mut MIB_IF_TABLE2) -> u32;
    pub fn GetUnicastIpAddressTable(family: u16, table: *mut *mut MIB_UNICASTIPADDRESS_TABLE) -> u32;
    pub fn FreeMibTable(p: *mut c_void);
    pub fn GetExtendedTcpTable(buf: *mut c_void, size: *mut u32, order: BOOL, af: u32, class: u32, res: u32) -> u32;
    pub fn GetExtendedUdpTable(buf: *mut c_void, size: *mut u32, order: BOOL, af: u32, class: u32, res: u32) -> u32;
}

#[link(name = "pdh", kind = "raw-dylib")]
extern "system" {
    pub fn PdhOpenQueryW(src: PCWSTR, user: usize, q: *mut isize) -> u32;
    pub fn PdhAddEnglishCounterW(q: isize, path: PCWSTR, user: usize, c: *mut isize) -> u32;
    pub fn PdhCollectQueryData(q: isize) -> u32;
    pub fn PdhGetFormattedCounterValue(c: isize, fmt: u32, ty: *mut u32, v: *mut PDH_FMT_COUNTERVALUE) -> u32;
    pub fn PdhGetFormattedCounterArrayW(c: isize, fmt: u32, size: *mut u32, count: *mut u32, items: *mut PDH_FMT_COUNTERVALUE_ITEM_W) -> u32;
    pub fn PdhCloseQuery(q: isize) -> u32;
}

#[link(name = "wtsapi32", kind = "raw-dylib")]
extern "system" {
    pub fn WTSEnumerateSessionsW(server: HANDLE, res: u32, ver: u32, info: *mut *mut WTS_SESSION_INFOW, count: *mut u32) -> BOOL;
    pub fn WTSQuerySessionInformationW(server: HANDLE, sid: u32, class: u32, buf: *mut PWSTR, len: *mut u32) -> BOOL;
    pub fn WTSFreeMemory(p: *mut c_void);
    pub fn WTSDisconnectSession(server: HANDLE, sid: u32, wait: BOOL) -> BOOL;
    pub fn WTSLogoffSession(server: HANDLE, sid: u32, wait: BOOL) -> BOOL;
    pub fn WTSSendMessageW(server: HANDLE, sid: u32, title: PCWSTR, tlen: u32, msg: PCWSTR, mlen: u32, style: u32, timeout: u32, resp: *mut u32, wait: BOOL) -> BOOL;
}

#[link(name = "dwmapi", kind = "raw-dylib")]
extern "system" {
    pub fn DwmSetWindowAttribute(h: HWND, attr: u32, v: *const c_void, sz: u32) -> i32;
    pub fn DwmGetWindowAttribute(h: HWND, attr: u32, v: *mut c_void, sz: u32) -> i32;
    pub fn DwmExtendFrameIntoClientArea(h: HWND, m: *const [i32; 4]) -> i32;
}

#[link(name = "dbghelp", kind = "raw-dylib")]
extern "system" {
    pub fn MiniDumpWriteDump(p: HANDLE, pid: u32, file: HANDLE, ty: u32, e: *const c_void, u: *const c_void, c: *const c_void) -> BOOL;
}

#[link(name = "comdlg32", kind = "raw-dylib")]
extern "system" {
    pub fn GetSaveFileNameW(ofn: *mut OPENFILENAMEW) -> BOOL;
}

#[link(name = "dxgi", kind = "raw-dylib")]
extern "system" {
    pub fn CreateDXGIFactory1(riid: *const GUID, f: *mut *mut c_void) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
extern "system" {
    pub fn CoInitializeEx(r: *mut c_void, flags: u32) -> i32;
}

// GDI+ flat API (antialiased graph rendering)
#[repr(C)]
pub struct GdiplusStartupInput {
    pub GdiplusVersion: u32,
    pub DebugEventCallback: *mut c_void,
    pub SuppressBackgroundThread: BOOL,
    pub SuppressExternalCodecs: BOOL,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GpPointF {
    pub x: f32,
    pub y: f32,
}
#[link(name = "gdiplus", kind = "raw-dylib")]
extern "system" {
    pub fn GdiplusStartup(token: *mut usize, input: *const GdiplusStartupInput, output: *mut c_void) -> i32;
    pub fn GdipCreateFromHDC(dc: HDC, g: *mut isize) -> i32;
    pub fn GdipDeleteGraphics(g: isize) -> i32;
    pub fn GdipSetSmoothingMode(g: isize, mode: i32) -> i32;
    pub fn GdipSetPixelOffsetMode(g: isize, mode: i32) -> i32;
    pub fn GdipCreatePen1(argb: u32, width: f32, unit: i32, pen: *mut isize) -> i32;
    pub fn GdipDeletePen(p: isize) -> i32;
    pub fn GdipSetPenDashStyle(p: isize, style: i32) -> i32;
    pub fn GdipSetPenLineJoin(p: isize, j: i32) -> i32;
    pub fn GdipCreateSolidFill(argb: u32, b: *mut isize) -> i32;
    pub fn GdipDeleteBrush(b: isize) -> i32;
    pub fn GdipDrawLines(g: isize, pen: isize, pts: *const GpPointF, n: i32) -> i32;
    pub fn GdipFillPolygon(g: isize, b: isize, pts: *const GpPointF, n: i32, fill: i32) -> i32;
    pub fn GdipFillPath(g: isize, b: isize, path: isize) -> i32;
    pub fn GdipDrawPath(g: isize, pen: isize, path: isize) -> i32;
    pub fn GdipCreatePath(fill: i32, path: *mut isize) -> i32;
    pub fn GdipDeletePath(path: isize) -> i32;
    pub fn GdipAddPathArc(path: isize, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    pub fn GdipClosePathFigure(path: isize) -> i32;
    pub fn GdipFillEllipse(g: isize, b: isize, x: f32, y: f32, w: f32, h: f32) -> i32;
    pub fn GdipSetClipRectI(g: isize, x: i32, y: i32, w: i32, h: i32, mode: i32) -> i32;
}

#[link(name = "uxtheme", kind = "raw-dylib")]
extern "system" {
    pub fn SetWindowTheme(h: HWND, app: PCWSTR, id: PCWSTR) -> i32;
}

pub const RT_GROUP_ICON: usize = 14;
pub const IMAGE_ICON: u32 = 1;
pub const LR_DEFAULTCOLOR: u32 = 0;
