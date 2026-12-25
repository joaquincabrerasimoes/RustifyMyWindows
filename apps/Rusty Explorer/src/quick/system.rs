//! Small system toggles of Quick Settings: night light (CloudStore registry
//! blob), energy saver state, display projection mode (topology), monitor
//! brightness over DDC/CI (dxva2).
use crate::sys::*;
use crate::util::*;

// ---------------------------------------------------------------- night light

// The Display page of the Control Panel has the code: one reader and writer of its format.
pub use crate::cpanel::{night_light, set_night_light};

// ---------------------------------------------------------------- energy saver

/// Energy (battery) saver on, from SYSTEM_POWER_STATUS.SystemStatusFlag.
pub fn energy_saver() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.SystemStatusFlag == 1 }
}

#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    fn PowerGetActiveScheme(root: isize, active: *mut *mut GUID) -> u32;
    fn PowerSetActiveScheme(root: isize, scheme: *const GUID) -> u32;
    fn PowerReadACValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerReadDCValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: *mut u32) -> u32;
    fn PowerWriteACValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
    fn PowerWriteDCValueIndex(root: isize, scheme: *const GUID, sub: *const GUID, setting: *const GUID, v: u32) -> u32;
}
const SUB_ENERGYSAVER: GUID = guid(0xde830923, 0xa562, 0x41af, [0xa0, 0x86, 0xe3, 0xa2, 0xc6, 0xba, 0xd2, 0xda]);
/// The charge (percent) at which energy saver turns itself on.
const ESBATTTHRESHOLD: GUID = guid(0xe69653ca, 0xcf7f, 0x4f05, [0xaa, 0x73, 0xcb, 0x83, 0x3f, 0xa9, 0x0a, 0xd4]);

/// Energy saver has no call of its own: it is on while the charge is under the
/// plan's threshold, so 100% turns it on. The old thresholds are kept in the
/// registry to come back to.
pub fn set_energy_saver(on: bool) -> bool {
    const KEY: &str = "Software\\RustyExplorer";
    unsafe {
        let mut p: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(0, &mut p) != 0 || p.is_null() {
            return false;
        }
        let g = *p;
        LocalFree(p as isize);
        let (mut ac, mut dc) = (0u32, 20u32);
        PowerReadACValueIndex(0, &g, &SUB_ENERGYSAVER, &ESBATTTHRESHOLD, &mut ac);
        PowerReadDCValueIndex(0, &g, &SUB_ENERGYSAVER, &ESBATTTHRESHOLD, &mut dc);
        if on {
            if dc < 100 {
                reg_set_string(HKEY_CURRENT_USER, KEY, "EnergySaverBefore", &format!("{ac},{dc}"));
            }
            (ac, dc) = (100, 100);
        } else {
            let old = reg_get_string(HKEY_CURRENT_USER, KEY, "EnergySaverBefore").unwrap_or_default();
            let mut it = old.split(',').filter_map(|x| x.parse::<u32>().ok());
            ac = it.next().filter(|&v| v < 100).unwrap_or(0);
            dc = it.next().filter(|&v| v < 100).unwrap_or(20);
        }
        let a = PowerWriteACValueIndex(0, &g, &SUB_ENERGYSAVER, &ESBATTTHRESHOLD, ac);
        let d = PowerWriteDCValueIndex(0, &g, &SUB_ENERGYSAVER, &ESBATTTHRESHOLD, dc);
        let s = PowerSetActiveScheme(0, &g);
        if a | d | s != 0 {
            warn!("energy saver: {a} {d} {s}");
        }
        a == 0 && d == 0 && s == 0
    }
}

// ---------------------------------------------------------------- projection

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(flags: u32, np: *mut u32, paths: *mut u8, nm: *mut u32, modes: *mut u8, topology: *mut u32) -> i32;
    #[allow(clashing_extern_declarations)] // the Display page declares it with its own types
    fn SetDisplayConfig(np: u32, paths: *const u8, nm: u32, modes: *const u8, flags: u32) -> i32;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Projection {
    PcOnly,
    Duplicate,
    Extend,
    SecondOnly,
}

