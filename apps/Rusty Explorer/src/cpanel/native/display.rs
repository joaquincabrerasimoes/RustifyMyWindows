//! System > Display and its sub-pages: arrangement, modes, scale, HDR, brightness, night light,
//! color profiles, graphics preferences of apps, projecting to this PC.
//! A mode change is applied without saving it, and a worker thread takes it back unless the user
//! keeps it within 15 seconds: the timer isn't the window's, which may be on a black screen.
use super::*;
use crate::gfx;
use crate::popmenu::{track, Icon, PItem};
use crate::quick::winrt;
use core::ffi::c_void;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

mod autohdr;
mod layout;
mod targets;
use layout::Show;

pub fn page(key: &str, hwnd: HWND) -> Option<Box<dyn Native>> {
    say("");
    Some(match key {
        "PCSystemDisplay2" => Box::new(MainPage { d: Disp::new(hwnd), adapt: Load::new(hwnd, read_adaptive), light: Load::new(hwnd, read_lights), extra: Load::new(hwnd, read_extra), night: Load::new(hwnd, read_night) }),
        "PCSystemDisplayAdvancedDisplaySettings2" => Box::new(Advanced(Disp::new(hwnd))),
        "PCSystemDisplayAdvancedScaling2" => Box::new(Scaling),
        "PCSystemDisplayAdvancedColor2" => Box::new(HdrPage(Disp::new(hwnd), Load::new(hwnd, read_streaming))),
        "PCSystemDisplayBlueLight2" => Box::new(NightPage(Load::new(hwnd, read_night))),
        "PCSystemDisplayColorProfile" => Box::new(ColorPage { d: Disp::new(hwnd), c: Load::new(hwnd, read_color) }),
        "GpuPreference" | "GpuPreference2" => Box::new(GpuPage { g: Load::new(hwnd, read_gpu), apps: true }),
        "GpuDefaultGraphics" => Box::new(GpuPage { g: Load::new(hwnd, read_gpu), apps: false }),
        "ContinuumSetting" => Box::new(Projecting(Load::new(hwnd, read_projecting))),
        _ => return None,
    })
}

/// The changes under HKEY_LOCAL_MACHINE, and installing: `<what> <value>`.
pub fn elevated(args: &[String]) -> i32 {
    let (Some(what), Some(value)) = (args.first(), args.get(1)) else { return 2 };
    let n: u32 = value.parse().unwrap_or(u32::MAX);
    let set = |key: &str, name: &str, v: u32| set_dword(HKEY_LOCAL_MACHINE, key, name, v);
    let ok = match (what.as_str(), n) {
        ("hwsch", 1 | 2) => set(DRIVERS_KEY, "HwSchMode", n),
        ("discovery", 0..=2) => set(PLAYTO_KEY, "AutoEnabled", (n < 2) as u32) && set(MIRACAST_KEY, "NetworkQualificationEnabled", (n == 0) as u32),
        ("consent", 1 | 2) => set(MIRACAST_KEY, "ConsentToast", n),
        ("pin", 0..=2) => {
            // the names have spaces; "never" is the only choice with a second method
            let first = set(MIRACAST_KEY, "Primary Authorization Method", n + 1);
            reg_delete_value(HKEY_LOCAL_MACHINE, MIRACAST_KEY, "Tertiary Authorization Method");
            if n == 0 {
                first && set(MIRACAST_KEY, "Secondary Authorization Method", 2)
            } else {
                reg_delete_value(HKEY_LOCAL_MACHINE, MIRACAST_KEY, "Secondary Authorization Method");
                first
            }
        }
        ("plugged", 0 | 1) => set(MIRACAST_KEY, "EnabledOnACOnly", n),
        ("connect", _) => {
            use std::os::windows::process::CommandExt;
            let dism = expand_env("%WINDIR%\\System32\\dism.exe");
            let r = std::process::Command::new(dism).args(["/online", "/add-capability", "/capabilityname:App.WirelessDisplay.Connect~~~~0.0.1.0", "/norestart", "/quiet"]).creation_flags(0x0800_0000 /*CREATE_NO_WINDOW*/).status();
            // 3010: done, after a restart
            r.is_ok_and(|s| matches!(s.code(), Some(0 | 3010)))
        }
        // <0 or 1> <adapter, low> <adapter, high> <target>: a display that isn't part of the desktop
        ("special", 0 | 1) => {
            let v: Option<Vec<i64>> = args[2..].iter().map(|a| a.parse().ok()).collect();
            let Some([lo, hi, id]) = v.and_then(|v| <[i64; 3]>::try_from(v).ok()) else { return 2 };
            let (Ok(lo), Ok(hi), Ok(id)) = (u32::try_from(lo), i32::try_from(hi), u32::try_from(id)) else { return 2 };
            com_init();
            let r = targets::remove(Luid { lo, hi }, id, n == 1);
            if let Err(e) = &r {
                warn!("display settings: {e}");
            }
            r.is_ok()
        }
        ("profile", _) => unsafe { InstallColorProfileW(std::ptr::null(), wz(value).as_ptr()) != 0 },
        _ => return 2,
    };
    !ok as i32
}

const DRIVERS_KEY: &str = "SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers";
const PLAYTO_KEY: &str = "SOFTWARE\\Microsoft\\PlayToReceiver";
const MIRACAST_KEY: &str = "SOFTWARE\\Microsoft\\MiracastReceiver";
const DESKTOP_KEY: &str = "Control Panel\\Desktop";
const VIDEO_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\VideoSettings";
const GPU_KEY: &str = "Software\\Microsoft\\DirectX\\UserGpuPreferences";
const GPU_GLOBAL: &str = "DirectXUserGlobalSettings";

// ------------------------------------------------------------------ bindings
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Luid {
    lo: u32,
    hi: i32,
}
/// DISPLAYCONFIG_PATH_INFO (72 bytes)
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PathInfo {
    src: Luid,
    src_id: u32,
    src_mode: u32,
    src_flags: u32,
    dst: Luid,
    dst_id: u32,
    dst_mode: u32,
    tech: u32,
    rotation: u32,
    scaling: u32,
    rate: [u32; 2],
    scan: u32,
    available: BOOL,
    dst_flags: u32,
    flags: u32,
}
/// DISPLAYCONFIG_MODE_INFO (64 bytes); `u` is the source or target mode
#[repr(C, align(8))]
#[derive(Clone, Copy, Default)]
struct ModeInfo {
    kind: u32,
    id: u32,
    adapter: Luid,
    u: [u32; 12],
}
const _: () = assert!(std::mem::size_of::<PathInfo>() == 72 && std::mem::size_of::<ModeInfo>() == 64);
const PATH_ACTIVE: u32 = 1;
const NO_MODE: u32 = u32::MAX;

/// DISPLAYCONFIG_DEVICE_INFO_HEADER
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Head {
    kind: i32,
    size: u32,
    adapter: Luid,
    id: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Packet<T> {
    head: Head,
    v: T,
}
/// DISPLAYCONFIG_TARGET_DEVICE_NAME, after the header
#[repr(C)]
#[derive(Clone, Copy)]
struct TargetName {
    flags: u32,
    tech: u32,
    edid: [u16; 2],
    connector: u32,
    name: [u16; 64],
    path: [u16; 128],
}
/// DISPLAYCONFIG_TARGET_PREFERRED_MODE, after the header (the pad aligns the 64-bit pixel rate)
#[repr(C)]
#[derive(Clone, Copy)]
struct Preferred {
    w: u32,
    h: u32,
    _pad: u32,
    signal: [u32; 12],
}

/// DEVMODEW, as displays use it
#[repr(C)]
#[derive(Clone, Copy)]
struct DevMode {
    device: [u16; 32],
    spec: u16,
    driver: u16,
    size: u16,
    extra: u16,
    fields: u32,
    x: i32,
    y: i32,
    orientation: u32,
    fixed: u32,
    printer: [i16; 5],
    form: [u16; 32],
    log_pixels: u16,
    bits: u32,
    w: u32,
    h: u32,
    flags: u32,
    hz: u32,
    rest: [u32; 8],
}
const _: () = assert!(std::mem::size_of::<DevMode>() == 220);
#[repr(C)]
struct DisplayDevice {
    cb: u32,
    name: [u16; 32],
    string: [u16; 128],
    state: u32,
    id: [u16; 128],
    key: [u16; 128],
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(flags: u32, np: *mut u32, paths: *mut u8, nm: *mut u32, modes: *mut u8, topology: *mut u32) -> i32;
    fn SetDisplayConfig(np: u32, paths: *const PathInfo, nm: u32, modes: *const ModeInfo, flags: u32) -> i32;
    fn DisplayConfigGetDeviceInfo(p: *mut c_void) -> i32;
    fn DisplayConfigSetDeviceInfo(p: *const c_void) -> i32;
    fn ChangeDisplaySettingsExW(name: *const u16, dm: *const DevMode, hwnd: HWND, flags: u32, p: *mut c_void) -> i32;
    fn EnumDisplaySettingsExW(name: *const u16, i: u32, dm: *mut DevMode, flags: u32) -> BOOL;
    fn EnumDisplayDevicesW(name: *const u16, i: u32, dd: *mut DisplayDevice, flags: u32) -> BOOL;
    fn GetAutoRotationState(state: *mut i32) -> BOOL;
}
#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegSetKeyValueW(key: HKEY, sub: *const u16, name: *const u16, ty: u32, data: *const c_void, n: u32) -> i32;
}
#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    fn PowerGetActiveScheme(root: isize, active: *mut *mut GUID) -> u32;
    fn PowerSetActiveScheme(root: isize, scheme: *const GUID) -> u32;
    fn PowerReadDCValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerReadACValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerWriteACValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
    fn PowerWriteDCValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
}

/// Functions of DLLs that may be missing, found on the first call.
macro_rules! optional {
    ($dll:literal; $( fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty = $fail:expr; )*) => {
        $(
            #[allow(non_snake_case)]
            unsafe fn $name($($arg: $ty),*) -> $ret {
                static P: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
                let p = *P.get_or_init(|| dynproc($dll, concat!(stringify!($name), "\0").as_bytes()).map_or(0, |p| p as usize));
                if p == 0 {
                    return $fail;
                }
                let f: unsafe extern "system" fn($($ty),*) -> $ret = std::mem::transmute(p);
                f($($arg),*)
            }
        )*
    };
}
#[repr(C)]
struct PhysicalMonitor {
    h: HANDLE,
    desc: [u16; 128],
}
optional! {
    "dxva2.dll";
    fn GetNumberOfPhysicalMonitorsFromHMONITOR(m: HMONITOR, n: *mut u32) -> BOOL = 0;
    fn GetPhysicalMonitorsFromHMONITOR(m: HMONITOR, n: u32, out: *mut PhysicalMonitor) -> BOOL = 0;
    fn DestroyPhysicalMonitors(n: u32, a: *const PhysicalMonitor) -> BOOL = 0;
    fn GetMonitorBrightness(h: HANDLE, min: *mut u32, cur: *mut u32, max: *mut u32) -> BOOL = 0;
    fn SetMonitorBrightness(h: HANDLE, v: u32) -> BOOL = 0;
}
optional! {
    "mscms.dll";
    fn InstallColorProfileW(machine: *const u16, file: *const u16) -> BOOL = 0;
    fn WcsSetUsePerUserProfiles(device: *const u16, class: u32, on: BOOL) -> BOOL = 0;
    fn ColorProfileAddDisplayAssociation(scope: u32, name: *const u16, adapter: Luid, source: u32, default: BOOL, advanced: BOOL) -> HRESULT = -1;
    fn ColorProfileRemoveDisplayAssociation(scope: u32, name: *const u16, adapter: Luid, source: u32, advanced: BOOL) -> HRESULT = -1;
    fn ColorProfileSetDisplayDefaultAssociation(scope: u32, name: *const u16, ty: u32, sub: u32, adapter: Luid, source: u32) -> HRESULT = -1;
    fn ColorProfileGetDisplayList(scope: u32, adapter: Luid, source: u32, list: *mut *mut *mut u16, n: *mut u32) -> HRESULT = -1;
    fn ColorProfileGetDisplayDefault(scope: u32, adapter: Luid, source: u32, ty: u32, sub: u32, name: *mut *mut u16) -> HRESULT = -1;
    fn ColorProfileGetDisplayUserScope(adapter: Luid, source: u32, scope: *mut u32) -> HRESULT = -1;
}
optional! {
    "dxgi.dll";
    fn CreateDXGIFactory1(iid: *const GUID, out: *mut *mut c_void) -> HRESULT = -1;
}
optional! {
    "gdi32.dll";
    fn D3DKMTOpenAdapterFromLuid(p: *mut KmtOpen) -> i32 = -1;
    fn D3DKMTQueryAdapterInfo(p: *mut KmtQuery) -> i32 = -1;
    fn D3DKMTCloseAdapter(p: *const u32) -> i32 = -1;
}
optional! {
    "comdlg32.dll";
    fn GetOpenFileNameW(p: *mut OpenFileName) -> BOOL = 0;
}
#[repr(C)]
struct KmtOpen {
    luid: Luid,
    h: u32,
}
#[repr(C)]
struct KmtQuery {
    h: u32,
    kind: u32,
    data: *mut c_void,
    size: u32,
}
#[repr(C)]
struct OpenFileName {
    size: u32,
    owner: HWND,
    inst: isize,
    filter: *const u16,
    custom: *mut u16,
    max_custom: u32,
    index: u32,
    file: *mut u16,
    max_file: u32,
    title_buf: *mut u16,
    max_title: u32,
    dir: *const u16,
    title: *const u16,
    flags: u32,
    offsets: [u16; 2],
    ext: *const u16,
    data: isize,
    hook: isize,
    template: *const u16,
    reserved: *mut c_void,
    reserved2: u32,
    flags_ex: u32,
}

fn set_value(root: HKEY, key: &str, name: &str, ty: u32, data: &[u8]) -> bool {
    unsafe { RegSetKeyValueW(root, wz(key).as_ptr(), wz(name).as_ptr(), ty, data.as_ptr() as *const c_void, data.len() as u32) == 0 }
}
fn set_dword(root: HKEY, key: &str, name: &str, v: u32) -> bool {
    set_value(root, key, name, REG_DWORD, &v.to_le_bytes())
}

/// An open-file dialog for one kind of file.
fn pick_file(hwnd: HWND, title: &str, kind: &str, pattern: &str) -> Option<String> {
    let filter = wz(&format!("{kind}\0{pattern}\0"));
    let title = wz(title);
    let mut buf = vec![0u16; 2048];
    unsafe {
        let mut o: OpenFileName = zeroed();
        o.size = std::mem::size_of::<OpenFileName>() as u32;
        o.owner = hwnd;
        o.filter = filter.as_ptr();
        o.index = 1;
        o.file = buf.as_mut_ptr();
        o.max_file = buf.len() as u32;
        o.title = title.as_ptr();
        o.flags = 0x1000 | 0x800 | 0x8_0000 | 0x8 | 0x4; // file and path must exist, explorer style, keep the current folder, no read-only box
        (GetOpenFileNameW(&mut o) != 0).then(|| from_wz(&buf))
    }
}

// ------------------------------------------------------------------ errors
/// What went wrong with the last change; shown on top of the page.
static NOTE: Mutex<String> = Mutex::new(String::new());
fn say(s: &str) {
    if !s.is_empty() {
        warn!("display settings: {s}");
    }
    *NOTE.lock().unwrap_or_else(|e| e.into_inner()) = s.to_string();
}
fn draw_note(p: &mut Pen) {
    let s = NOTE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    p.para(&s, p.t.danger);
}
fn check(code: i32, what: &str) -> Result<(), String> {
    if code == 0 {
        Ok(())
    } else {
        Err(format!("{what} {}", error_text(code as u32)))
    }
}
/// Make a change on a thread, then `after` (load the page's data again).
fn run(hwnd: HWND, after: impl FnOnce() + Send + 'static, f: impl FnOnce() -> Result<(), String> + Send + 'static) {
    std::thread::spawn(move || {
        com_init();
        say(&f().err().unwrap_or_default());
        after();
        invalidate(hwnd);
    });
}
/// The same with administrator rights.
fn run_admin(hwnd: HWND, after: impl FnOnce() + Send + 'static, what: &'static str, value: String) {
    run(hwnd, after, move || if run_elevated("display", &[what, &value]) { Ok(()) } else { Err(tr!("The change wasn't made. It needs administrator rights.").into()) });
}

// ------------------------------------------------------------------ display configuration
const SDC_USE_DATABASE: u32 = 0xF;
const SDC_SUPPLIED: u32 = 0x20;
const SDC_APPLY: u32 = 0x80;
const SDC_SAVE: u32 = 0x200;
const SDC_ALLOW_CHANGES: u32 = 0x400;
const SDC_FORCE_ENUMERATION: u32 = 0x1000;

