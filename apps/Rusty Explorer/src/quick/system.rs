//! Small system toggles of Quick Settings: night light (CloudStore registry
//! blob), energy saver state, display projection mode (topology), monitor
//! brightness over DDC/CI (dxva2).
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

// ---------------------------------------------------------------- night light

const NIGHT_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CloudStore\\Store\\DefaultAccount\\Current\\default$windows.data.bluelightreduction.bluelightreductionstate\\windows.data.bluelightreduction.bluelightreductionstate";

/// Layout of the state blob:
/// `43 42 01 00 | 0A 02 01 00 | 2A 06 <varint unix time> | 2A 2B 0E <len> | 43 42 01 00 [02 01] ... 00`.
/// The inner record starts with the "CB" header; a `02 01` field right after
/// it means night light is on.
fn night_inner(d: &[u8]) -> Option<(usize, usize)> {
    if d.len() < 10 || d[0..4] != [0x43, 0x42, 0x01, 0x00] || d[8] != 0x2A || d[9] != 0x06 {
        return None;
    }
    // skip the varint timestamp
    let mut i = 10;
    while i < d.len() && d[i] & 0x80 != 0 {
        i += 1;
    }
    i += 1;
    if i + 4 > d.len() || d[i..i + 3] != [0x2A, 0x2B, 0x0E] {
        return None;
    }
    let len_at = i + 3;
    let start = len_at + 1;
    let len = d[len_at] as usize;
    if start + len > d.len() || len < 4 || d[start..start + 4] != [0x43, 0x42, 0x01, 0x00] {
        return None;
    }
    Some((len_at, start))
}

/// Night light on? None when the blob is missing or not understood.
pub fn night_light_parse(d: &[u8]) -> Option<bool> {
    let (len_at, start) = night_inner(d)?;
    let len = d[len_at] as usize;
    Some(len >= 6 && d[start + 4] == 0x02 && d[start + 5] == 0x01)
}

fn varint(mut v: u64) -> Vec<u8> {
    let mut o = vec![];
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 {
            o.push(b);
            return o;
        }
        o.push(b | 0x80);
    }
}

/// The blob with night light switched on or off and the timestamp set to `now`.
pub fn night_light_set_blob(d: &[u8], on: bool, now: u64) -> Option<Vec<u8>> {
    let cur = night_light_parse(d)?;
    let (len_at, start) = night_inner(d)?;
    let mut v = d.to_vec();
    if cur != on {
        if on {
            v.splice(start + 4..start + 4, [0x02, 0x01]);
            v[len_at] = v[len_at].checked_add(2)?;
        } else {
            v.drain(start + 4..start + 6);
            v[len_at] -= 2;
        }
    }
    // Replace the timestamp (same encoded length only, so offsets hold).
    let mut end = 10;
    while end < v.len() && v[end] & 0x80 != 0 {
        end += 1;
    }
    end += 1;
    let ts = varint(now);
    if ts.len() == end - 10 {
        v[10..end].copy_from_slice(&ts);
    }
    Some(v)
}

pub fn night_light() -> Option<bool> {
    night_light_parse(&reg_get_binary(HKEY_CURRENT_USER, NIGHT_KEY, "Data")?)
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    fn RegSetKeyValueW(key: HKEY, sub: *const u16, name: *const u16, ty: u32, data: *const c_void, n: u32) -> i32;
}

pub fn set_night_light(on: bool) -> bool {
    let Some(d) = reg_get_binary(HKEY_CURRENT_USER, NIGHT_KEY, "Data") else { return false };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|x| x.as_secs()).unwrap_or(0);
    let Some(v) = night_light_set_blob(&d, on, now) else { return false };
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wz(NIGHT_KEY).as_ptr(), wz("Data").as_ptr(), 3 /*REG_BINARY*/, v.as_ptr() as *const c_void, v.len() as u32) == 0 }
}

// ---------------------------------------------------------------- energy saver

/// Energy (battery) saver on, from SYSTEM_POWER_STATUS.SystemStatusFlag.
pub fn energy_saver() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.SystemStatusFlag == 1 }
}

// ---------------------------------------------------------------- projection

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(flags: u32, np: *mut u32, paths: *mut u8, nm: *mut u32, modes: *mut u8, topology: *mut u32) -> i32;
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
    shell_exec(0, &expand_env("%WINDIR%\\System32\\DisplaySwitch.exe"), p.switch_arg(), None, None);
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

#[cfg(test)]
mod tests {
    use super::*;

    // Blob shapes as Windows writes them (timestamp bytes arbitrary).
    const OFF: [u8; 27] = [0x43, 0x42, 0x01, 0x00, 0x0a, 0x02, 0x01, 0x00, 0x2a, 0x06, 0xe3, 0xb2, 0xdd, 0xcc, 0x06, 0x2a, 0x2b, 0x0e, 0x05, 0x43, 0x42, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00];

    #[test]
    fn night_light_blob_round_trip() {
        assert_eq!(night_light_parse(&OFF), Some(false));
        let on = night_light_set_blob(&OFF, true, 1_700_000_100).unwrap();
        assert_eq!(on.len(), OFF.len() + 2);
        assert_eq!(night_light_parse(&on), Some(true));
        assert_eq!(on[18], 0x07);
        assert_eq!(&on[19..25], &[0x43, 0x42, 0x01, 0x00, 0x02, 0x01]);
        let off = night_light_set_blob(&on, false, 1_700_000_000).unwrap();
        assert_eq!(night_light_parse(&off), Some(false));
        assert_eq!(off.len(), OFF.len());
        assert_eq!(&off[15..], &OFF[15..]);
        // the timestamp was rewritten with the same length
        assert_eq!(&off[10..15], &varint(1_700_000_000)[..]);
        // setting the current state changes nothing but the time
        let same = night_light_set_blob(&OFF, false, 1_700_000_000).unwrap();
        assert_eq!(same.len(), OFF.len());
        // garbage is refused
        assert_eq!(night_light_parse(&[1, 2, 3]), None);
        assert!(night_light_set_blob(&[0x43, 0x42, 0x01, 0x00, 0, 0, 0, 0, 0x2a, 0x06, 0x01, 0x2a, 0x2b, 0x0e, 0x30], true, 5).is_none());
    }

    #[test]
    fn varint_encoding() {
        assert_eq!(varint(1), vec![1]);
        assert_eq!(varint(300), vec![0xAC, 0x02]);
        assert_eq!(varint(1_700_000_000).len(), 5);
    }
}