impl Projection {
    pub const ALL: [Projection; 4] = [Projection::PcOnly, Projection::Duplicate, Projection::Extend, Projection::SecondOnly];
    pub fn label(self) -> &'static str {
        match self {
            Projection::PcOnly => "PC screen only",
            Projection::Duplicate => "Duplicate",
            Projection::Extend => "Extend",
            Projection::SecondOnly => "Second screen only",
        }
    }
    pub fn switch_arg(self) -> &'static str {
        match self {
            Projection::PcOnly => "/internal",
            Projection::Duplicate => "/clone",
            Projection::Extend => "/extend",
            Projection::SecondOnly => "/external",
        }
    }
    fn from_topology(t: u32) -> Option<Projection> {
        match t {
            1 => Some(Projection::PcOnly),
            2 => Some(Projection::Duplicate),
            4 => Some(Projection::Extend),
            8 => Some(Projection::SecondOnly),
            _ => None,
        }
    }
}

/// The current display topology (QDC_DATABASE_CURRENT).
pub fn projection() -> Option<Projection> {
    const QDC_DATABASE_CURRENT: u32 = 4;
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_DATABASE_CURRENT, &mut np, &mut nm) != 0 {
            return None;
        }
        // DISPLAYCONFIG_PATH_INFO = 72 bytes, DISPLAYCONFIG_MODE_INFO = 64 bytes
        let mut paths = vec![0u8; np.max(1) as usize * 72];
        let mut modes = vec![0u8; nm.max(1) as usize * 64];
        let mut topo = 0u32;
        if QueryDisplayConfig(QDC_DATABASE_CURRENT, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), &mut topo) != 0 {
            return None;
        }
        Projection::from_topology(topo)
    }
}

pub fn set_projection(p: Projection) {
    std::thread::spawn(move || {
        // SDC_TOPOLOGY_INTERNAL, _CLONE, _EXTEND, _EXTERNAL, with SDC_APPLY and SDC_PATH_PERSIST_IF_REQUIRED
        let topology = match p {
            Projection::PcOnly => 1,
            Projection::Duplicate => 2,
            Projection::Extend => 4,
            Projection::SecondOnly => 8,
        };
        let r = unsafe { SetDisplayConfig(0, std::ptr::null(), 0, std::ptr::null(), 0x80 | 0x800 | topology) };
        if r != 0 {
            warn!("projection: SetDisplayConfig failed ({r}), trying DisplaySwitch");
            shell_exec(0, &expand_env("%WINDIR%\\System32\\DisplaySwitch.exe"), p.switch_arg(), None, None);
        }
    });
}

// ---------------------------------------------------------------- brightness (DDC/CI)

#[repr(C)]
struct PhysicalMonitor {
    h: HANDLE,
    desc: [u16; 128],
}

lazy_dll! {
    "dxva2.dll";
    fn GetNumberOfPhysicalMonitorsFromHMONITOR(m: HMONITOR, n: *mut u32) -> BOOL = 0;
    fn GetPhysicalMonitorsFromHMONITOR(m: HMONITOR, n: u32, out: *mut PhysicalMonitor) -> BOOL = 0;
    fn DestroyPhysicalMonitors(n: u32, a: *const PhysicalMonitor) -> BOOL = 0;
    fn GetMonitorBrightness(h: HANDLE, min: *mut u32, cur: *mut u32, max: *mut u32) -> BOOL = 0;
    fn SetMonitorBrightness(h: HANDLE, v: u32) -> BOOL = 0;
}

fn with_physical<R>(f: impl FnOnce(&[PhysicalMonitor]) -> R) -> Option<R> {
    unsafe {
        let m = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(m, &mut n) == 0 || n == 0 || n > 8 {
            return None;
        }
        let mut v: Vec<PhysicalMonitor> = (0..n).map(|_| zeroed()).collect();
        if GetPhysicalMonitorsFromHMONITOR(m, n, v.as_mut_ptr()) == 0 {
            return None;
        }
        let r = f(&v);
        DestroyPhysicalMonitors(n, v.as_ptr());
        Some(r)
    }
}

/// Brightness of the primary monitor (0..=100), None when DDC/CI is not supported.
pub fn brightness() -> Option<u32> {
    with_physical(|v| {
        let (mut lo, mut cur, mut hi) = (0u32, 0u32, 0u32);
        (unsafe { GetMonitorBrightness(v[0].h, &mut lo, &mut cur, &mut hi) } != 0 && hi > lo).then(|| ((cur.saturating_sub(lo)) * 100 / (hi - lo)).min(100))
    })
    .flatten()
}

pub fn set_brightness(pct: u32) {
    with_physical(|v| {
        for m in v {
            let (mut lo, mut cur, mut hi) = (0u32, 0u32, 100u32);
            unsafe {
                if GetMonitorBrightness(m.h, &mut lo, &mut cur, &mut hi) != 0 && hi > lo {
                    SetMonitorBrightness(m.h, lo + (hi - lo) * pct.min(100) / 100);
                }
            }
        }
    });
}