/// The active paths and modes, and the SetDisplayConfig flags that go with them.
#[derive(Clone)]
struct Config {
    paths: Vec<PathInfo>,
    modes: Vec<ModeInfo>,
    aware: u32,
}
fn query(flags: u32) -> Option<(Vec<PathInfo>, Vec<ModeInfo>)> {
    // the sizes can change between the two calls
    for _ in 0..4 {
        let (mut np, mut nm) = (0u32, 0u32);
        unsafe {
            if GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) != 0 {
                return None;
            }
            let mut paths = vec![PathInfo::default(); np.max(1) as usize];
            let mut modes = vec![ModeInfo::default(); nm.max(1) as usize];
            match QueryDisplayConfig(flags, &mut np, paths.as_mut_ptr() as *mut u8, &mut nm, modes.as_mut_ptr() as *mut u8, std::ptr::null_mut()) {
                0 => {
                    paths.truncate(np as usize);
                    modes.truncate(nm as usize);
                    return Some((paths, modes));
                }
                122 /*ERROR_INSUFFICIENT_BUFFER*/ => {}
                _ => return None,
            }
        }
    }
    None
}
impl Config {
    fn now() -> Option<Config> {
        // with virtual modes and refresh rates (Windows 11), with virtual modes, plain
        [(0x52, 0x2_8000), (0x12, 0x8000), (0x2, 0)].iter().find_map(|&(q, aware)| query(q).filter(|c| !c.0.is_empty()).map(|(paths, modes)| Config { paths, modes, aware }))
    }
    fn apply(&self, save: bool) -> Result<(), String> {
        let flags = SDC_APPLY | SDC_SUPPLIED | SDC_ALLOW_CHANGES | self.aware | if save { SDC_SAVE } else { 0 };
        check(unsafe { SetDisplayConfig(self.paths.len() as u32, self.paths.as_ptr(), self.modes.len() as u32, self.modes.as_ptr(), flags) }, tr!("Windows couldn't change the displays."))
    }
}
fn topology(flags: u32) -> Result<(), String> {
    check(unsafe { SetDisplayConfig(0, std::ptr::null(), 0, std::ptr::null(), SDC_APPLY | flags) }, tr!("Windows couldn't change the displays."))
}
/// Leave only this display on, in its best mode.
fn only(adapter: Luid, target: u32) -> Result<(), String> {
    let (all, _) = query(1 /*QDC_ALL_PATHS*/).ok_or(tr!("The displays couldn't be read."))?;
    // the path in use first, or any the adapter offers for it
    let mut v: Vec<PathInfo> = all.into_iter().filter(|p| p.dst == adapter && p.dst_id == target && p.available != 0).collect();
    v.sort_by_key(|p| p.flags & PATH_ACTIVE == 0);
    let mut p = *v.first().ok_or(tr!("This display is no longer connected."))?;
    p.flags = PATH_ACTIVE;
    (p.src_mode, p.dst_mode) = (NO_MODE, NO_MODE);
    (p.rotation, p.scaling, p.rate, p.scan) = (1, 128 /*preferred*/, [0, 0], 0);
    Config { paths: vec![p], modes: vec![], aware: 0 }.apply(false)
}
/// Move displays: (adapter, source id, x, y).
fn place(at: &[(Luid, u32, i32, i32)]) -> Result<(), String> {
    let mut c = Config::now().ok_or(tr!("The displays couldn't be read."))?;
    let source = |m: &ModeInfo| m.kind == 1;
    // by the place they had: displays with the same picture can have a source each
    let moves: Vec<_> = c.modes.iter().filter(|m| source(m)).filter_map(|m| at.iter().find(|a| a.0 == m.adapter && a.1 == m.id).map(|a| ([m.u[3], m.u[4]], a))).collect();
    let moves: Vec<_> = moves.into_iter().map(|(old, a)| (old, [a.2 as u32, a.3 as u32])).collect();
    for m in c.modes.iter_mut().filter(|m| source(m)) {
        if let Some(n) = moves.iter().find(|n| n.0 == [m.u[3], m.u[4]]) {
            [m.u[3], m.u[4]] = n.1;
        }
    }
    c.apply(true)
}

fn device_info<T: Copy>(kind: i32, adapter: Luid, id: u32) -> Option<T> {
    unsafe {
        let mut p: Packet<T> = zeroed();
        p.head = Head { kind, size: std::mem::size_of::<Packet<T>>() as u32, adapter, id };
        (DisplayConfigGetDeviceInfo(&mut p as *mut _ as *mut c_void) == 0).then_some(p.v)
    }
}
fn set_device_info<T: Copy>(kind: i32, adapter: Luid, id: u32, v: T) -> Result<(), String> {
    let p = Packet { head: Head { kind, size: std::mem::size_of::<Packet<T>>() as u32, adapter, id }, v };
    check(unsafe { DisplayConfigSetDeviceInfo(&p as *const _ as *const c_void) }, tr!("Windows didn't accept the change."))
}

/// Undocumented: the scale of a display, in steps of SCALES from the recommended one (lowest,
/// current, highest). Types -3 (get) and -4 (set), the ones Windows' Settings uses.
const GET_SCALE: i32 = -3;
const SET_SCALE: i32 = -4;
const SCALES: [u32; 12] = [100, 125, 150, 175, 200, 225, 250, 300, 350, 400, 450, 500];
/// Undocumented: brightness of SDR content on an HDR display (1000 = 80 nits); documented to read (type 11).
const SET_SDR_WHITE: i32 = -18;
/// Undocumented, found in what Windows' Settings calls: abilities of a monitor.
const GET_ABILITIES: i32 = -7;
/// Undocumented: brightness that follows the content (0 off, 1 always, 2 on battery).
const GET_CONTENT_LIGHT: i32 = -36;
const SET_CONTENT_LIGHT: i32 = -35;
/// Undocumented: Dolby Vision (1 off, 2 on).
const GET_DOLBY: i32 = -44;
const SET_DOLBY: i32 = -43;

#[derive(Clone, Copy, PartialEq)]
struct Mode {
    w: u32,
    h: u32,
    hz: u32,
}
#[derive(Clone, Copy, Default)]
struct Color {
    /// Windows 11 24H2 tells HDR and wide color apart.
    v2: bool,
    hdr_ok: bool,
    hdr: bool,
    wide_ok: bool,
    wide: bool,
    /// Drawn as HDR or wide color now.
    advanced: bool,
    encoding: u32,
    bits: u32,
}
/// A display (or several showing the same picture).
#[derive(Clone)]
struct Mon {
    adapter: Luid,
    source: u32,
    target_adapter: Luid,
    targets: Vec<u32>,
    /// `\\.\DISPLAY1`
    gdi: String,
    name: String,
    gpu: String,
    tech: u32,
    x: i32,
    y: i32,
    mode: Mode,
    bits: u32,
    orientation: u32,
    /// Every mode in the current orientation.
    modes: Vec<Mode>,
    best: Option<(u32, u32)>,
    /// Lowest, current and highest scale (index in SCALES), recommended.
    scale: Option<(usize, usize, usize, usize)>,
    color: Color,
    sdr_white: u32,
    /// Resolution and refresh rate of the signal.
    signal: Option<(u32, u32, f64)>,
    /// Dynamic refresh rate: on, off, or off because the rate now is too low for it. None when the
    /// display can't.
    dynamic: Option<Dynamic>,
    lowest_rate: f64,
    /// It can be taken off the desktop.
    removable: bool,
    /// Index in CONTENT_LIGHT.
    content_light: Option<u32>,
    dolby: Option<bool>,
    /// Device path, for adaptive color.
    path: String,
}
#[derive(Clone, Copy, PartialEq)]
enum Dynamic {
    On,
    Off,
    TooSlow,
}
impl Mon {
    fn internal(&self) -> bool {
        matches!(self.tech, 0x8000_0000 | 6 | 11 | 13)
    }
    fn main(&self) -> bool {
        self.x == 0 && self.y == 0
    }
    fn rect(&self) -> RECT {
        gfx::rcw(self.x, self.y, self.mode.w as i32, self.mode.h as i32)
    }
    fn sizes(&self) -> Vec<(u32, u32)> {
        let mut v: Vec<(u32, u32)> = self.modes.iter().map(|m| (m.w, m.h)).collect();
        v.sort_by_key(|&(w, h)| std::cmp::Reverse((w, h)));
        v.dedup();
        v
    }
    fn rates(&self, w: u32, h: u32) -> Vec<u32> {
        let mut v: Vec<u32> = self.modes.iter().filter(|m| m.w == w && m.h == h).map(|m| m.hz).collect();
        v.sort_by_key(|&h| std::cmp::Reverse(h));
        v.dedup();
        v
    }
    fn connection(&self) -> &'static str {
        match self.tech {
            0 => "VGA",
            4 => "DVI",
            5 => "HDMI",
            10 | 18 => "DisplayPort",
            15 => tr!("Wireless"),
            16 | 17 => tr!("Virtual"),
            _ if self.internal() => tr!("Built-in"),
            _ => tr!("Other"),
        }
    }
}
/// A connected display that is off.
#[derive(Clone)]
struct Idle {
    adapter: Luid,
    target: u32,
    name: String,
}
#[derive(Clone, Default)]
struct Data {
    mons: Vec<Mon>,
    idle: Vec<Idle>,
    /// Taken off the desktop.
    removed: Vec<Idle>,
}

fn dev_mode(name: &[u16], i: u32) -> Option<DevMode> {
    unsafe {
        let mut d: DevMode = zeroed();
        d.size = std::mem::size_of::<DevMode>() as u16;
        (EnumDisplaySettingsExW(name.as_ptr(), i, &mut d, 0) != 0).then_some(d)
    }
}
fn display_devices(name: Option<&str>) -> Vec<DisplayDevice> {
    let n = name.map(wz);
    (0..64)
        .map_while(|i| unsafe {
            let mut d: DisplayDevice = zeroed();
            d.cb = std::mem::size_of::<DisplayDevice>() as u32;
            (EnumDisplayDevicesW(n.as_ref().map_or(std::ptr::null(), |n| n.as_ptr()), i, &mut d, 0) != 0).then_some(d)
        })
        .collect()
}
fn target_name(adapter: Luid, target: u32) -> (String, u32) {
    let Some(t) = device_info::<TargetName>(2, adapter, target) else { return (tr!("Display").into(), u32::MAX) };
    let n = from_wz(&t.name).trim().to_string();
    let n = if !n.is_empty() {
        n
    } else if matches!(t.tech, 0x8000_0000 | 6 | 11 | 13) {
        tr!("Built-in display").into()
    } else {
        tr!("Generic display").into()
    };
    (n, t.tech)
}
fn read_color_of(adapter: Luid, target: u32) -> Color {
    // DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO_2: flags, encoding, bits, mode
    if let Some([f, encoding, bits, mode]) = device_info::<[u32; 4]>(15, adapter, target) {
        let b = |n: u32| f >> n & 1 != 0;
        return Color { v2: true, hdr_ok: b(4), hdr: b(5), wide_ok: b(6), wide: b(7), advanced: mode != 0, encoding, bits };
    }
    let Some([f, encoding, bits]) = device_info::<[u32; 3]>(9, adapter, target) else { return Color::default() };
    let b = |n: u32| f >> n & 1 != 0;
    // wide color alone (bit 2) isn't HDR; bit 3 = turned off by policy
    Color { v2: false, hdr_ok: b(0) && !b(2) && !b(3), hdr: b(1) && !b(2), wide_ok: false, wide: b(2), advanced: b(1), encoding, bits }
}
fn read_displays() -> Data {
    let Some(c) = Config::now() else { return Data::default() };
    let gpus = display_devices(None);
    let core = targets::read();
    let mut at: Vec<Option<(i32, i32)>> = vec![];
    let mut mons: Vec<Mon> = vec![];
    for p in c.paths.iter().filter(|p| p.flags & PATH_ACTIVE != 0) {
        let (name, tech) = target_name(p.dst, p.dst_id);
        let origin = c.origin(p);
        // the same picture: one source, or sources at the same place
        let same = mons.iter().zip(&at).position(|(m, o)| m.adapter == p.src && m.source == p.src_id || m.target_adapter == p.dst && o.is_some() && *o == origin);
        if let Some(m) = same.map(|i| &mut mons[i]) {
            m.targets.push(p.dst_id);
            m.name = format!("{} | {name}", m.name);
            continue;
        }
        let Some(gdi) = device_info::<[u16; 32]>(1, p.src, p.src_id) else { continue };
        let gdi = from_wz(&gdi);
        let wide = wz(&gdi);
        let Some(cur) = dev_mode(&wide, u32::MAX /*ENUM_CURRENT_SETTINGS*/) else { continue };
        let mut modes: Vec<Mode> = vec![];
        for d in (0..5000).map_while(|i| dev_mode(&wide, i)) {
            let m = Mode { w: d.w, h: d.h, hz: d.hz };
            if d.bits == cur.bits && d.w >= 640 && d.h >= 480 && !modes.contains(&m) {
                modes.push(m);
            }
        }
        let scale = device_info::<[i32; 3]>(GET_SCALE, p.src, p.src_id).and_then(|[lo, now, hi]| {
            let rec = usize::try_from(-lo).ok()?;
            let at = |v: i32| usize::try_from(rec as i32 + v).ok().filter(|&i| i < SCALES.len());
            Some((0, at(now.clamp(lo, hi.max(lo)))?, at(hi)?, at(0)?))
        });
        let signal = c.modes.iter().find(|m| m.kind == 2 && m.adapter == p.dst && m.id == p.dst_id).map(|m| (m.u[6], m.u[7], m.u[4] as f64 / m.u[5].max(1) as f64));
        // the preferred mode is that of the panel, not turned
        let best = device_info::<Preferred>(3, p.dst, p.dst_id).filter(|b| b.w > 0).map(|b| if cur.orientation % 2 == 1 { (b.h, b.w) } else { (b.w, b.h) });
        let info = core.iter().find(|t| t.adapter == p.dst && t.id == p.dst_id);
        let lowest = info.and_then(|t| t.lowest_rate);
        let real = c.modes.iter().find(|m| m.kind == 2 && m.adapter == p.dst && m.id == p.dst_id).map_or([0, 0], |m| [m.u[4], m.u[5]]);
        let dynamic = lowest.map(|l| match layout::calm_rate(real[0], real[1], l) {
            _ if layout::boosted(p) => Dynamic::On,
            Some(_) => Dynamic::Off,
            None => Dynamic::TooSlow,
        });
        // 924 bytes after the header; the places of the flags are the ones Settings reads
        let can = device_info::<[u32; 231]>(GET_ABILITIES, p.dst, p.dst_id);
        let has = |i: usize, bits: u32| can.is_some_and(|v| v[i] & bits != 0);
        at.push(origin);
        mons.push(Mon {
            dynamic,
            lowest_rate: lowest.unwrap_or(f64::MAX),
            removable: has(142, 0x80) && info.is_some_and(|t| t.usage == 0),
            content_light: has(221, 0x10).then(|| device_info::<u32>(GET_CONTENT_LIGHT, p.dst, p.dst_id)).flatten(),
            dolby: has(142, 0x240).then(|| device_info::<[u32; 2]>(GET_DOLBY, p.dst, p.dst_id)).flatten().map(|v| v[0] == 2),
            path: info.map(|t| t.path.clone()).unwrap_or_default(),
            adapter: p.src,
            source: p.src_id,
            target_adapter: p.dst,
            targets: vec![p.dst_id],
            gpu: gpus.iter().find(|g| from_wz(&g.name) == gdi).map(|g| from_wz(&g.string)).unwrap_or_default(),
            gdi,
            name,
            tech,
            x: cur.x,
            y: cur.y,
            mode: Mode { w: cur.w, h: cur.h, hz: cur.hz },
            bits: cur.bits,
            orientation: cur.orientation & 3,
            modes,
            best,
            scale,
            color: read_color_of(p.dst, p.dst_id),
            sdr_white: device_info::<u32>(11, p.dst, p.dst_id).unwrap_or(1000),
            signal,
        });
    }
    let number = |s: &str| s.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().unwrap_or(u32::MAX);
    mons.sort_by_key(|m| number(&m.gdi));
    let mut idle: Vec<Idle> = vec![];
    let special = |a: Luid, t: u32| core.iter().any(|c| c.adapter == a && c.id == t && c.usage != 0);
    for p in query(1).map(|q| q.0).unwrap_or_default() {
        let used = mons.iter().any(|m| m.target_adapter == p.dst && m.targets.contains(&p.dst_id)) || idle.iter().any(|i| i.adapter == p.dst && i.target == p.dst_id);
        if p.available != 0 && !used && !special(p.dst, p.dst_id) {
            idle.push(Idle { adapter: p.dst, target: p.dst_id, name: target_name(p.dst, p.dst_id).0 });
        }
    }
    let removed = core.iter().filter(|t| t.usage == 2 && t.connected).map(|t| Idle { adapter: t.adapter, target: t.id, name: target_name(t.adapter, t.id).0 }).collect();
    Data { mons, idle, removed }
}

/// Change the mode of a display, without saving it.
fn change_mode(gdi: &str, mode: Mode, orientation: Option<u32>) -> Result<(), String> {
    let name = wz(gdi);
    let mut d = dev_mode(&name, u32::MAX).ok_or(tr!("The display is no longer there."))?;
    d.fields = 0x8_0000 | 0x10_0000 | if mode.hz > 1 { 0x40_0000 } else { 0 }; // width, height, refresh rate
    (d.w, d.h, d.hz) = (mode.w, mode.h, mode.hz);
    if let Some(o) = orientation {
        d.fields |= 0x80;
        d.orientation = o;
    }
    let set = |flags: u32| unsafe { ChangeDisplaySettingsExW(name.as_ptr(), &d, 0, flags, std::ptr::null_mut()) };
    if set(2 /*CDS_TEST*/) != 0 || set(0) != 0 {
        return Err(tr!("The display doesn't accept this mode.").into());
    }
    Ok(())
}
fn set_hdr(m: &Mon, on: bool) -> Result<(), String> {
    // HDR alone where Windows has it, else all of advanced color
    let kind = if m.color.v2 { 16 } else { 10 };
    m.targets.iter().try_for_each(|&t| set_device_info(kind, m.target_adapter, t, on as u32))
}

// ------------------------------------------------------------------ keep or revert
static CHANGING: AtomicBool = AtomicBool::new(false);
const KEEP_SECS: i32 = 15;
const WM_CHANGED: u32 = WM_APP + 1;

