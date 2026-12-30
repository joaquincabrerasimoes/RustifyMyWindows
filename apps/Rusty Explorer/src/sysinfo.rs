//! System status for the tray widgets: master volume (Core Audio), network
//! connectivity (Network List Manager + interface type) and battery.
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

const CLSID_MMDEVICEENUMERATOR: GUID = guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_IMMDEVICEENUMERATOR: GUID = guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_IAUDIOENDPOINTVOLUME: GUID = guid(0x5CDF2C82, 0x841E, 0x4546, [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A]);
const CLSID_NETWORKLISTMANAGER: GUID = guid(0xDCB00C01, 0x570F, 0x4A9B, [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B]);
const IID_INETWORKLISTMANAGER: GUID = guid(0xDCB00000, 0x570F, 0x4A9B, [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B]);

/// Default render endpoint volume control. Re-created when the default device changes.
pub struct Volume {
    ep: Com,
    acquired: std::time::Instant,
}

impl Volume {
    pub fn new() -> Volume {
        let mut v = Volume { ep: Com::null(), acquired: std::time::Instant::now() };
        v.acquire();
        v
    }
    fn acquire(&mut self) {
        self.ep = Com::null();
        self.acquired = std::time::Instant::now();
        unsafe {
            let mut en: *mut c_void = std::ptr::null_mut();
            if CoCreateInstance(&CLSID_MMDEVICEENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMMDEVICEENUMERATOR, &mut en) != 0 || en.is_null() {
                return;
            }
            let en = Com(en);
            let mut dev: *mut c_void = std::ptr::null_mut();
            // GetDefaultAudioEndpoint(eRender, eMultimedia, &dev)
            type GetDef = unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT;
            if en.f::<GetDef>(4)(en.0, 0, 1, &mut dev) != 0 || dev.is_null() {
                return;
            }
            let dev = Com(dev);
            type Activate = unsafe extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> HRESULT;
            let mut ep: *mut c_void = std::ptr::null_mut();
            if dev.f::<Activate>(3)(dev.0, &IID_IAUDIOENDPOINTVOLUME, CLSCTX_ALL, std::ptr::null_mut(), &mut ep) == 0 && !ep.is_null() {
                self.ep = Com(ep);
            }
        }
    }
    /// Refresh the endpoint every few seconds so default-device switches are followed.
    pub fn tick(&mut self) {
        if self.ep.is_null() || self.acquired.elapsed().as_secs() >= 5 {
            self.acquire();
        }
    }
    pub fn available(&self) -> bool {
        !self.ep.is_null()
    }
    /// (level 0..=1, muted)
    pub fn get(&self) -> Option<(f32, bool)> {
        if self.ep.is_null() {
            return None;
        }
        unsafe {
            type GetScalar = unsafe extern "system" fn(*mut c_void, *mut f32) -> HRESULT;
            type GetMute = unsafe extern "system" fn(*mut c_void, *mut BOOL) -> HRESULT;
            let mut lvl = 0f32;
            let mut mute: BOOL = 0;
            if self.ep.f::<GetScalar>(9)(self.ep.0, &mut lvl) != 0 {
                return None;
            }
            self.ep.f::<GetMute>(15)(self.ep.0, &mut mute);
            Some((lvl, mute != 0))
        }
    }
    pub fn set_level(&self, v: f32) {
        if self.ep.is_null() {
            return;
        }
        unsafe {
            type SetScalar = unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> HRESULT;
            self.ep.f::<SetScalar>(7)(self.ep.0, v.clamp(0.0, 1.0), std::ptr::null());
        }
        if v > 0.0 {
            self.set_mute(false);
        }
    }
    pub fn set_mute(&self, m: bool) {
        if self.ep.is_null() {
            return;
        }
        unsafe {
            type SetMute = unsafe extern "system" fn(*mut c_void, BOOL, *const GUID) -> HRESULT;
            self.ep.f::<SetMute>(14)(self.ep.0, m as BOOL, std::ptr::null());
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Net {
    None,
    Local,
    Wifi,
    Ethernet,
}

pub struct Network {
    nlm: Com,
}

#[repr(C)]
struct MIB_IFROW {
    wsz_name: [u16; 256],
    index: u32,
    if_type: u32,
    rest: [u8; 860 - 520],
}

impl Network {
    pub fn new() -> Network {
        let mut p: *mut c_void = std::ptr::null_mut();
        unsafe { CoCreateInstance(&CLSID_NETWORKLISTMANAGER, std::ptr::null_mut(), CLSCTX_ALL, &IID_INETWORKLISTMANAGER, &mut p) };
        Network { nlm: Com(p) }
    }
    pub fn status(&self) -> Net {
        let mut internet = true;
        let mut any = true;
        if !self.nlm.is_null() {
            unsafe {
                type GetConn = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
                let mut c = 0u32;
                if self.nlm.f::<GetConn>(13)(self.nlm.0, &mut c) == 0 {
                    internet = c & (0x40 | 0x400) != 0;
                    any = c & !(0x1 | 0x10) != 0 && c != 0;
                }
            }
        }
        if !any {
            return Net::None;
        }
        // Interface used to reach the internet (8.8.8.8): Wi-Fi or wired.
        let mut idx = 0u32;
        let ok = unsafe { GetBestInterface(u32::from_le_bytes([8, 8, 8, 8]), &mut idx) } == 0;
        if !ok {
            return if internet { Net::Ethernet } else { Net::Local };
        }
        let mut row: MIB_IFROW = zeroed();
        row.index = idx;
        let ty = if unsafe { GetIfEntry(&mut row as *mut _ as *mut c_void) } == 0 { row.if_type } else { 6 };
        if !internet {
            return Net::Local;
        }
        if ty == 71 {
            Net::Wifi
        } else {
            Net::Ethernet
        }
    }
}

/// What the battery is doing, for the battery panel.
pub fn battery_status() -> String {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) };
    if s.ACLineStatus == 1 {
        return if s.BatteryFlag != 255 && s.BatteryFlag & 8 != 0 { tr!("Charging").into() } else { tr!("Plugged in").into() };
    }
    match s.BatteryLifeTime {
        u32::MAX => tr!("On battery").into(),
        t if t >= 3600 => tf!("{0} h {1} min left", t / 3600, t % 3600 / 60),
        t => tf!("{0} min left", t / 60),
    }
}

/// (percent, charging) when the machine has a battery. RE_FAKE_BATTERY=<percent>
/// pretends there is one, to see its icon and panel on a desktop computer.
pub fn battery() -> Option<(u8, bool)> {
    if let Some(p) = std::env::var("RE_FAKE_BATTERY").ok().and_then(|v| v.parse::<u8>().ok()) {
        return Some((p.min(100), false));
    }
    let mut s = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return None;
    }
    if s.BatteryFlag == 128 || s.BatteryFlag == 255 || s.BatteryLifePercent > 100 {
        return None;
    }
    Some((s.BatteryLifePercent, s.ACLineStatus == 1))
}