/// Apply a change that may leave the screen black: it is undone unless the user keeps it. `undo`
/// None = put back the whole display configuration.
fn try_change(hwnd: HWND, after: impl FnOnce() + Send + 'static, undo: Option<Box<dyn FnOnce() + Send>>, apply: impl FnOnce() -> Result<(), String> + Send + 'static) {
    if CHANGING.swap(true, Ordering::SeqCst) {
        return;
    }
    say("");
    let (answer, answers) = channel::<bool>();
    let (done, finished) = channel::<()>();
    let dlg = Keep::open(hwnd, answer, finished);
    if dlg == 0 {
        CHANGING.store(false, Ordering::SeqCst);
        return say(tr!("The display wasn't changed: the window to confirm it couldn't be opened."));
    }
    std::thread::spawn(move || {
        com_init();
        let old = if undo.is_none() { Config::now() } else { None };
        let mut kept = false;
        let r = if undo.is_none() && old.is_none() { Err(tr!("The displays couldn't be read.").to_string()) } else { apply() };
        if r.is_ok() {
            unsafe { PostMessageW(dlg, WM_CHANGED, 1, 0) };
            // a little more than the window's own countdown; a closed window is a no
            kept = answers.recv_timeout(Duration::from_secs(KEEP_SECS as u64 + 1)).unwrap_or(false);
        }
        if kept {
            if let (Some(_), Some(c)) = (&old, Config::now()) {
                if let Err(e) = c.apply(true) {
                    say(&e);
                }
            }
        } else {
            match (undo, &old) {
                (Some(u), _) => u(),
                (None, Some(c)) => {
                    if c.apply(false).is_err() {
                        // nothing was saved: the saved configuration is the old one
                        let _ = topology(SDC_USE_DATABASE);
                    }
                }
                _ => {}
            }
        }
        if let Err(e) = r {
            say(&e);
        }
        CHANGING.store(false, Ordering::SeqCst);
        let _ = done.send(());
        unsafe { PostMessageW(dlg, WM_CHANGED, 0, 0) };
        after();
        invalidate(hwnd);
    });
}

/// "Keep these display settings?"
struct Keep {
    owner: HWND,
    answer: Option<Sender<bool>>,
    finished: Receiver<()>,
    left: i32,
    /// Button with the focus: 0 keep, 1 revert.
    focus: usize,
    bb: gfx::BackBuf,
    fonts: gfx::Fonts,
}
impl Keep {
    fn open(owner: HWND, answer: Sender<bool>, finished: Receiver<()>) -> HWND {
        static REG: std::sync::Once = std::sync::Once::new();
        REG.call_once(|| register_class::<Keep>("RE_KeepDisplay", 0, IDC_ARROW));
        let k = Keep { owner, answer: Some(answer), finished, left: KEEP_SECS, focus: 1, bb: Default::default(), fonts: gfx::Fonts::new(dpi_of(owner)) };
        create_window(k, "RE_KeepDisplay", tr!("Keep these display settings?"), WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW, 0, 0, 10, 10, owner)
    }
    /// In the middle of the owner's display, whose size and scale may be new.
    fn center(&mut self, hwnd: HWND) {
        let dpi = dpi_of(self.owner);
        if dpi != self.fonts.dpi {
            self.fonts = gfx::Fonts::new(dpi);
        }
        let r = monitor_info_of(self.owner).rcWork;
        let (w, h) = (gfx::sc(420, dpi).min(gfx::width(&r)), gfx::sc(170, dpi).min(gfx::height(&r)));
        unsafe { SetWindowPos(hwnd, HWND_TOPMOST, (r.left + r.right - w) / 2, (r.top + r.bottom - h) / 2, w, h, SWP_NOACTIVATE) };
        invalidate(hwnd);
    }
    fn buttons(&self, r: &RECT) -> [RECT; 2] {
        let s = |v| gfx::sc(v, self.fonts.dpi);
        let (y, w) = (r.bottom - s(50), (gfx::width(r) - s(48)) / 2);
        [gfx::rcw(s(20), y, w, s(32)), gfx::rcw(s(28) + w, y, w, s(32))]
    }
    fn reply(&mut self, hwnd: HWND, keep: bool) {
        if let Some(a) = self.answer.take() {
            let _ = a.send(keep);
            unsafe {
                KillTimer(hwnd, 1);
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}
impl Wnd for Keep {
    fn handle(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CHANGED if wp == 1 => {
                self.center(hwnd);
                unsafe {
                    ShowWindow(hwnd, SW_SHOW);
                    SetForegroundWindow(hwnd);
                    SetTimer(hwnd, 1, 1000, std::ptr::null());
                }
            }
            WM_CHANGED => {
                self.answer = None;
                unsafe { DestroyWindow(hwnd) };
            }
            WM_DISPLAYCHANGE => self.center(hwnd),
            WM_TIMER => {
                self.left -= 1;
                if self.left <= 0 {
                    self.reply(hwnd, false);
                }
                invalidate(hwnd);
            }
            WM_KEYDOWN => match wp as u32 {
                VK_ESCAPE => self.reply(hwnd, false),
                VK_RETURN | VK_SPACE => self.reply(hwnd, self.focus == 0),
                VK_TAB | VK_LEFT | VK_RIGHT => {
                    self.focus ^= 1;
                    invalidate(hwnd);
                }
                _ => return None,
            },
            WM_LBUTTONUP => {
                let b = self.buttons(&client_rect(hwnd));
                if let Some(i) = b.iter().position(|r| gfx::hit(r, x_of(lp), y_of(lp))) {
                    self.reply(hwnd, i == 0);
                }
            }
            WM_CLOSE => self.reply(hwnd, false),
            WM_DESTROY => {
                // the settings window closed under it: wait for the old mode, the process may be ending
                self.answer = None;
                let _ = self.finished.recv_timeout(Duration::from_secs(5));
            }
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, r| {
                    let (t, f) = (gfx::theme(), &self.fonts);
                    let s = |v| gfx::sc(v, f.dpi);
                    gfx::fill(dc, &r, t.surface);
                    gfx::frame(dc, &r, t.border);
                    gfx::label(dc, tr!("Keep these display settings?"), &gfx::rcw(s(20), s(16), r.right - s(40), s(28)), t.text, f.title);
                    let line = tn!(self.left, "Going back to the previous settings in {0} second.", "Going back to the previous settings in {0} seconds.", self.left.max(0));
                    gfx::text(dc, &line, &gfx::rcw(s(20), s(54), r.right - s(40), s(48)), t.dim, f.ui, DT_WORDBREAK);
                    for (i, (b, l)) in self.buttons(&r).iter().zip([tr!("Keep changes"), tr!("Revert")]).enumerate() {
                        let on = i == self.focus;
                        gfx::round_fill(dc, b, s(4), if on { t.accent } else { t.input });
                        gfx::round_frame(dc, b, s(4), t.border);
                        gfx::text(dc, l, b, if on { t.accent_text } else { t.text }, f.ui, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                    }
                });
                self.bb = bb;
            }
            _ => return None,
        }
        Some(0)
    }
}

// ------------------------------------------------------------------ identify
/// The number of a display, on it for a few seconds.
struct Badge {
    text: String,
    font: HFONT,
    bb: gfx::BackBuf,
}
impl Drop for Badge {
    fn drop(&mut self) {
        unsafe { DeleteObject(self.font) };
    }
}
impl Wnd for Badge {
    fn handle(&mut self, hwnd: HWND, msg: u32, _wp: WPARAM, _lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_TIMER => {
                unsafe { DestroyWindow(hwnd) };
            }
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => {
                let mut bb = std::mem::take(&mut self.bb);
                gfx::paint(hwnd, &mut bb, |dc, r| {
                    let t = gfx::theme();
                    gfx::fill(dc, &r, t.surface);
                    gfx::frame(dc, &r, t.border);
                    gfx::text(dc, &self.text, &r, t.text, self.font, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                });
                self.bb = bb;
            }
            _ => return None,
        }
        Some(0)
    }
}
fn identify(mons: &[Mon]) {
    static REG: std::sync::Once = std::sync::Once::new();
    REG.call_once(|| register_class::<Badge>("RE_DisplayNumber", 0, IDC_ARROW));
    for (i, m) in mons.iter().enumerate() {
        let side = (m.mode.w.min(m.mode.h) / 5) as i32;
        let b = Badge { text: format!("{}", i + 1), font: gfx::mkfont(side * 2 / 3, 600, "Segoe UI"), bb: Default::default() };
        let r = m.rect();
        let h = create_window(b, "RE_DisplayNumber", "", WS_POPUP, WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT, r.left + side / 4, r.bottom - side - side / 2, side, side, 0);
        if h != 0 {
            unsafe {
                ShowWindow(h, SW_SHOWNOACTIVATE);
                SetTimer(h, 1, 3000, std::ptr::null());
            }
        }
    }
}

// ------------------------------------------------------------------ arranging
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Left,
    Right,
    Above,
    Below,
}
/// Where the displays go when `sel` is put next to `by`; the ones in the way move further.
fn arrange(rects: &[RECT], sel: usize, by: usize, side: Side) -> Vec<(i32, i32)> {
    let mut v = rects.to_vec();
    let next_to = |r: &RECT, b: &RECT| {
        let (w, h) = (gfx::width(r), gfx::height(r));
        match side {
            Side::Left => gfx::rcw(b.left - w, b.top, w, h),
            Side::Right => gfx::rcw(b.right, b.top, w, h),
            Side::Above => gfx::rcw(b.left, b.top - h, w, h),
            Side::Below => gfx::rcw(b.left, b.bottom, w, h),
        }
    };
    v[sel] = next_to(&v[sel], &v[by]);
    let mut placed = vec![by, sel];
    let mut rest: Vec<usize> = (0..v.len()).filter(|i| !placed.contains(i)).collect();
    let far = |r: &RECT, b: &RECT| (((r.left + r.right) - (b.left + b.right)).abs() + ((r.top + r.bottom) - (b.top + b.bottom)).abs()) / 2;
    rest.sort_by_key(|&i| far(&rects[i], &rects[by]));
    for i in rest {
        // close the gap to the nearest one, if the moved display left one
        let gap = |r: &RECT, b: &RECT| {
            let d = |a0: i32, a1: i32, b0: i32, b1: i32| if a0 > b1 { b1 - a0 } else if a1 < b0 { b0 - a1 } else { 0 };
            (d(r.left, r.right, b.left, b.right), d(r.top, r.bottom, b.top, b.bottom))
        };
        let (dx, dy) = placed.iter().map(|&p| gap(&v[i], &v[p])).min_by_key(|(x, y)| x.abs() + y.abs()).unwrap_or_default();
        let mut r = gfx::rcw(v[i].left + dx, v[i].top + dy, gfx::width(&v[i]), gfx::height(&v[i]));
        // out of the way of the others
        while let Some(&p) = placed.iter().find(|&&p| gfx::intersects(&r, &v[p])) {
            let (w, h) = (gfx::width(&r), gfx::height(&r));
            r = match side {
                Side::Left => gfx::rcw(v[p].left - w, r.top, w, h),
                Side::Right => gfx::rcw(v[p].right, r.top, w, h),
                Side::Above => gfx::rcw(r.left, v[p].top - h, w, h),
                Side::Below => gfx::rcw(r.left, v[p].bottom, w, h),
            };
        }
        v[i] = r;
        placed.push(i);
    }
    v.iter().map(|r| (r.left, r.top)).collect()
}
/// Save the positions, with display `main` at the origin (that makes it the main one).
fn save_places(mons: &[Mon], at: &[(i32, i32)], main: usize) -> Result<(), String> {
    let (x0, y0) = at[main];
    place(&mons.iter().zip(at).map(|(m, p)| (m.adapter, m.source, p.0 - x0, p.1 - y0)).collect::<Vec<_>>())
}

// ------------------------------------------------------------------ the displays, for several pages
/// The display selected, on every page.
static SELECTED: AtomicUsize = AtomicUsize::new(0);

struct Disp {
    hwnd: HWND,
    data: Load<Data>,
    /// Size of the desktop when it was read: another one means the displays changed.
    seen: Cell<[i32; 5]>,
}
fn desktop_shape() -> [i32; 5] {
    // SM_X/Y/CX/CYVIRTUALSCREEN, SM_CMONITORS
    [76, 77, 78, 79, 80].map(|i| unsafe { GetSystemMetrics(i) })
}
fn again<T: Send + 'static>(l: &Load<T>, hwnd: HWND, f: fn() -> T) -> impl FnOnce() + Send + 'static {
    let l = Load(l.0.clone());
    move || l.again(hwnd, f)
}
impl Disp {
    fn new(hwnd: HWND) -> Disp {
        Disp { hwnd, data: Load::new(hwnd, read_displays), seen: Cell::new(desktop_shape()) }
    }
    fn after(&self) -> impl FnOnce() + Send + 'static {
        again(&self.data, self.hwnd, read_displays)
    }
    /// A copy: popups paint the page, which locks the data.
    fn copy(&self) -> Option<(Data, usize)> {
        let d = self.data.get().clone()?;
        if d.mons.is_empty() {
            return None;
        }
        let i = SELECTED.load(Ordering::Relaxed).min(d.mons.len() - 1);
        Some((d, i))
    }
    /// For drawing; says so when there is nothing yet, and reads again when the displays changed.
    fn shown(&self, p: &mut Pen) -> Option<(Data, usize)> {
        let now = desktop_shape();
        if self.seen.replace(now) != now {
            self.data.again(self.hwnd, read_displays);
        }
        draw_note(p);
        let r = self.copy();
        if r.is_none() {
            let none = self.data.get().is_some();
            p.para(if none { tr!("The displays can't be read in this session.") } else { tr!("Loading...") }, p.t.dim);
        }
        r
    }
    fn select_row(&self, p: &mut Pen, d: &Data, i: usize) {
        if d.mons.len() > 1 {
            p.native_row(tr!("Select a display to view or change its settings"), "", 0, Ctl::Combo(label(d, i)), true, SELECT);
        }
    }
    fn select(&self, hwnd: HWND, x: i32, y: i32) {
        let Some((d, i)) = self.copy() else { return };
        let v: Vec<String> = (0..d.mons.len()).map(|i| label(&d, i)).collect();
        if let Some(i) = choose(hwnd, x, y, &v, Some(i)) {
            SELECTED.store(i, Ordering::Relaxed);
        }
    }
}
fn label(d: &Data, i: usize) -> String {
    tf!("Display {0}: {1}", i + 1, d.mons[i].name)
}

const SELECT: u32 = 1;
const IDENTIFY: u32 = 2;
const MOVE: u32 = 3;
const MULTI: u32 = 4;
const MAIN: u32 = 5;
const REMEMBER: u32 = 6;
const MINIMIZE: u32 = 7;
const EASE: u32 = 8;
const DETECT: u32 = 9;
const BRIGHT: u32 = 10;
const AUTO_BRIGHT: u32 = 11;
const NIGHT: u32 = 12;
const HDR: u32 = 13;
const SCALE: u32 = 14;
const SIZE: u32 = 15;
const TURN: u32 = 16;
const LOCK: u32 = 17;
const RATE: u32 = 18;
const WIDE: u32 = 19;
const SDR: u32 = 20;
const DYNAMIC: u32 = 21;
const REMOVE: u32 = 22;
const CONTENT: u32 = 23;
const ADAPTIVE: u32 = 24;
const ADAPTIVE_STRENGTH: u32 = 25;
const STEREO: u32 = 26;
const DOLBY: u32 = 27;
const MONITOR: u32 = 1000;
/// What each connected display shows, on the main page.
const SHOWS: u32 = 2000;
/// Displays taken off the desktop, on the advanced page.
const REMOVED: u32 = 3000;
const CONTENT_LIGHT: [&str; 3] = ["Off", "Always", "On battery only"];

fn rate_row(p: &mut Pen, m: &Mon) {
    // with a dynamic rate the desktop's is the lower one
    let hz = m.signal.filter(|_| m.dynamic == Some(Dynamic::On)).map_or(m.mode.hz, |s| s.2.round() as u32);
    p.native_row(tr!("Refresh rate"), tr!("A higher rate gives smoother motion, but uses more power"), 0, Ctl::Combo(format!("{hz} Hz")), true, RATE);
    if let Some(d) = m.dynamic {
        let desc = if d == Dynamic::TooSlow { tr!("Not available with this refresh rate. Choose a higher one.") } else { tr!("Windows goes up to the rate above when it helps, and stays lower the rest of the time to save power") };
        p.native_row(tr!("Dynamic refresh rate"), desc, 1, Ctl::Switch(d == Dynamic::On), d != Dynamic::TooSlow, DYNAMIC);
    }
}
fn toggle_dynamic(d: &Disp, hwnd: HWND) {
    let Some((data, i)) = d.copy() else { return };
    let m = data.mons[i].clone();
    let on = match m.dynamic {
        Some(Dynamic::On) => false,
        Some(Dynamic::Off) => true,
        _ => return,
    };
    try_change(hwnd, d.after(), None, move || {
        let mut c = Config::now().ok_or(tr!("The displays couldn't be read."))?;
        for &t in &m.targets {
            layout::boost(&mut c, (m.target_adapter, t), on, m.lowest_rate).ok_or(tr!("This display can't change its refresh rate by itself in this mode."))?;
        }
        c.apply(false)
    });
}
/// Take a display off the desktop or give it back, with administrator rights.
fn set_removed(d: &Disp, hwnd: HWND, adapter: Luid, target: u32, on: bool) {
    run(hwnd, d.after(), move || {
        if run_elevated("display", &["special", if on { "1" } else { "0" }, &adapter.lo.to_string(), &adapter.hi.to_string(), &target.to_string()]) {
            Ok(())
        } else {
            Err(tr!("The display wasn't changed. It needs administrator rights.").into())
        }
    });
}
fn choose_rate(d: &Disp, hwnd: HWND, x: i32, y: i32) {
    let Some((data, i)) = d.copy() else { return };
    let m = &data.mons[i];
    let rates = m.rates(m.mode.w, m.mode.h);
    let names: Vec<String> = rates.iter().map(|r| format!("{r} Hz")).collect();
    let cur = rates.iter().position(|&r| r == m.mode.hz);
    if let Some(n) = choose(hwnd, x, y, &names, cur).filter(|&n| Some(n) != cur) {
        let (gdi, mode) = (m.gdi.clone(), Mode { hz: rates[n], ..m.mode });
        try_change(hwnd, d.after(), None, move || change_mode(&gdi, mode, None));
    }
}
fn toggle_hdr(d: &Disp, hwnd: HWND) {
    let Some((data, i)) = d.copy() else { return };
    let (m, on) = (data.mons[i].clone(), !data.mons[i].color.hdr);
    let old = m.clone();
    let undo = move || {
        if let Err(e) = set_hdr(&old, !on) {
            say(&e);
        }
    };
    try_change(hwnd, d.after(), Some(Box::new(undo)), move || set_hdr(&m, on));
}

// ------------------------------------------------------------------ brightness
#[derive(Clone, Copy, PartialEq)]
enum Light {
    /// Built-in panel: the backlight driver.
    Panel,
    /// Monitor that takes commands over its cable (DDC/CI).
    Ddc,
}
fn panel<R>(f: impl FnOnce(HANDLE) -> Option<R>) -> Option<R> {
    unsafe {
        let h = CreateFileW(wz("\\\\.\\LCD").as_ptr(), 0xC000_0000, 3, std::ptr::null_mut(), 3 /*OPEN_EXISTING*/, 0, 0);
        if h == -1 || h == 0 {
            return None;
        }
        let r = f(h);
        CloseHandle(h);
        r
    }
}
/// DISPLAY_BRIGHTNESS: which power source counts (1 = AC, 2 = battery), its two levels.
fn panel_level(h: HANDLE) -> Option<[u8; 3]> {
    let (mut b, mut n) = ([0u8; 3], 0u32);
    unsafe { DeviceIoControl(h, 0x23_0498 /*IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS*/, std::ptr::null(), 0, b.as_mut_ptr() as *mut c_void, 3, &mut n, std::ptr::null_mut()) != 0 && n >= 3 }.then_some(b)
}
fn ddc<R>(m: &Mon, f: impl FnOnce(&PhysicalMonitor) -> Option<R>) -> Option<R> {
    unsafe {
        let r = m.rect();
        let h = MonitorFromPoint(POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 }, MONITOR_DEFAULTTONEAREST);
        let mut n = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(h, &mut n) == 0 || n == 0 || n > 8 {
            return None;
        }
        let mut v: Vec<PhysicalMonitor> = (0..n).map(|_| zeroed()).collect();
        if GetPhysicalMonitorsFromHMONITOR(h, n, v.as_mut_ptr()) == 0 {
            return None;
        }
        let r = f(&v[0]);
        DestroyPhysicalMonitors(n, v.as_ptr());
        r
    }
}
fn ddc_range(p: &PhysicalMonitor) -> Option<(u32, u32, u32)> {
    let (mut lo, mut cur, mut hi) = (0u32, 0u32, 0u32);
    (unsafe { GetMonitorBrightness(p.h, &mut lo, &mut cur, &mut hi) } != 0 && hi > lo).then_some((lo, cur, hi))
}
/// Brightness of each display (percent) that can change it. Slow over DDC.
fn read_lights() -> Vec<(String, Light, u32)> {
    let d = read_displays();
    d.mons
        .iter()
        .filter_map(|m| {
            let of_panel = || panel(panel_level).map(|b| (Light::Panel, if b[0] == 2 { b[2] } else { b[1] } as u32));
            let r = if m.internal() { of_panel() } else { None };
            let (k, v) = r.or_else(|| ddc(m, ddc_range).map(|(lo, cur, hi)| (Light::Ddc, cur.saturating_sub(lo) * 100 / (hi - lo))))?;
            Some((m.gdi.clone(), k, v.min(100)))
        })
        .collect()
}
fn set_light(m: &Mon, kind: Light, pct: u32) -> bool {
    match kind {
        Light::Panel => panel(|h| {
            let now = panel_level(h)?;
            let (mut levels, mut n) = ([0u8; 256], 0u32);
            // the panel has its own steps: take the nearest
            unsafe { DeviceIoControl(h, 0x23_0494 /*IOCTL_VIDEO_QUERY_SUPPORTED_BRIGHTNESS*/, std::ptr::null(), 0, levels.as_mut_ptr() as *mut c_void, 256, &mut n, std::ptr::null_mut()) };
            let v = levels[..(n as usize).min(256)].iter().copied().min_by_key(|&l| (l as i32 - pct as i32).abs()).unwrap_or(pct as u8);
            let policy = if now[0] == 2 { 2 } else { 1 };
            let b = [policy, if policy == 1 { v } else { now[1] }, if policy == 2 { v } else { now[2] }];
            (unsafe { DeviceIoControl(h, 0x23_049C /*IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS*/, b.as_ptr() as *const c_void, 3, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut()) } != 0).then_some(())
        })
        .is_some(),
        Light::Ddc => ddc(m, |p| {
            let (lo, _, hi) = ddc_range(p)?;
            (unsafe { SetMonitorBrightness(p.h, lo + (hi - lo) * pct / 100) } != 0).then_some(())
        })
        .is_some(),
    }
}

// ------------------------------------------------------------------ main page
/// Settings of the whole PC on the main page.
#[derive(Clone, Copy, Default)]
struct Extra {
    remember: bool,
    minimize: bool,
    /// None: this Windows doesn't have it.
    ease: Option<bool>,
    /// Rotation lock; None without a sensor.
    locked: Option<bool>,
    /// None without a light sensor.
    auto_bright: Option<bool>,
    /// None when no display can show stereoscopic 3D.
    stereo: Option<bool>,
}
/// Adaptive color of each display (by GDI name) that has it, with its device path.
fn read_adaptive() -> Vec<(String, String, targets::Adaptive)> {
    read_displays().mons.into_iter().filter_map(|m| targets::adaptive(&m.path).map(|a| (m.gdi, m.path, a))).collect()
}
/// The numbers Windows' own Settings uses, in no header: what happens to windows when a monitor
/// goes or comes back (both inverted: 1 = leave them), the pointer crossing uneven edges.
const SPI_MINIMIZE: u32 = 0x202A;
const SPI_REMEMBER: u32 = 0x202E;
const SPI_EASE: u32 = 0x2032;
fn spi(action: u32) -> Option<bool> {
    let mut v: BOOL = 0;
    (unsafe { SystemParametersInfoW(action, 0, &mut v as *mut _ as *mut c_void, 0) } != 0).then_some(v != 0)
}
/// The setter is the next number; the value goes in the pointer.
fn set_spi(action: u32, v: bool) -> Result<(), String> {
    if unsafe { SystemParametersInfoW(action + 1, 0, v as usize as *mut c_void, 3 /*save, tell the others*/) } != 0 {
        Ok(())
    } else {
        Err(tr!("Windows didn't accept the change.").into())
    }
}
const SUB_VIDEO: GUID = guid(0x7516b95f, 0xf776, 0x4464, [0x8c, 0x53, 0x06, 0x16, 0x7f, 0x40, 0xcc, 0x99]);
const ADAPTIVE_BRIGHTNESS: GUID = guid(0xfbd9aa66, 0x9553, 0x4097, [0xba, 0x44, 0xed, 0x6e, 0x9d, 0x65, 0xea, 0xb8]);
fn scheme() -> Option<GUID> {
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(0, &mut p) != 0 || p.is_null() {
            return None;
        }
        let g = *p;
        LocalFree(p as isize);
        Some(g)
    }
}
fn light_sensor() -> bool {
    // ILightSensorStatics::GetDefault
    winrt::factory("Windows.Devices.Sensors.LightSensor", &winrt::iid("45db8c84-c3a8-471e-9a53-6457fad87c0e")).and_then(|f| winrt::get_obj(&f, 6)).is_some()
}
fn read_extra() -> Extra {
    let mut rot = 0i32;
    // AR_DISABLED 1; not possible with AR_NOSENSOR 0x10, AR_NOT_SUPPORTED 0x20
    let ok = unsafe { GetAutoRotationState(&mut rot) } != 0 && rot & 0x30 == 0;
    let auto_bright = light_sensor().then(scheme).flatten().map(|g| {
        let mut v = 0u32;
        unsafe { PowerReadACValueIndex(0, &g, &SUB_VIDEO, &ADAPTIVE_BRIGHTNESS, &mut v) == 0 && v != 0 }
    });
    Extra { remember: !spi(SPI_REMEMBER).unwrap_or(false), minimize: !spi(SPI_MINIMIZE).unwrap_or(false), ease: spi(SPI_EASE), locked: ok.then_some(rot & 1 != 0), auto_bright, stereo: targets::stereo() }
}

struct MainPage {
    d: Disp,
    adapt: Load<Vec<(String, String, targets::Adaptive)>>,
    light: Load<Vec<(String, Light, u32)>>,
    extra: Load<Extra>,
    night: Load<Night>,
}
const TURNS: [&str; 4] = ["Landscape", "Portrait", "Landscape (flipped)", "Portrait (flipped)"];

impl MainPage {
    fn draw_map(&self, p: &mut Pen, d: &Data, sel: usize) {
        let area = gfx::rcw(p.x, p.y, p.w, p.s(210));
        p.card(&area, false);
        let v: Vec<RECT> = d.mons.iter().map(|m| m.rect()).collect();
        let (l, t) = (v.iter().map(|r| r.left).min().unwrap_or(0), v.iter().map(|r| r.top).min().unwrap_or(0));
        let (r, b) = (v.iter().map(|r| r.right).max().unwrap_or(1), v.iter().map(|r| r.bottom).max().unwrap_or(1));
        let k = ((gfx::width(&area) - p.s(48)) as f64 / (r - l).max(1) as f64).min((gfx::height(&area) - p.s(48)) as f64 / (b - t).max(1) as f64);
        let (x0, y0) = ((area.left + area.right) as f64 / 2.0 - (l + r) as f64 / 2.0 * k, (area.top + area.bottom) as f64 / 2.0 - (t + b) as f64 / 2.0 * k);
        let at = |v: i32, o: f64| (v as f64 * k + o).round() as i32;
        for (i, m) in v.iter().enumerate() {
            let r = gfx::inflate(&gfx::rc(at(m.left, x0), at(m.top, y0), at(m.right, x0), at(m.bottom, y0)), -p.s(2), -p.s(2));
            let hot = Hot::Native(MONITOR + i as u32, false);
            let on = i == sel;
            gfx::round_fill(p.dc, &r, p.s(5), if on { p.t.accent } else if p.hover.as_ref() == Some(&hot) { p.t.press } else { p.t.input });
            gfx::round_frame(p.dc, &r, p.s(5), p.t.border);
            let n = if d.mons[i].targets.len() > 1 { "1|2".to_string() } else { format!("{}", i + 1) };
            gfx::text(p.dc, &n, &r, if on { p.t.accent_text } else { p.t.text }, p.f.big, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
            p.hots.push((r, hot));
        }
        p.y = area.bottom + p.s(4);
    }
    /// Connected displays: (adapter, target, name).
    fn connected(d: &Data) -> Vec<(Luid, u32, String)> {
        let on = d.mons.iter().flat_map(|m| m.targets.iter().zip(m.name.split(" | ")).map(|(&t, n)| (m.target_adapter, t, n.to_string())));
        on.chain(d.idle.iter().map(|i| (i.adapter, i.target, i.name.clone()))).collect()
    }
    /// The displays that show the same picture, in groups.
    fn groups(d: &Data) -> Vec<Vec<layout::Target>> {
        let mut v: Vec<((i32, i32), Vec<layout::Target>)> = vec![];
        for m in &d.mons {
            let mine = m.targets.iter().map(|&t| (m.target_adapter, t));
            match v.iter_mut().find(|g| g.0 == (m.x, m.y)) {
                Some(g) => g.1.extend(mine),
                None => v.push(((m.x, m.y), mine.collect())),
            }
        }
        v.into_iter().map(|g| g.1).collect()
    }
    /// What a connected display can show: (choice, name), and the one it does now.
    fn shows(d: &Data, t: layout::Target) -> (Vec<(Show, String)>, usize) {
        let (all, groups) = (Self::connected(d), Self::groups(d));
        let mine = groups.iter().find(|g| g.contains(&t));
        let mut v = vec![(Show::Extend, tr!("Extend the desktop to this display").to_string())];
        // one display stands for the others of its group
        for g in groups.iter() {
            if let Some((a, i, n)) = g.iter().find(|&&o| o != t).and_then(|o| all.iter().find(|c| (c.0, c.1) == *o)) {
                v.push((Show::Copy((*a, *i)), tf!("Duplicate {0}", n)));
            }
        }
        v.push((Show::Nothing, tr!("Disconnect this display").into()));
        let cur = match mine {
            None => v.len() - 1,
            Some(g) => v.iter().position(|c| matches!(c.0, Show::Copy(o) if g.contains(&o))).unwrap_or(0),
        };
        (v, cur)
    }
    fn multi_text(d: &Data) -> String {
        let groups = Self::groups(d);
        if groups.len() > 1 && (groups.len() < d.mons.iter().map(|m| m.targets.len()).sum() || !d.idle.is_empty()) || groups.len() == 1 && groups[0].len() > 1 && !d.idle.is_empty() {
            tr!("Chosen for each display").into()
        } else if groups.len() > 1 {
            tr!("Extend these displays").into()
        } else if groups.first().is_some_and(|g| g.len() > 1) {
            tr!("Duplicate these displays").into()
        } else {
            tf!("Show only on {0}", d.mons[0].name)
        }
    }
}
impl Native for MainPage {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let before = self.d.seen.get();
        let shown = self.d.shown(p);
        if self.d.seen.get() != before {
            self.light.again(self.d.hwnd, read_lights);
            self.adapt.again(self.d.hwnd, read_adaptive);
        }
        let Some((d, sel)) = shown else { return };
        let m = &d.mons[sel];
        let extra = *self.extra.get();
        let many = d.mons.len() > 1;
        let several = Self::connected(&d).len() > 1;
        self.draw_map(p, &d, sel);
        let resolution = format!("{} \u{d7} {}, {}{}", m.mode.w, m.mode.h, m.connection(), if m.main() { tr!(", main display") } else { "" });
        p.native_row(&label(&d, sel), &resolution, 0, Ctl::Button(tr!("Identify").into()), true, IDENTIFY);
        if many {
            p.native_row(tr!("Position"), tr!("Put this display on the side of another one where it stands on your desk"), 0, Ctl::Button(tr!("Move").into()), true, MOVE);
        }

        p.section("Brightness & color");
        let light = self.light.get().as_ref().and_then(|v| v.iter().find(|l| l.0 == m.gdi).cloned());
        if let Some((_, k, v)) = light {
            p.native_row(tr!("Brightness"), if k == Light::Panel { tr!("Brightness of the built-in display") } else { tr!("Brightness of the monitor") }, 0, Ctl::Slider(v as f64, 0.0, 100.0), true, BRIGHT);
        }
        if let Some(a) = extra.and_then(|e| e.auto_bright) {
            p.native_row(tr!("Change brightness automatically when lighting changes"), "", 1, Ctl::Switch(a), true, AUTO_BRIGHT);
        }
        if let Some(v) = m.content_light {
            p.native_row(tr!("Change brightness based on content"), tr!("Saves power by dimming the screen where the picture allows it"), 1, Ctl::Combo(CONTENT_LIGHT.get(v as usize).unwrap_or(&tr!("Unknown")).to_string()), true, CONTENT);
        }
        if let Some((_, _, a)) = self.adapt.get().as_ref().and_then(|v| v.iter().find(|a| a.0 == m.gdi)) {
            p.native_row(tr!("Adaptive color"), if a.locked { tr!("Managed by your organization") } else { tr!("Adjusts the colors of the screen to the light around you") }, 0, Ctl::Switch(a.on), !a.locked, ADAPTIVE);
            if let Some(s) = a.strength.filter(|_| a.on) {
                p.native_row(tr!("Adaptive color strength"), "", 1, Ctl::Slider(s as f64, 0.0, 100.0), !a.locked, ADAPTIVE_STRENGTH);
            }
        }
        if let Some(n) = self.night.get().as_ref() {
            p.native_row(tr!("Night light"), tr!("Use warmer colors to help block blue light"), 0, Ctl::Switch(n.on), true, NIGHT);
            p.nav_row(tr!("Night light settings"), &n.summary(), 1, go("PCSystemDisplayBlueLight2"));
        }
        p.nav_row(tr!("Color profile"), tr!("Manage the color profiles of your displays"), 0, go("PCSystemDisplayColorProfile"));
        if m.color.hdr_ok {
            p.native_row(tr!("Use HDR"), tr!("Brighter and more vivid games, videos and apps"), 0, Ctl::Switch(m.color.hdr), true, HDR);
        }
        p.nav_row("HDR", if m.color.hdr_ok { tr!("More about HDR") } else { tr!("This display doesn't support HDR") }, m.color.hdr_ok as i32, go("PCSystemDisplayAdvancedColor2"));

        p.section("Scale & layout");
        let custom = reg_get_dword(HKEY_CURRENT_USER, DESKTOP_KEY, "Win8DpiScaling") == Some(1);
        if custom {
            p.nav_row(tr!("Scale"), tr!("A custom scale is set for every display"), 0, go("PCSystemDisplayAdvancedScaling2"));
        } else {
            if let Some((_, now, _, rec)) = m.scale {
                p.native_row(tr!("Scale"), tr!("Change the size of text, apps and other items"), 0, Ctl::Combo(scale_name(now, rec)), true, SCALE);
            }
            p.nav_row(tr!("Custom scaling"), tr!("One scale of your own for every display"), 1, go("PCSystemDisplayAdvancedScaling2"));
        }
        p.native_row(tr!("Display resolution"), tr!("Adjust the resolution to fit your connected display"), 0, Ctl::Combo(size_name(m, (m.mode.w, m.mode.h))), true, SIZE);
        p.native_row(tr!("Display orientation"), "", 0, Ctl::Combo(TURNS[m.orientation as usize].into()), true, TURN);
        if let Some(l) = extra.and_then(|e| e.locked) {
            p.native_row(tr!("Rotation lock"), tr!("Keep the screen from turning with the device"), 0, Ctl::Switch(l), true, LOCK);
        }
        rate_row(p, m);
        if let Some(on) = extra.and_then(|e| e.stereo) {
            p.native_row("Stereoscopic 3D", tr!("Let games and videos made for it use the 3D mode of your display"), 0, Ctl::Switch(on), true, STEREO);
        }

        p.section(tr!("Multiple displays"));
        if several {
            p.native_row(tr!("Multiple displays"), tr!("Choose what the displays show"), 0, Ctl::Combo(Self::multi_text(&d)), true, MULTI);
        }
        let all = Self::connected(&d);
        if all.len() > 2 {
            for (i, (a, t, name)) in all.iter().enumerate() {
                let (v, cur) = Self::shows(&d, (*a, *t));
                p.native_row(name, "", 1, Ctl::Combo(v[cur].1.clone()), true, SHOWS + i as u32);
            }
        }
        for r in &d.removed {
            p.nav_row(&r.name, tr!("Removed from the desktop. You can use it again in Advanced display."), 1, go("PCSystemDisplayAdvancedDisplaySettings2"));
        }
        if many {
            p.native_row(tr!("Make this my main display"), tr!("The taskbar's clock and new windows are on the main display"), 1, Ctl::Switch(m.main()), !m.main(), MAIN);
        }
        if let Some(e) = extra {
            p.native_row(tr!("Remember window locations based on monitor connection"), "", 1, Ctl::Switch(e.remember), true, REMEMBER);
            p.native_row(tr!("Minimize windows when a monitor is disconnected"), "", 1, Ctl::Switch(e.minimize), true, MINIMIZE);
            if let Some(v) = e.ease {
                p.native_row(tr!("Ease cursor movement between displays"), tr!("Let the pointer jump over the areas where the displays don't meet"), 1, Ctl::Switch(v), true, EASE);
            }
        }
        p.native_row(tr!("Detect other display"), tr!("Older displays might not connect by themselves"), 1, Ctl::Button(tr!("Detect").into()), true, DETECT);
        p.nav_row(tr!("Connect to a wireless display"), "", 1, open("ms-settings-connectabledevices:devicediscovery"));

        p.section(tr!("Related settings"));
        p.nav_row(tr!("Advanced display"), tr!("Display information, refresh rate"), 0, go("PCSystemDisplayAdvancedDisplaySettings2"));
        p.nav_row(tr!("Graphics"), tr!("Which GPU each app uses, optimizations for games"), 0, go("GpuPreference2"));
        p.nav_row(tr!("Projecting to this PC"), tr!("Use this PC as a wireless display for other devices"), 0, go("ContinuumSetting"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        if id >= SHOWS {
            let Some((d, _)) = self.d.copy() else { return };
            let Some(t) = Self::connected(&d).get((id - SHOWS) as usize).map(|c| (c.0, c.1)) else { return };
            let (v, cur) = Self::shows(&d, t);
            let names: Vec<String> = v.iter().map(|c| c.1.clone()).collect();
            let Some(n) = choose(hwnd, x, y, &names, Some(cur)).filter(|&n| n != cur) else { return };
            let Some(groups) = layout::regroup(&Self::groups(&d), t, v[n].0) else { return say(tr!("The only display that is on can't be disconnected.")) };
            return try_change(hwnd, self.d.after(), None, move || layout::apply(&groups));
        }
        if id >= MONITOR {
            return SELECTED.store((id - MONITOR) as usize, Ordering::Relaxed);
        }
        let extra = *self.extra.get();
        let after_extra = again(&self.extra, hwnd, read_extra);
        match (id, extra) {
            (REMEMBER, Some(e)) => return run(hwnd, after_extra, move || set_spi(SPI_REMEMBER, e.remember)),
            (MINIMIZE, Some(e)) => return run(hwnd, after_extra, move || set_spi(SPI_MINIMIZE, e.minimize)),
            (EASE, Some(e)) => return run(hwnd, after_extra, move || set_spi(SPI_EASE, e.ease != Some(true))),
            (AUTO_BRIGHT, Some(e)) => {
                let v = (e.auto_bright != Some(true)) as u32;
                return run(hwnd, after_extra, move || {
                    let g = scheme().ok_or(tr!("The power plan couldn't be read."))?;
                    let r = unsafe { PowerWriteACValueIndex(0, &g, &SUB_VIDEO, &ADAPTIVE_BRIGHTNESS, v) | PowerWriteDCValueIndex(0, &g, &SUB_VIDEO, &ADAPTIVE_BRIGHTNESS, v) | PowerSetActiveScheme(0, &g) };
                    check(r as i32, tr!("The brightness setting wasn't changed."))
                });
            }
            (LOCK, Some(e)) => {
                let turn = e.locked == Some(true);
                return run(hwnd, after_extra, move || unsafe {
                    // SetAutoRotation(BOOL): user32 has it by number only
                    let p = GetProcAddress(GetModuleHandleW(wz("user32.dll").as_ptr()), 2507 as *const u8);
                    if p.is_null() {
                        return Err(tr!("This Windows can't change the rotation lock.").into());
                    }
                    let f: unsafe extern "system" fn(BOOL) -> BOOL = std::mem::transmute(p);
                    if f(turn as BOOL) != 0 { Ok(()) } else { Err(tr!("The rotation lock wasn't changed.").into()) }
                });
            }
            (STEREO, Some(e)) => return run(hwnd, after_extra, move || targets::set_stereo(e.stereo != Some(true))),
            (NIGHT, _) => {
                let on = self.night.get().as_ref().is_some_and(|n| n.on);
                return run(hwnd, again(&self.night, hwnd, read_night), move || set_night(!on));
            }
            _ => {}
        }
        let Some((d, sel)) = self.d.copy() else { return };
        let m = d.mons[sel].clone();
        match id {
            IDENTIFY => identify(&d.mons),
            DETECT => run(hwnd, self.d.after(), || topology(SDC_USE_DATABASE | SDC_FORCE_ENUMERATION)),
            MOVE => {
                let sides = [(Side::Left, tr!("left of")), (Side::Right, tr!("right of")), (Side::Above, "above"), (Side::Below, "below")];
                let others: Vec<(usize, Side, String)> = (0..d.mons.len()).filter(|&i| i != sel).flat_map(|i| sides.map(|(s, t)| (i, s, tf!("Place {0} display {1}", t, i + 1)))).collect();
                let names: Vec<String> = others.iter().map(|o| o.2.clone()).collect();
                if let Some(n) = choose(hwnd, x, y, &names, None) {
                    let (by, side) = (others[n].0, others[n].1);
                    let mons = d.mons.clone();
                    run(hwnd, self.d.after(), move || {
                        let rects: Vec<RECT> = mons.iter().map(|m| m.rect()).collect();
                        let main = mons.iter().position(|m| m.main()).unwrap_or(0);
                        save_places(&mons, &arrange(&rects, sel, by, side), main)
                    });
                }
            }
            MAIN => {
                let mons = d.mons.clone();
                run(hwnd, self.d.after(), move || save_places(&mons, &mons.iter().map(|m| (m.x, m.y)).collect::<Vec<_>>(), sel));
            }
            MULTI => {
                let all = Self::connected(&d);
                let mut names = vec![tr!("Duplicate these displays").to_string(), tr!("Extend these displays").to_string()];
                names.extend(all.iter().map(|a| tf!("Show only on {0}", a.2)));
                let cur = Self::multi_text(&d);
                let cur = names.iter().position(|n| *n == cur);
                let Some(n) = choose(hwnd, x, y, &names, cur).filter(|&n| Some(n) != cur || n > 1) else { return };
                let one = n.checked_sub(2).map(|i| (all[i].0, all[i].1));
                try_change(hwnd, self.d.after(), None, move || match one {
                    Some((a, t)) => only(a, t),
                    None => topology(if n == 0 { 2 /*clone*/ } else { 4 /*extend*/ }),
                });
            }
            SCALE => {
                let Some((lo, now, hi, rec)) = m.scale else { return };
                let names: Vec<String> = (lo..=hi).map(|i| scale_name(i, rec)).collect();
                if let Some(n) = choose(hwnd, x, y, &names, Some(now - lo)).filter(|&n| n + lo != now) {
                    let step = (n + lo) as i32 - rec as i32;
                    run(hwnd, self.d.after(), move || set_device_info(SET_SCALE, m.adapter, m.source, step));
                }
            }
            SIZE => {
                let sizes = m.sizes();
                let cur = sizes.iter().position(|&s| s == (m.mode.w, m.mode.h));
                let names: Vec<String> = sizes.iter().map(|&s| size_name(&m, s)).collect();
                if let Some(n) = choose(hwnd, x, y, &names, cur).filter(|&n| Some(n) != cur) {
                    let (w, h) = sizes[n];
                    let rates = m.rates(w, h);
                    // the same refresh rate, or the best there is
                    let hz = if rates.contains(&m.mode.hz) { m.mode.hz } else { rates.first().copied().unwrap_or(0) };
                    try_change(hwnd, self.d.after(), None, move || change_mode(&m.gdi, Mode { w, h, hz }, None));
                }
            }
            TURN => {
                let cur = m.orientation as usize;
                if let Some(n) = choose(hwnd, x, y, &TURNS.map(String::from), Some(cur)).filter(|&n| n != cur) {
                    let (w, h) = if (n ^ cur) & 1 == 1 { (m.mode.h, m.mode.w) } else { (m.mode.w, m.mode.h) };
                    try_change(hwnd, self.d.after(), None, move || change_mode(&m.gdi, Mode { w, h, hz: m.mode.hz }, Some(n as u32)));
                }
            }
            RATE => choose_rate(&self.d, hwnd, x, y),
            DYNAMIC => toggle_dynamic(&self.d, hwnd),
            CONTENT => {
                // "on battery" only means something with a battery
                let n = if on_battery() { 3 } else { 2 };
                let names: Vec<String> = CONTENT_LIGHT[..n].iter().map(|s| s.to_string()).collect();
                let cur = m.content_light.map(|v| v as usize);
                if let Some(v) = choose(hwnd, x, y, &names, cur).filter(|&v| Some(v) != cur) {
                    run(hwnd, self.d.after(), move || m.targets.iter().try_for_each(|&t| set_device_info(SET_CONTENT_LIGHT, m.target_adapter, t, v as u32)));
                }
            }
            ADAPTIVE => {
                let a = self.adapt.get().as_ref().and_then(|v| v.iter().find(|a| a.0 == m.gdi).cloned());
                if let Some((_, path, a)) = a {
                    run(hwnd, again(&self.adapt, hwnd, read_adaptive), move || targets::set_adaptive(&path, Some(!a.on), None));
                }
            }
            HDR => toggle_hdr(&self.d, hwnd),
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, f: f64, hwnd: HWND) {
        let Some((d, sel)) = self.d.copy() else { return };
        if id == ADAPTIVE_STRENGTH {
            let path = self.adapt.get().as_ref().and_then(|v| v.iter().find(|a| a.0 == d.mons[sel].gdi).map(|a| a.1.clone()));
            if let Some(path) = path {
                run(hwnd, again(&self.adapt, hwnd, read_adaptive), move || targets::set_adaptive(&path, None, Some((f * 100.0).round() as u32)));
            }
            return;
        }
        if id != BRIGHT {
            return;
        }
        let (m, pct) = (d.mons[sel].clone(), (f * 100.0).round() as u32);
        let mut kind = None;
        if let Some(l) = self.light.get().as_mut().and_then(|v| v.iter_mut().find(|l| l.0 == m.gdi)) {
            l.2 = pct;
            kind = Some(l.1);
        }
        if let Some(k) = kind {
            run(hwnd, || {}, move || if set_light(&m, k, pct) { Ok(()) } else { Err(tr!("The display didn't take the new brightness.").into()) });
        }
    }
}
fn scale_name(i: usize, rec: usize) -> String {
    format!("{}%{}", SCALES[i], if i == rec { " (Recommended)" } else { "" })
}
fn size_name(m: &Mon, s: (u32, u32)) -> String {
    format!("{} \u{d7} {}{}", s.0, s.1, if m.best == Some(s) { " (Recommended)" } else { "" })
}

// ------------------------------------------------------------------ advanced display
struct Advanced(Disp);
impl Native for Advanced {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let Some((d, i)) = self.0.shown(p) else { return };
        let m = &d.mons[i];
        self.0.select_row(p, &d, i);
        p.section(tr!("Display information"));
        p.kv(tr!("Name"), &m.name);
        p.kv(tr!("Connected to"), &format!("{} ({})", m.gpu, m.connection()));
        p.kv(tr!("Desktop mode"), &format!("{} \u{d7} {}, {} Hz", m.mode.w, m.mode.h, m.mode.hz));
        if let Some((w, h, hz)) = m.signal.filter(|s| s.0 > 0) {
            p.kv(tr!("Active signal mode"), &format!("{w} \u{d7} {h}, {hz:.2} Hz"));
        }
        let c = &m.color;
        if c.bits > 0 {
            p.kv(tr!("Bit depth"), &format!("{}-bit", c.bits));
            p.kv(tr!("Color format"), ["RGB", "YCbCr 4:4:4", "YCbCr 4:2:2", "YCbCr 4:2:0", tr!("Intensity")].get(c.encoding as usize).unwrap_or(&tr!("Unknown")));
        } else {
            p.kv(tr!("Color depth of the desktop"), &format!("{}-bit", m.bits));
        }
        p.kv(tr!("Color space"), if c.advanced && c.hdr { tr!("High dynamic range (HDR)") } else if c.advanced { tr!("Wide color gamut") } else { tr!("Standard dynamic range (SDR)") });
        p.section(tr!("Refresh rate"));
        rate_row(p, m);
        if m.removable && m.targets.len() == 1 || !d.removed.is_empty() {
            p.section(tr!("Special use"));
        }
        if m.removable && m.targets.len() == 1 {
            let others = d.mons.len() > 1 || !d.idle.is_empty();
            let desc = if others { tr!("For a display that only an app made for it uses. Windows won't show the desktop on it.") } else { tr!("Your only display can't be removed") };
            p.native_row(tr!("Remove display from desktop"), desc, 0, Ctl::Switch(false), others, REMOVE);
        }
        for (i, r) in d.removed.iter().enumerate() {
            p.native_row(&tf!("Remove {0} from desktop", r.name), tr!("Turn it off to use the display for the desktop again"), 0, Ctl::Switch(true), true, REMOVED + i as u32);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        match id {
            SELECT => self.0.select(hwnd, x, y),
            RATE => choose_rate(&self.0, hwnd, x, y),
            DYNAMIC => toggle_dynamic(&self.0, hwnd),
            REMOVE => {
                let Some((d, i)) = self.0.copy() else { return };
                let m = &d.mons[i];
                if crate::dialogs::confirm(hwnd, tr!("Remove display from desktop"), &tf!("Stop using {0} for the desktop? It goes dark until an app made for it uses it. You can turn it back on here.", m.name)) {
                    set_removed(&self.0, hwnd, m.target_adapter, m.targets[0], true);
                }
            }
            _ if id >= REMOVED => {
                let Some((d, _)) = self.0.copy() else { return };
                if let Some(r) = d.removed.get((id - REMOVED) as usize) {
                    set_removed(&self.0, hwnd, r.adapter, r.target, false);
                }
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ custom scaling
/// LogPixels with Win8DpiScaling = one scale for every display, read at sign-in.
struct Scaling;
impl Native for Scaling {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        draw_note(p);
        let on = reg_get_dword(HKEY_CURRENT_USER, DESKTOP_KEY, "Win8DpiScaling") == Some(1);
        let pct = reg_get_dword(HKEY_CURRENT_USER, DESKTOP_KEY, "LogPixels").filter(|_| on).map(|v| (v * 100 + 48) / 96);
        p.para(tr!("A custom scale applies to every display, and can make text and apps unreadable. It isn't recommended when a listed scale fits."), p.t.dim);
        p.native_row(tr!("Custom scaling"), tr!("A size from 100% to 500%. It applies after you sign out."), 0, Ctl::Edit(pct.map_or(tr!("Not set").into(), |v| format!("{v}%"))), true, 1);
        if on {
            p.native_row(tr!("Turn off custom scaling"), tr!("Each display goes back to its own scale after you sign out"), 0, Ctl::Button(tr!("Turn off").into()), true, 2);
        }
        p.native_row(tr!("Sign out"), tr!("Save your work first: signing out closes your apps"), 0, Ctl::Button(tr!("Sign out").into()), true, 3);
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Text size"), "", 0, go("EaseOfAccessTextSize"));
        p.nav_row(tr!("Advanced display"), "", 0, go("PCSystemDisplayAdvancedDisplaySettings2"));
        p.nav_row(tr!("Graphics"), "", 0, go("GpuPreference2"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, _x: i32, _y: i32) {
        match id {
            1 => {
                let Some(s) = crate::dialogs::prompt(hwnd, tr!("Custom scaling"), tr!("Scale, from 100 to 500 percent:"), "") else { return };
                let Some(v) = s.trim().trim_end_matches('%').trim().parse::<u32>().ok().filter(|v| (100..=500).contains(v)) else {
                    return crate::dialogs::error(hwnd, tr!("Enter a number from 100 to 500."));
                };
                let ok = set_dword(HKEY_CURRENT_USER, DESKTOP_KEY, "LogPixels", (v * 96 + 50) / 100) && set_dword(HKEY_CURRENT_USER, DESKTOP_KEY, "Win8DpiScaling", 1);
                say(if ok { "" } else { tr!("The scale wasn't saved.") });
            }
            2 => {
                reg_delete_value(HKEY_CURRENT_USER, DESKTOP_KEY, "LogPixels");
                say(if set_dword(HKEY_CURRENT_USER, DESKTOP_KEY, "Win8DpiScaling", 0) { "" } else { tr!("The scale wasn't changed.") });
            }
            3 if crate::dialogs::confirm(hwnd, tr!("Sign out"), tr!("Sign out now? Apps close, and unsaved work may be lost.")) => {
                shell_exec(hwnd, &expand_env("%WINDIR%\\System32\\shutdown.exe"), "/l", None, None);
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ HDR
struct HdrPage(Disp, Load<Streaming>);
/// What HDR may do on battery is in the power plan: these two settings, 1 = allowed. The second one
/// is "Video playback quality bias".
const HDR_BIAS: GUID = guid(0x684c3e69, 0xa4f7, 0x4014, [0x87, 0x54, 0xd4, 0x51, 0x79, 0xa5, 0x61, 0x67]);
const SUB_MEDIA: GUID = guid(0x9596fb26, 0x9850, 0x41fd, [0xac, 0x3e, 0xf7, 0xc3, 0xc0, 0x0a, 0xfd, 0x4b]);
const PLAYBACK_BIAS: GUID = guid(0x10778347, 0x1370, 0x4ee0, [0x8b, 0xbd, 0x33, 0xbd, 0xac, 0xaa, 0xde, 0x49]);
#[derive(Clone, Copy)]
struct Streaming {
    battery: bool,
    /// HDR in games and apps on battery; HDR video on battery.
    games: bool,
    video: bool,
    playback: bool,
}
fn read_streaming() -> Streaming {
    let g = scheme();
    let dc = |sub: &GUID, what: &GUID| {
        let mut v = 0u32;
        g.is_some_and(|g| unsafe { PowerReadDCValueIndex(0, &g, sub, what, &mut v) == 0 && v != 0 })
    };
    // until the user chooses, the PC's maker may have
    let playback = reg_get_dword(HKEY_CURRENT_USER, VIDEO_KEY, "EnableHDRForPlayback").or_else(|| reg_get_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows Media Foundation\\Platform\\XVP", "EnableHDRForPlayback"));
    Streaming { battery: on_battery(), games: dc(&SUB_VIDEO, &HDR_BIAS), video: dc(&SUB_MEDIA, &PLAYBACK_BIAS), playback: playback.is_some_and(|v| v != 0) }
}
fn allow_on_battery(sub: &GUID, what: &GUID, on: bool) -> Result<(), String> {
    let g = scheme().ok_or(tr!("The power plan couldn't be read."))?;
    let r = unsafe { PowerWriteDCValueIndex(0, &g, sub, what, on as u32) };
    check(r as i32, tr!("The battery setting wasn't changed."))?;
    check(unsafe { PowerSetActiveScheme(0, &g) } as i32, tr!("The battery setting wasn't changed."))
}
fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    // 128 = no battery, 255 = unknown
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.BatteryFlag & 128 == 0 }
}
const AUTO_HDR: u32 = 30;
const PLAYBACK: u32 = 31;
const BATTERY_ALL: u32 = 32;
const BATTERY_VIDEO: u32 = 33;
impl Native for HdrPage {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let Some((d, i)) = self.0.shown(p) else { return };
        let m = &d.mons[i];
        self.0.select_row(p, &d, i);
        p.section(tr!("Display capabilities"));
        let yes = |b: bool| if b { tr!("Supported") } else { tr!("Not supported") };
        p.kv(tr!("Use HDR"), yes(m.color.hdr_ok));
        if m.color.v2 {
            p.kv(tr!("Wide color gamut"), yes(m.color.wide_ok));
        }
        p.gap(8);
        let s = *self.1.get();
        let battery = s.is_some_and(|s| s.battery);
        p.native_row(tr!("Use HDR"), tr!("Get a brighter and more vivid picture in games, videos and apps"), 0, Ctl::Switch(m.color.hdr), m.color.hdr_ok, HDR);
        if battery {
            p.native_row(tr!("Allow HDR games, videos and apps on battery"), "", 1, Ctl::Switch(s.is_some_and(|s| s.games)), m.color.hdr_ok, BATTERY_ALL);
        }
        if let Some(on) = m.dolby {
            p.native_row(tr!("Use Dolby Vision"), tr!("For apps and videos made for it, while HDR is on"), 1, Ctl::Switch(on), m.color.hdr, DOLBY);
        }
        if let Some(s) = s {
            p.native_row(tr!("HDR video streaming"), tr!("Play HDR videos in apps that support it, even when HDR is off"), 0, Ctl::Switch(s.playback), true, PLAYBACK);
        }
        if battery {
            p.native_row(tr!("Allow HDR video streaming on battery"), "", 1, Ctl::Switch(s.is_some_and(|s| s.video)), s.is_some_and(|s| s.playback), BATTERY_VIDEO);
        }
        p.native_row(tr!("Auto HDR"), tr!("Get a better picture from SDR games, while HDR is on"), 0, Ctl::Switch(global("AutoHDREnable", false)), true, AUTO_HDR);
        if m.color.hdr {
            let v = ((m.sdr_white as f64 - 1000.0) / 50.0).round().clamp(0.0, 100.0);
            let (name, desc) = if m.internal() { (tr!("HDR/SDR brightness balance"), tr!("How bright HDR content is compared to the rest")) } else { (tr!("SDR content brightness"), tr!("How bright apps without HDR are on this display")) };
            p.native_row(name, desc, 0, Ctl::Slider(v, 0.0, 100.0), true, SDR);
        }
        p.nav_row(tr!("Windows HDR Calibration"), tr!("Get the app from the Microsoft Store to calibrate an HDR display"), 0, open("ms-windows-store://pdp/?productid=9N7F2SM5D1LR"));
        p.section(tr!("Related settings"));
        p.nav_row(tr!("Video playback"), "", 0, go("Video2"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let s = *self.1.get();
        let after = again(&self.1, hwnd, read_streaming);
        match id {
            SELECT => self.0.select(hwnd, x, y),
            HDR => toggle_hdr(&self.0, hwnd),
            AUTO_HDR => set_global("AutoHDREnable", Some(if global("AutoHDREnable", false) { "0" } else { "1" })),
            PLAYBACK | BATTERY_ALL | BATTERY_VIDEO => {
                let Some(s) = s else { return };
                let save = |name: &str, v: bool| if set_dword(HKEY_CURRENT_USER, VIDEO_KEY, name, v as u32) { Ok(()) } else { Err(tr!("The setting wasn't saved.").to_string()) };
                run(hwnd, after, move || match id {
                    PLAYBACK => save("EnableHDRForPlayback", !s.playback),
                    // Windows keeps this one in both places
                    BATTERY_ALL => save("DisableHDROnBattery", s.games).and_then(|_| allow_on_battery(&SUB_VIDEO, &HDR_BIAS, !s.games)),
                    _ => allow_on_battery(&SUB_MEDIA, &PLAYBACK_BIAS, !s.video),
                });
            }
            DOLBY => {
                let Some((d, i)) = self.0.copy() else { return };
                let m = d.mons[i].clone();
                let v: u32 = if m.dolby == Some(true) { 1 } else { 2 };
                run(hwnd, self.0.after(), move || m.targets.iter().try_for_each(|&t| set_device_info(SET_DOLBY, m.target_adapter, t, v)));
            }
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, f: f64, hwnd: HWND) {
        let Some((d, i)) = self.0.copy() else { return };
        if id == SDR {
            let m = d.mons[i].clone();
            let level = 1000 + (f * 100.0).round() as u32 * 50;
            // the level, then "this is the final value" (a byte, padded)
            run(hwnd, self.0.after(), move || m.targets.iter().try_for_each(|&t| set_device_info(SET_SDR_WHITE, m.target_adapter, t, [level, 1u32])));
        }
    }
}

// ------------------------------------------------------------------ night light
const NIGHT_ROOT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CloudStore\\Store\\DefaultAccount\\Current\\default$windows.data.bluelightreduction.";
fn night_key(what: &str) -> String {
    format!("{NIGHT_ROOT}{what}\\windows.data.bluelightreduction.{what}")
}
/// Undocumented blobs of the cloud store: a header with the time, around a Bond record (compact
/// binary v1). Fields that aren't known are kept as they are.
#[derive(Clone, Debug, PartialEq)]
struct Field {
    id: u16,
    ty: u8,
    raw: Vec<u8>,
}
const BOOL_T: u8 = 2;
const U64_T: u8 = 6;
const STRUCT_T: u8 = 10;
const I8_T: u8 = 14;
const I16_T: u8 = 15;
const I32_T: u8 = 16;

fn varint(mut v: u64) -> Vec<u8> {
    let mut o = vec![];
    while v > 0x7F {
        o.push(v as u8 | 0x80);
        v >>= 7;
    }
    o.push(v as u8);
    o
}
/// (value, bytes read)
fn read_varint(d: &[u8]) -> Option<(u64, usize)> {
    let n = d.iter().take(10).position(|b| b & 0x80 == 0)? + 1;
    Some((d[..n].iter().rev().fold(0u64, |v, b| v << 7 | (b & 0x7F) as u64), n))
}
fn value_len(ty: u8, d: &[u8]) -> Option<usize> {
    let n = match ty {
        BOOL_T | 3 | I8_T => 1,
        4 | 5 | U64_T | I16_T | I32_T | 17 => read_varint(d)?.1,
        7 => 4,
        8 => 8,
        9 | 18 => {
            let (len, n) = read_varint(d)?;
            n.checked_add(usize::try_from(len).ok()?.checked_mul(if ty == 18 { 2 } else { 1 })?)?
        }
        STRUCT_T => read_fields(d)?.1,
        _ => return None,
    };
    (n <= d.len()).then_some(n)
}
/// The fields up to the end mark, and the bytes read with it.
fn read_fields(d: &[u8]) -> Option<(Vec<Field>, usize)> {
    let (mut v, mut i) = (vec![], 0);
    loop {
        let h = *d.get(i)?;
        i += 1;
        let ty = h & 0x1F;
        if ty == 0 {
            return Some((v, i));
        }
        let id = match h >> 5 {
            6 => {
                i += 1;
                *d.get(i - 1)? as u16
            }
            7 => {
                i += 2;
                u16::from_le_bytes([*d.get(i - 2)?, *d.get(i - 1)?])
            }
            n => n as u16,
        };
        let n = value_len(ty, d.get(i..)?)?;
        v.push(Field { id, ty, raw: d[i..i + n].to_vec() });
        i += n;
    }
}
fn write_fields(v: &[Field]) -> Vec<u8> {
    let mut o = vec![];
    for f in v {
        match f.id {
            0..=5 => o.push((f.id as u8) << 5 | f.ty),
            6..=255 => o.extend([0xC0 | f.ty, f.id as u8]),
            _ => {
                o.push(0xE0 | f.ty);
                o.extend(f.id.to_le_bytes());
            }
        }
        o.extend(&f.raw);
    }
    o.push(0);
    o
}
/// The record in a blob, and the time in its header.
fn open_blob(d: &[u8]) -> Option<(Vec<Field>, u64)> {
    let rest = d.strip_prefix(&[0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 6])?;
    let (time, n) = read_varint(rest)?;
    let rest = rest[n..].strip_prefix(&[0x2A, 0x2B, 0x0E])?;
    let (len, n) = read_varint(rest)?;
    let body = rest.get(n..n.checked_add(usize::try_from(len).ok()?)?)?;
    Some((read_fields(body.strip_prefix(&[0x43, 0x42, 1, 0])?)?.0, time))
}
fn close_blob(v: &[Field], time: u64) -> Vec<u8> {
    let mut body = vec![0x43, 0x42, 1, 0];
    body.extend(write_fields(v));
    let mut o = vec![0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 6];
    o.extend(varint(time));
    o.extend([0x2A, 0x2B, 0x0E]);
    o.extend(varint(body.len() as u64));
    o.extend(body);
    o.extend([0, 0, 0]);
    o
}
fn put(v: &mut Vec<Field>, id: u16, value: Option<(u8, Vec<u8>)>) {
    v.retain(|f| f.id != id);
    if let Some((ty, raw)) = value {
        let at = v.iter().position(|f| f.id > id).unwrap_or(v.len());
        v.insert(at, Field { id, ty, raw });
    }
}
fn get(v: &[Field], id: u16, ty: u8) -> Option<&Field> {
    v.iter().find(|f| f.id == id && f.ty == ty)
}
fn edit_blob(what: &str, f: impl FnOnce(&mut Vec<Field>)) -> Result<(), String> {
    let key = night_key(what);
    let (mut v, old) = match reg_get_binary(HKEY_CURRENT_USER, &key, "Data") {
        // never write over one that isn't understood
        Some(d) => open_blob(&d).ok_or(tr!("This Windows keeps the night light settings in a form that isn't known."))?,
        None => (vec![], 0),
    };
    f(&mut v);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_secs());
    if set_value(HKEY_CURRENT_USER, &key, "Data", 3 /*REG_BINARY*/, &close_blob(&v, now.max(old + 1))) {
        Ok(())
    } else {
        Err(tr!("The night light settings weren't saved.").into())
    }
}

#[derive(Clone, Copy)]
struct Night {
    on: bool,
    /// 0 to 100; 100 is the warmest.
    strength: u32,
    scheduled: bool,
    /// Its own hours, not sunset to sunrise.
    hours: bool,
    from: (u8, u8),
    to: (u8, u8),
}
const COLDEST: i32 = 6500;
const WARMEST: i32 = 1200;
fn read_time(v: &[Field], id: u16) -> Option<(u8, u8)> {
    let t = read_fields(&get(v, id, STRUCT_T)?.raw)?.0;
    let n = |i| get(&t, i, I8_T).map_or(0, |f| f.raw[0]);
    Some((n(0).min(23), n(1).min(59)))
}
fn write_time(t: (u8, u8)) -> (u8, Vec<u8>) {
    let mut v = vec![];
    if t.0 > 0 {
        v.push(Field { id: 0, ty: I8_T, raw: vec![t.0] });
    }
    if t.1 > 0 {
        v.push(Field { id: 1, ty: I8_T, raw: vec![t.1] });
    }
    (STRUCT_T, write_fields(&v))
}
fn read_night() -> Night {
    let blob = |what: &str| reg_get_binary(HKEY_CURRENT_USER, &night_key(what), "Data").and_then(|d| open_blob(&d)).map(|b| b.0).unwrap_or_default();
    let (state, s) = (blob("bluelightreductionstate"), blob("settings"));
    let kelvin = get(&s, 40, I16_T).and_then(|f| read_varint(&f.raw)).map_or(4000, |(z, _)| (z >> 1) as i32 ^ -((z & 1) as i32));
    Night {
        // the state is only written when it isn't the default (off): 0 = on
        on: get(&state, 0, I32_T).is_some_and(|f| f.raw == [0]),
        strength: ((COLDEST - kelvin.clamp(WARMEST, COLDEST)) * 100 / (COLDEST - WARMEST)) as u32,
        scheduled: get(&s, 0, BOOL_T).is_some_and(|f| f.raw == [1]),
        hours: get(&s, 10, BOOL_T).is_some_and(|f| f.raw == [0]),
        from: read_time(&s, 20).unwrap_or((21, 0)),
        to: read_time(&s, 30).unwrap_or((7, 0)),
    }
}
fn set_night(on: bool) -> Result<(), String> {
    edit_blob("bluelightreductionstate", |v| {
        put(v, 0, on.then(|| (I32_T, vec![0])));
        put(v, 10, Some((I32_T, vec![2]))); // changed by the user
        put(v, 20, Some((U64_T, varint(now_filetime()))));
    })
}
/// Is night light on? For the taskbar's panels.
pub fn night_light() -> Option<bool> {
    Some(read_night().on)
}
pub fn set_night_light(on: bool) -> bool {
    set_night(on).is_ok()
}
fn clock(t: (u8, u8)) -> String {
    fmt_clock_st(&SYSTEMTIME { wHour: t.0 as u16, wMinute: t.1 as u16, ..Default::default() }, false)
}
/// "21:30", "9:30 pm", "7".
fn parse_clock(s: &str) -> Option<(u8, u8)> {
    let s = s.trim().to_lowercase().replace('.', "");
    let (s, half) = match (s.strip_suffix("am"), s.strip_suffix("pm")) {
        (Some(a), _) => (a.trim(), Some(0)),
        (_, Some(p)) => (p.trim(), Some(12)),
        _ => (s.as_str(), None),
    };
    let (h, m) = s.split_once(':').unwrap_or((s, "0"));
    let (mut h, m) = (h.trim().parse::<u8>().ok()?, m.trim().parse::<u8>().ok()?);
    if let Some(add) = half {
        if !(1..=12).contains(&h) {
            return None;
        }
        h = h % 12 + add;
    }
    (h < 24 && m < 60).then_some((h, m))
}
impl Night {
    fn summary(&self) -> String {
        match (self.scheduled, self.hours) {
            (false, _) => tr!("Strength and schedule").into(),
            (_, true) => tf!("On from {0} to {1}", clock(self.from), clock(self.to)),
            _ => tr!("On from sunset to sunrise").into(),
        }
    }
}
struct NightPage(Load<Night>);
impl Native for NightPage {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        draw_note(p);
        let Some(n) = *self.0.get() else { return p.para(tr!("Loading..."), p.t.dim) };
        p.para(tr!("Screens give off blue light, which can keep you up at night. Night light shows warmer colors to help you fall asleep."), p.t.dim);
        p.native_row(tr!("Night light"), if n.on { tr!("Night light is on") } else { tr!("Night light is off") }, 0, Ctl::Button(if n.on { tr!("Turn off now") } else { tr!("Turn on now") }.into()), true, 1);
        p.native_row(tr!("Strength"), "", 0, Ctl::Slider(n.strength as f64, 0.0, 100.0), true, 2);
        p.native_row(tr!("Schedule night light"), "", 0, Ctl::Switch(n.scheduled), true, 3);
        if n.scheduled {
            p.native_row(tr!("Schedule"), "", 1, Ctl::Combo(if n.hours { tr!("Set hours") } else { tr!("Sunset to sunrise") }.into()), true, 4);
            if n.hours {
                p.native_row(tr!("Turn on"), "", 1, Ctl::Edit(clock(n.from)), true, 5);
                p.native_row(tr!("Turn off"), "", 1, Ctl::Edit(clock(n.to)), true, 6);
            } else {
                p.nav_row(tr!("Location"), tr!("Windows needs your location to know when the sun sets"), 1, go("PrivacyLocation2"));
            }
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(n) = *self.0.get() else { return };
        let after = again(&self.0, hwnd, read_night);
        let set = move |f: Box<dyn FnOnce(&mut Vec<Field>) + Send>| run(hwnd, after, move || edit_blob("settings", f));
        match id {
            1 => run(hwnd, again(&self.0, hwnd, read_night), move || set_night(!n.on)),
            3 => set(Box::new(move |v| put(v, 0, (!n.scheduled).then(|| (BOOL_T, vec![1]))))),
            4 => {
                let names = [tr!("Sunset to sunrise").to_string(), tr!("Set hours").to_string()];
                if let Some(i) = choose(hwnd, x, y, &names, Some(n.hours as usize)) {
                    set(Box::new(move |v| put(v, 10, (i == 1).then(|| (BOOL_T, vec![0])))));
                }
            }
            5 | 6 => {
                let (what, now) = if id == 5 { (tr!("Turn on at"), n.from) } else { (tr!("Turn off at"), n.to) };
                let Some(s) = crate::dialogs::prompt(hwnd, tr!("Night light"), &tf!("{0} (hours:minutes):", what), &format!("{}:{:02}", now.0, now.1)) else { return };
                let Some(t) = parse_clock(&s) else { return crate::dialogs::error(hwnd, tr!("Enter a time like 21:30 or 9:30 pm.")) };
                set(Box::new(move |v| put(v, if id == 5 { 20 } else { 30 }, Some(write_time(t)))));
            }
            _ => {}
        }
    }
    fn slide(&mut self, id: u32, f: f64, hwnd: HWND) {
        if id == 2 {
            let k = COLDEST - (f * (COLDEST - WARMEST) as f64).round() as i32;
            run(hwnd, again(&self.0, hwnd, read_night), move || edit_blob("settings", |v| put(v, 40, Some((I16_T, varint(k as u64 * 2))))));
        }
    }
}

// ------------------------------------------------------------------ color profiles
const CLASS_MONITOR: u32 = 0x6D6E_7472; // 'mntr'
/// Kind of default profile: standard or advanced (HDR, wide) color.
fn sub_type(advanced: bool) -> u32 {
    if advanced { 8 } else { 7 }
}
#[derive(Clone)]
struct Profiles {
    gdi: String,
    list: Vec<String>,
    default: String,
    /// 0 = those of the PC, 1 = the user's own.
    scope: u32,
}
fn profile_dir() -> String {
    expand_env("%WINDIR%\\System32\\spool\\drivers\\color")
}
fn is_profile(name: &str) -> bool {
    matches!(ext_of(name).trim_start_matches('.').to_lowercase().as_str(), "icc" | "icm")
}
/// The profiles of each display, and all the installed ones.
fn read_color() -> (Vec<Profiles>, Vec<String>) {
    let each = |m: &Mon| unsafe {
        let mut scope = 0u32;
        ColorProfileGetDisplayUserScope(m.target_adapter, m.source, &mut scope);
        let (mut p, mut n) = (std::ptr::null_mut::<*mut u16>(), 0u32);
        let mut list = vec![];
        if ColorProfileGetDisplayList(scope, m.target_adapter, m.source, &mut p, &mut n) >= 0 && !p.is_null() {
            list = (0..n as usize).map(|i| *p.add(i)).filter(|s| !s.is_null()).map(|s| from_ptr(s)).collect();
            LocalFree(p as isize);
        }
        let (mut d, mut default) = (std::ptr::null_mut::<u16>(), String::new());
        if ColorProfileGetDisplayDefault(scope, m.target_adapter, m.source, 0 /*CPT_ICC*/, sub_type(m.color.advanced), &mut d) >= 0 && !d.is_null() {
            default = from_ptr(d);
            LocalFree(d as isize);
        }
        if !default.is_empty() && !list.iter().any(|l: &String| l.eq_ignore_ascii_case(&default)) {
            list.insert(0, default.clone());
        }
        Profiles { gdi: m.gdi.clone(), list, default, scope }
    };
    let mut files: Vec<String> = std::fs::read_dir(profile_dir()).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| is_profile(n)).collect();
    files.sort_by_key(|f| f.to_lowercase());
    (read_displays().mons.iter().map(each).collect(), files)
}
/// The user's own list, starting from the PC's.
fn own_profiles(m: &Mon, p: &Profiles) {
    if p.scope == 1 {
        return;
    }
    let Some(dev) = display_devices(Some(&m.gdi)).into_iter().find(|d| d.state & 1 != 0) else { return };
    unsafe {
        WcsSetUsePerUserProfiles(dev.key.as_ptr(), CLASS_MONITOR, 1);
        for n in &p.list {
            let is_default = n.eq_ignore_ascii_case(&p.default);
            ColorProfileAddDisplayAssociation(1, wz(n).as_ptr(), m.target_adapter, m.source, is_default as BOOL, m.color.advanced as BOOL);
        }
    }
}
fn hr(r: HRESULT, what: &str) -> Result<(), String> {
    if r >= 0 { Ok(()) } else { Err(what.to_string()) }
}
struct ColorPage {
    d: Disp,
    c: Load<(Vec<Profiles>, Vec<String>)>,
}
const ADD: u32 = 40;
const CALIBRATE: u32 = 41;
const MANAGE: u32 = 42;
const PROFILE: u32 = 1000;
impl Native for ColorPage {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        let Some((d, i)) = self.d.shown(p) else { return };
        let m = &d.mons[i];
        self.d.select_row(p, &d, i);
        p.section(tr!("Color profiles"));
        let c = self.c.get();
        let Some(c) = c.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        p.native_row(tr!("Add a profile"), tr!("One that is installed, or a file from the maker of the display"), 0, Ctl::Button(tr!("Add profile").into()), true, ADD);
        let v = c.0.iter().find(|c| c.gdi == m.gdi);
        if v.is_none_or(|v| v.list.is_empty()) {
            p.para(tr!("This display has no color profile. Windows uses the standard colors (sRGB)."), p.t.dim);
        }
        for (n, name) in v.into_iter().flat_map(|v| v.list.iter().enumerate()) {
            let on = v.is_some_and(|v| name.eq_ignore_ascii_case(&v.default));
            p.native_row(name, if on { tr!("In use") } else { "" }, 0, Ctl::Combo(tr!("Options").into()), true, PROFILE + n as u32);
        }
        p.section(tr!("Color management"));
        if m.color.wide_ok {
            p.native_row(tr!("Automatically manage color for apps"), tr!("Windows keeps the colors of all apps accurate on this display"), 0, Ctl::Switch(m.color.wide), !m.color.hdr, WIDE);
        }
        p.native_row(tr!("Color calibration"), tr!("Adjust gamma, brightness, contrast and color balance step by step"), 0, Ctl::Button(tr!("Calibrate").into()), true, CALIBRATE);
        p.native_row(tr!("Color management"), tr!("Profiles of printers and scanners, and advanced options"), 0, Ctl::Button(tr!("Open").into()), true, MANAGE);
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let tool = |name: &str| {
            shell_exec(hwnd, &expand_env(&format!("%WINDIR%\\System32\\{name}")), "", None, None);
        };
        match id {
            SELECT => return self.d.select(hwnd, x, y),
            CALIBRATE => return tool("dccw.exe"),
            MANAGE => return tool("colorcpl.exe"),
            _ => {}
        }
        let Some((d, i)) = self.d.copy() else { return };
        let m = d.mons[i].clone();
        if id == WIDE {
            let on = !m.color.wide;
            return run(hwnd, self.d.after(), move || m.targets.iter().try_for_each(|&t| set_device_info(17 /*SET_WCG_STATE*/, m.target_adapter, t, on as u32)));
        }
        let Some((all, files)) = self.c.get().clone() else { return };
        let mine = all.into_iter().find(|c| c.gdi == m.gdi).unwrap_or(Profiles { gdi: m.gdi.clone(), list: vec![], default: String::new(), scope: 0 });
        let after = again(&self.c, hwnd, read_color);
        let (adapter, source, advanced) = (m.target_adapter, m.source, m.color.advanced);
        if id == ADD {
            let mut names = vec![tr!("Choose a file...").to_string()];
            names.extend(files.iter().cloned());
            let f = vec![crate::dialogs::Field::choice(tr!("Profile:"), names.clone(), 0)];
            let Some(r) = crate::dialogs::form(hwnd, tr!("Add a color profile"), tr!("The profile is used on this display right away."), f, tr!("Add")) else { return };
            let file = match r[0].index() {
                0 => match pick_file(hwnd, tr!("Add a color profile"), tr!("Color profiles"), "*.icc;*.icm") {
                    Some(f) => f,
                    None => return,
                },
                n => names[n].clone(),
            };
            return run(hwnd, after, move || {
                let name = file_name(&file).to_string();
                // a file is copied to the folder of installed profiles
                if name != file && unsafe { InstallColorProfileW(std::ptr::null(), wz(&file).as_ptr()) } == 0 && !run_elevated("display", &["profile", &file]) {
                    return Err(tr!("The color profile couldn't be installed.").into());
                }
                own_profiles(&m, &mine);
                hr(unsafe { ColorProfileAddDisplayAssociation(1, wz(&name).as_ptr(), adapter, source, 1, advanced as BOOL) }, tr!("The color profile couldn't be added to this display."))
            });
        }
        let Some(name) = id.checked_sub(PROFILE).and_then(|n| mine.list.get(n as usize)).cloned() else { return };
        match choose(hwnd, x, y, &[tr!("Set as default").to_string(), tr!("Remove from this display").to_string()], None) {
            Some(0) => run(hwnd, after, move || {
                own_profiles(&m, &mine);
                hr(unsafe { ColorProfileSetDisplayDefaultAssociation(1, wz(&name).as_ptr(), 0, sub_type(advanced), adapter, source) }, tr!("The color profile couldn't be set."))
            }),
            Some(1) if crate::dialogs::confirm(hwnd, tr!("Color profile"), &tf!("Remove {0} from this display? The file stays installed.", name)) => run(hwnd, after, move || {
                own_profiles(&m, &mine);
                hr(unsafe { ColorProfileRemoveDisplayAssociation(1, wz(&name).as_ptr(), adapter, source, advanced as BOOL) }, tr!("The color profile couldn't be removed."))
            }),
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ graphics
/// Values are lists of `Name=value;`.
fn token<'a>(s: &'a str, key: &str) -> Option<&'a str> {
    s.split(';').filter_map(|t| t.split_once('=')).find(|t| t.0.trim().eq_ignore_ascii_case(key)).map(|t| t.1.trim())
}
fn with_token(s: &str, key: &str, value: Option<&str>) -> String {
    let mut v: Vec<String> = s.split(';').map(str::trim).filter(|t| !t.is_empty() && !t.split('=').next().unwrap_or("").trim().eq_ignore_ascii_case(key)).map(String::from).collect();
    v.extend(value.map(|x| format!("{key}={x}")));
    v.iter().map(|t| format!("{t};")).collect()
}
fn gpu_value(name: &str) -> String {
    reg_get_string(HKEY_CURRENT_USER, GPU_KEY, name).unwrap_or_default()
}
fn global(key: &str, default: bool) -> bool {
    token(&gpu_value(GPU_GLOBAL), key).and_then(|v| v.parse::<i64>().ok()).map_or(default, |v| v != 0)
}
fn save_gpu(name: &str, key: &str, value: Option<&str>) {
    let ok = reg_set_string(HKEY_CURRENT_USER, GPU_KEY, name, &with_token(&gpu_value(name), key, value));
    say(if ok { "" } else { tr!("The setting wasn't saved.") });
}
fn set_global(key: &str, value: Option<&str>) {
    save_gpu(GPU_GLOBAL, key, value);
}

#[derive(Clone)]
struct Gpu {
    name: String,
    /// `vendor&device&subsystem` in hexadecimal, as the preferences name it
    key: String,
    luid: Luid,
}
#[derive(Clone, Default)]
struct Graphics {
    gpus: Vec<Gpu>,
    fast: String,
    saving: String,
    /// Hardware-accelerated scheduling: on now. None when no GPU supports it.
    scheduling: Option<bool>,
    vrr: bool,
    /// Value name, label, value.
    apps: Vec<(String, String, String)>,
    /// Store apps: name, id.
    store: Vec<(String, String)>,
}
/// DXGI_ADAPTER_DESC1
#[repr(C)]
struct AdapterDesc {
    name: [u16; 128],
    vendor: u32,
    device: u32,
    subsys: u32,
    revision: u32,
    memory: [usize; 3],
    luid: Luid,
    flags: u32,
}
/// The GPUs in the order of a preference (0 none, 1 power saving, 2 performance), and whether
/// tearing (what variable refresh rate needs) works.
fn read_gpus(pref: u32) -> (Vec<Gpu>, bool) {
    let mut v: Vec<Gpu> = vec![];
    let iid_factory6 = winrt::iid("c1b6694f-ff09-44a9-b03c-77900a0a1d17");
    let iid_adapter1 = winrt::iid("29038f61-3839-4626-91fd-086879011a05");
    unsafe {
        let mut p = std::ptr::null_mut();
        if CreateDXGIFactory1(&iid_factory6, &mut p) < 0 || p.is_null() {
            return (v, false);
        }
        let f = Com(p);
        for i in 0..16 {
            // IDXGIFactory6::EnumAdapterByGpuPreference
            let next: unsafe extern "system" fn(*mut c_void, u32, u32, *const GUID, *mut *mut c_void) -> HRESULT = f.f(29);
            let mut a = std::ptr::null_mut();
            if next(f.0, i, pref, &iid_adapter1, &mut a) < 0 || a.is_null() {
                break;
            }
            let a = Com(a);
            // IDXGIAdapter1::GetDesc1; flag 2 = software
            let desc: unsafe extern "system" fn(*mut c_void, *mut AdapterDesc) -> HRESULT = a.f(10);
            let mut d: AdapterDesc = zeroed();
            if desc(a.0, &mut d) >= 0 && d.flags & 2 == 0 {
                v.push(Gpu { name: from_wz(&d.name), key: format!("{:X}&{:X}&{:X}", d.vendor, d.device, d.subsys), luid: d.luid });
            }
        }
        // IDXGIFactory5::CheckFeatureSupport(DXGI_FEATURE_PRESENT_ALLOW_TEARING)
        let feature: unsafe extern "system" fn(*mut c_void, u32, *mut BOOL, u32) -> HRESULT = f.f(28);
        let mut tearing: BOOL = 0;
        let ok = feature(f.0, 0, &mut tearing, 4) >= 0 && tearing != 0;
        (v, ok)
    }
}
/// D3DKMT_WDDM_2_7_CAPS: hardware scheduling supported (bit 0), enabled (bit 1).
fn scheduling(luid: Luid) -> Option<bool> {
    unsafe {
        let mut o = KmtOpen { luid, h: 0 };
        if D3DKMTOpenAdapterFromLuid(&mut o) != 0 {
            return None;
        }
        let mut caps = 0u32;
        let mut q = KmtQuery { h: o.h, kind: 70, data: &mut caps as *mut _ as *mut c_void, size: 4 };
        let r = D3DKMTQueryAdapterInfo(&mut q);
        D3DKMTCloseAdapter(&o.h);
        (r == 0 && caps & 1 != 0).then_some(caps & 2 != 0)
    }
}
/// The packaged apps of shell:AppsFolder.
fn store_apps() -> Vec<(String, String)> {
    let mut v = vec![];
    unsafe {
        let mut pidl = std::ptr::null_mut();
        if SHGetKnownFolderIDList(&folders::APPS_FOLDER, 0, 0, &mut pidl) != 0 || pidl.is_null() {
            return v;
        }
        let mut psf = std::ptr::null_mut();
        let r = SHBindToObject(std::ptr::null_mut(), pidl, std::ptr::null_mut(), &crate::fileops::IID_ISHELLFOLDER, &mut psf);
        ILFree(pidl);
        if r != 0 || psf.is_null() {
            return v;
        }
        let sf = Com(psf);
        let name = |child: *const c_void, flags: u32| {
            let get: unsafe extern "system" fn(*mut c_void, *const c_void, u32, *mut STRRET) -> HRESULT = sf.f(11);
            let mut s: STRRET = zeroed();
            let mut out = std::ptr::null_mut();
            if get(sf.0, child, flags, &mut s) != 0 || StrRetToStrW(&mut s, child, &mut out) != 0 {
                return String::new();
            }
            take_cotask_str(out)
        };
        let objects: unsafe extern "system" fn(*mut c_void, HWND, u32, *mut *mut c_void) -> HRESULT = sf.f(4);
        let mut e = std::ptr::null_mut();
        if objects(sf.0, 0, 0x20 | 0x40, &mut e) != 0 || e.is_null() {
            return v;
        }
        let e = Com(e);
        loop {
            let next: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void, *mut u32) -> HRESULT = e.f(3);
            let (mut child, mut n) = (std::ptr::null_mut(), 0u32);
            if next(e.0, 1, &mut child, &mut n) != 0 || n == 0 || child.is_null() {
                break;
            }
            let (label, id) = (name(child, 0), name(child, 0x8000 /*SHGDN_FORPARSING*/));
            CoTaskMemFree(child);
            // an app user model id: package family!app
            if id.contains('!') && !id.contains('\\') && !label.is_empty() {
                v.push((label, id));
            }
        }
    }
    v.sort_by_key(|a| a.0.to_lowercase());
    v
}
fn read_gpu() -> Graphics {
    let (gpus, vrr) = read_gpus(0);
    let first = |pref| read_gpus(pref).0.first().map(|g| g.name.clone()).unwrap_or_default();
    let states: Vec<bool> = gpus.iter().filter_map(|g| scheduling(g.luid)).collect();
    let store = store_apps();
    let mut apps: Vec<_> = reg_values(HKEY_CURRENT_USER, GPU_KEY, false)
        .into_iter()
        .filter(|(n, _)| !n.is_empty() && !n.eq_ignore_ascii_case(GPU_GLOBAL))
        .map(|(n, v)| {
            let label = match store.iter().find(|s| s.1.eq_ignore_ascii_case(&n)) {
                Some(s) => s.0.clone(),
                None => crate::audio::core::file_description(&n).filter(|d| !d.trim().is_empty()).unwrap_or_else(|| file_name(&n).to_string()),
            };
            (n, label, v)
        })
        .collect();
    apps.sort_by_key(|a| a.1.to_lowercase());
    Graphics { fast: first(2), saving: first(1), scheduling: (!states.is_empty()).then(|| states.contains(&true)), gpus, vrr, apps, store }
}
impl Graphics {
    fn preference(&self, value: &str) -> String {
        if let Some(k) = token(value, "SpecificAdapter") {
            return self.gpus.iter().find(|g| g.key.eq_ignore_ascii_case(k)).map_or(tr!("Specific GPU").into(), |g| g.name.clone());
        }
        match token(value, "GpuPreference") {
            Some("1") => tr!("Power saving"),
            Some("2") => tr!("High performance"),
            _ => tr!("Let Windows decide"),
        }
        .into()
    }
    /// The settings of an app besides its GPU.
    fn details(value: &str) -> String {
        let hdr = autohdr::read(token(value, "AutoHDREnable")).map(|on| if on { tr!("Auto HDR on") } else { tr!("Auto HDR off") });
        let windowed = (token(value, "SwapEffectUpgradeEnable") == Some("0")).then_some(tr!("no optimizations for windowed games"));
        hdr.into_iter().chain(windowed).collect::<Vec<_>>().join(", ")
    }
}
/// Only the apps with this in their name are listed.
static FILTER: Mutex<String> = Mutex::new(String::new());
struct GpuPage {
    g: Load<Graphics>,
    /// With the list of apps (not on "Default graphics settings").
    apps: bool,
}
const WINDOWED: u32 = 1;
const SCHEDULING: u32 = 3;
const VRR: u32 = 4;
const DEFAULT_GPU: u32 = 5;
const ADD_DESKTOP: u32 = 6;
const ADD_STORE: u32 = 7;
const GPU_AUTO_HDR: u32 = 8;
const FIND: u32 = 9;
const APP: u32 = 1000;
impl Native for GpuPage {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        draw_note(p);
        let g = self.g.get();
        let Some(g) = g.as_ref() else { return p.para(tr!("Loading..."), p.t.dim) };
        p.section(tr!("Default settings"));
        p.para(tr!("Restart an app for its changes to apply."), p.t.dim);
        p.native_row(tr!("Optimizations for windowed games"), tr!("Lower latency, and Auto HDR and variable refresh rate for games in a window"), 0, Ctl::Switch(global("SwapEffectUpgradeEnable", false)), true, WINDOWED);
        p.native_row(tr!("Auto HDR"), tr!("Get a better picture from SDR games, on a display with HDR on"), 0, Ctl::Switch(global("AutoHDREnable", false)), true, GPU_AUTO_HDR);
        if g.vrr {
            p.native_row(tr!("Variable refresh rate"), tr!("Smoother games on displays that support it, in games that don't by themselves"), 0, Ctl::Switch(global("VRROptimizeEnable", false)), true, VRR);
        }
        if let Some(now) = g.scheduling {
            // what it will be after a restart
            let set = match reg_get_dword(HKEY_LOCAL_MACHINE, DRIVERS_KEY, "HwSchMode") {
                Some(2) => true,
                Some(1) => false,
                _ => now,
            };
            let desc = if set != now { tr!("Restart your PC to finish this change") } else { tr!("Lower latency and better performance. Changing it needs a restart.") };
            p.native_row(tr!("Hardware-accelerated GPU scheduling"), desc, 0, Ctl::Switch(set), true, SCHEDULING);
        }
        if g.gpus.len() > 1 {
            let v = gpu_value(GPU_GLOBAL);
            let cur = token(&v, "HighPerfAdapter").and_then(|k| g.gpus.iter().find(|x| x.key.eq_ignore_ascii_case(k)));
            p.native_row(tr!("Default high performance GPU"), tr!("For apps set to High performance"), 0, Ctl::Combo(cur.map_or(tr!("Let Windows decide").into(), |c| c.name.clone())), true, DEFAULT_GPU);
        }
        if !self.apps {
            return;
        }
        p.section(tr!("Custom settings for apps"));
        if !g.saving.is_empty() {
            p.kv(tr!("Power saving GPU"), &g.saving);
            p.kv(tr!("High performance GPU"), &g.fast);
        }
        p.native_row(tr!("Add a desktop app"), tr!("Choose its program file (.exe)"), 0, Ctl::Button(tr!("Browse").into()), true, ADD_DESKTOP);
        if !g.store.is_empty() {
            p.native_row(tr!("Add a Microsoft Store app"), "", 0, Ctl::Button(tr!("Choose").into()), true, ADD_STORE);
        }
        let find = FILTER.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if g.apps.len() > 8 || !find.is_empty() {
            p.native_row(tr!("Find an app"), "", 0, Ctl::Edit(if find.is_empty() { tr!("All apps").into() } else { find.clone() }), true, FIND);
        }
        let find = find.to_lowercase();
        for (i, (name, label, value)) in g.apps.iter().enumerate().filter(|(_, a)| a.1.to_lowercase().contains(&find) || a.0.to_lowercase().contains(&find)) {
            let more = Graphics::details(value);
            let desc = if more.is_empty() { name.clone() } else { format!("{name} ({more})") };
            p.native_row(label, &desc, 0, Ctl::Combo(g.preference(value)), true, APP + i as u32);
        }
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let flip = |k: &str| set_global(k, Some(if global(k, false) { "0" } else { "1" }));
        match id {
            WINDOWED => return flip("SwapEffectUpgradeEnable"),
            GPU_AUTO_HDR => return flip("AutoHDREnable"),
            VRR => return flip("VRROptimizeEnable"),
            _ => {}
        }
        // a copy: the popups paint the page, which locks it
        let Some(g) = self.g.get().clone() else { return };
        let reload = again(&self.g, hwnd, read_gpu);
        match id {
            SCHEDULING => {
                let set = reg_get_dword(HKEY_LOCAL_MACHINE, DRIVERS_KEY, "HwSchMode").map_or(g.scheduling == Some(true), |v| v == 2);
                run_admin(hwnd, reload, "hwsch", if set { "1" } else { "2" }.into());
            }
            DEFAULT_GPU => {
                let mut names = vec![tr!("Let Windows decide").to_string()];
                names.extend(g.gpus.iter().map(|g| g.name.clone()));
                let v = gpu_value(GPU_GLOBAL);
                let cur = token(&v, "HighPerfAdapter").and_then(|k| g.gpus.iter().position(|x| x.key.eq_ignore_ascii_case(k))).map_or(0, |i| i + 1);
                if let Some(n) = choose(hwnd, x, y, &names, Some(cur)) {
                    set_global("HighPerfAdapter", n.checked_sub(1).map(|i| g.gpus[i].key.as_str()));
                    reload();
                }
            }
            FIND => {
                let old = FILTER.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(s) = crate::dialogs::prompt(hwnd, tr!("Graphics"), tr!("Show the apps with this in their name (empty for all):"), &old) {
                    *FILTER.lock().unwrap_or_else(|e| e.into_inner()) = s.trim().to_string();
                }
            }
            ADD_DESKTOP => {
                if let Some(f) = pick_file(hwnd, tr!("Add an app"), tr!("Programs"), "*.exe") {
                    if gpu_value(&f).is_empty() {
                        save_gpu(&f, "GpuPreference", Some("0"));
                    }
                    reload();
                }
            }
            ADD_STORE => {
                let f = vec![crate::dialogs::Field::choice(tr!("App:"), g.store.iter().map(|s| s.0.clone()).collect(), 0)];
                let Some(r) = crate::dialogs::form(hwnd, tr!("Add a Microsoft Store app"), "", f, tr!("Add")) else { return };
                if let Some(a) = g.store.get(r[0].index()) {
                    if gpu_value(&a.1).is_empty() {
                        save_gpu(&a.1, "GpuPreference", Some("0"));
                    }
                    reload();
                }
            }
            _ => {
                let Some((name, label, value)) = id.checked_sub(APP).and_then(|i| g.apps.get(i as usize)) else { return };
                let with = |s: &str, gpu: &str| if gpu.is_empty() { s.to_string() } else { format!("{s} ({gpu})") };
                let specific = token(value, "SpecificAdapter");
                let pref = token(value, "GpuPreference").unwrap_or("0");
                let item = |id: u32, s: &str, on: bool| PItem::new(id, &s.replace('&', "&&"), Icon::None).checked(on);
                let mut items = vec![
                    item(1, tr!("Let Windows decide"), specific.is_none() && !matches!(pref, "1" | "2")),
                    item(2, &with(tr!("Power saving"), &g.saving), specific.is_none() && pref == "1"),
                    item(3, &with(tr!("High performance"), &g.fast), specific.is_none() && pref == "2"),
                ];
                if g.gpus.len() > 1 {
                    items.extend(g.gpus.iter().enumerate().map(|(i, x)| item(100 + i as u32, &x.name, specific.is_some_and(|k| k.eq_ignore_ascii_case(&x.key)))));
                }
                let plain = token(value, "SwapEffectUpgradeEnable") == Some("0");
                let hdr = token(value, "AutoHDREnable");
                let own = autohdr::read(hdr);
                items.push(PItem::sep());
                items.push(item(6, &tf!("Auto HDR: same as for all apps ({0})", if global("AutoHDREnable", false) { tr!("on") } else { tr!("off") }), own.is_none()));
                items.push(item(7, tr!("Auto HDR: on"), own == Some(true)));
                items.push(item(8, tr!("Auto HDR: off"), own == Some(false)));
                items.push(PItem::sep());
                // Auto HDR in a window needs them
                items.push(item(4, tr!("Don't use optimizations for windowed games"), plain && own != Some(true)).enabled(own != Some(true)));
                items.push(PItem::sep());
                items.push(item(5, tr!("Remove"), false));
                match track(hwnd, x, y, items, &mut |_| vec![], false) {
                    Some(n @ 1..=3) => {
                        save_gpu(name, "SpecificAdapter", None);
                        save_gpu(name, "GpuPreference", Some(["0", "1", "2"][n as usize - 1]));
                    }
                    Some(4) => save_gpu(name, "SwapEffectUpgradeEnable", if plain { None } else { Some("0") }),
                    Some(6) => save_gpu(name, "AutoHDREnable", None),
                    Some(n @ 7..=8) => {
                        let v = autohdr::write(hdr, n == 7);
                        save_gpu(name, "AutoHDREnable", v.as_deref());
                        if n == 7 && plain {
                            save_gpu(name, "SwapEffectUpgradeEnable", None);
                        }
                    }
                    Some(5) => {
                        if !crate::dialogs::confirm(hwnd, tr!("Graphics"), &tf!("Remove the graphics settings of {0}? The app itself stays.", label)) {
                            return;
                        }
                        reg_delete_value(HKEY_CURRENT_USER, GPU_KEY, name);
                    }
                    Some(n) if n >= 100 => {
                        let Some(x) = g.gpus.get(n as usize - 100) else { return };
                        save_gpu(name, "SpecificAdapter", Some(&x.key));
                        // the mark Windows writes next to a GPU of one's choice
                        save_gpu(name, "GpuPreference", Some("1073741824"));
                    }
                    _ => return,
                }
                reload();
            }
        }
    }
}

// ------------------------------------------------------------------ projecting to this PC
#[derive(Clone, Copy)]
struct CastIn {
    installed: bool,
    blocked: bool,
    /// Index in WHERE.
    discovery: usize,
    always_ask: bool,
    pin: usize,
    plugged: bool,
}
const WHERE: [&str; 3] = ["Available everywhere on secure networks", "Available everywhere", "Always off"];
const ASK: [&str; 2] = ["First time only", "Every time a connection is requested"];
const PIN: [&str; 3] = ["Never", "First time", "Always"];
fn read_projecting() -> CastIn {
    let m = |name: &str| reg_get_dword(HKEY_LOCAL_MACHINE, MIRACAST_KEY, name);
    let off = reg_get_dword(HKEY_LOCAL_MACHINE, PLAYTO_KEY, "AutoEnabled").unwrap_or(0) == 0;
    CastIn {
        installed: is_dir(&expand_env("%WINDIR%\\SystemApps\\Microsoft.PPIProjection_cw5n1h2txyewy")),
        blocked: reg_get_dword(HKEY_LOCAL_MACHINE, "SOFTWARE\\Policies\\Microsoft\\Windows\\Connect", "AllowProjectionToPC") == Some(0),
        discovery: if off { 2 } else { (m("NetworkQualificationEnabled").unwrap_or(1) == 0) as usize },
        always_ask: m("ConsentToast") != Some(1),
        pin: match m("Primary Authorization Method") {
            Some(2) => 1,
            Some(3) => 2,
            _ => 0,
        },
        plugged: m("EnabledOnACOnly").unwrap_or(1) == 1,
    }
}
struct Projecting(Load<CastIn>);
static INSTALLING: AtomicBool = AtomicBool::new(false);
impl Native for Projecting {
    fn replaces(&self) -> bool {
        true
    }
    fn draw(&self, p: &mut Pen) {
        draw_note(p);
        let Some(r) = *self.0.get() else { return p.para(tr!("Loading..."), p.t.dim) };
        p.para(tr!("Project your Windows phone, PC or Android device to this screen, and use this PC's keyboard, mouse and other devices with it."), p.t.dim);
        if r.blocked {
            p.para(tr!("Your organization doesn't allow projecting to this PC."), p.t.danger);
        }
        let busy = INSTALLING.load(Ordering::Relaxed);
        if !r.installed {
            let desc = if busy { tr!("Installing. This can take a few minutes...") } else { tr!("Projecting to this PC needs the \"Wireless Display\" optional feature, which Windows downloads") };
            p.native_row(tr!("Wireless Display"), desc, 0, Ctl::Button(tr!("Install").into()), !busy, 1);
            p.nav_row(tr!("Optional features"), "", 0, go("OptionalFeatures2"));
        }
        let on = r.installed && !r.blocked;
        p.native_row(tr!("Some Windows and Android devices can project to this PC when you say it's OK"), "", 0, Ctl::Combo(WHERE[r.discovery].into()), on, 2);
        let more = on && r.discovery != 2;
        p.native_row(tr!("Ask to project to this PC"), "", 0, Ctl::Combo(ASK[r.always_ask as usize].into()), more, 3);
        p.native_row(tr!("Require PIN for pairing"), "", 0, Ctl::Combo(PIN[r.pin].into()), more, 4);
        p.native_row(tr!("This PC can be discovered for projection only when it's plugged into a power source"), "", 0, Ctl::Switch(r.plugged), more, 5);
        if on {
            p.nav_row(tr!("Launch the Connect app to project to this PC"), "", 0, open("ms-playto-miracast://"));
        }
        let (mut name, mut n) = ([0u16; 64], 64u32);
        unsafe { GetComputerNameW(name.as_mut_ptr(), &mut n) };
        p.nav_row(tr!("PC name"), &from_wz(&name), 0, go("PCSystemAboutPageControlPanelSystem2"));
    }
    fn act(&mut self, id: u32, hwnd: HWND, x: i32, y: i32) {
        let Some(r) = *self.0.get() else { return };
        let after = again(&self.0, hwnd, read_projecting);
        let pick = |v: &[&str], cur: usize| choose(hwnd, x, y, &v.iter().map(|s| s.to_string()).collect::<Vec<_>>(), Some(cur)).filter(|&i| i != cur);
        match id {
            1 if !INSTALLING.swap(true, Ordering::SeqCst) => run(hwnd, after, || {
                let ok = run_elevated("display", &["connect", "1"]);
                INSTALLING.store(false, Ordering::SeqCst);
                if ok { Ok(()) } else { Err(tr!("The Wireless Display feature wasn't installed.").into()) }
            }),
            2 => {
                if let Some(i) = pick(&WHERE, r.discovery) {
                    run_admin(hwnd, after, "discovery", i.to_string());
                }
            }
            3 => {
                if let Some(i) = pick(&ASK, r.always_ask as usize) {
                    run_admin(hwnd, after, "consent", (i + 1).to_string());
                }
            }
            4 => {
                if let Some(i) = pick(&PIN, r.pin) {
                    run_admin(hwnd, after, "pin", i.to_string());
                }
            }
            5 => run_admin(hwnd, after, "plugged", (!r.plugged as u32).to_string()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn night_light_blobs_round_trip() {
        // as Windows writes them: hours 21 to 7, nothing scheduled; and an empty state
        let settings = [0x43, 0x42, 1, 0, 0x0A, 2, 1, 0, 0x2A, 6, 0xA1, 0xED, 0xCA, 0xCA, 6, 0x2A, 0x2B, 0x0E, 0x15, 0x43, 0x42, 1, 0, 0xCA, 0x14, 0x0E, 0x15, 0, 0xCA, 0x1E, 0x0E, 7, 0, 0xCA, 0x32, 0, 0xCA, 0x3C, 0, 0, 0, 0, 0];
        let (mut v, time) = open_blob(&settings).unwrap();
        assert_eq!(close_blob(&v, time), settings);
        assert_eq!((read_time(&v, 20), read_time(&v, 30)), (Some((21, 0)), Some((7, 0))));
        put(&mut v, 40, Some((I16_T, varint(4000 * 2))));
        put(&mut v, 20, Some(write_time((0, 30))));
        let (w, _) = open_blob(&close_blob(&v, time)).unwrap();
        assert_eq!(w.iter().map(|f| f.id).collect::<Vec<_>>(), [20, 30, 40, 50, 60]);
        assert_eq!(read_time(&w, 20), Some((0, 30)));
        assert!(open_blob(&settings[..20]).is_none());
    }

    #[test]
    fn arranging_leaves_no_overlap() {
        let r = [gfx::rcw(0, 0, 100, 50), gfx::rcw(100, 0, 100, 50), gfx::rcw(200, 0, 100, 50)];
        assert_eq!(arrange(&r, 2, 0, Side::Right), [(0, 0), (200, 0), (100, 0)]);
        assert_eq!(arrange(&r, 1, 0, Side::Left), [(0, 0), (-100, 0), (100, 0)]);
    }

    #[test]
    fn preference_tokens() {
        assert_eq!(token("AutoHDREnable=0;VRROptimizeEnable=1;", "vrroptimizeenable"), Some("1"));
        assert_eq!(with_token("A=1;B=2;", "A", Some("3")), "B=2;A=3;");
        assert_eq!(with_token("A=1;", "A", None), "");
        assert_eq!(parse_clock("9:30 pm"), Some((21, 30)));
        assert_eq!(parse_clock("12 am"), Some((0, 0)));
        assert_eq!(parse_clock("25:00"), None);
    }
}
