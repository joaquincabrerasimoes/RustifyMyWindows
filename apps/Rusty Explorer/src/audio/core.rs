//! Windows Core Audio through hand-written vtables: endpoints (IMMDevice*),
//! endpoint volume and meters, audio sessions (IAudioSessionManager2) and the
//! two undocumented policy interfaces used by the Windows sound settings:
//! IPolicyConfig (default device) and IAudioPolicyConfigFactory (per-app device).
//!
//! All objects are used on the thread that created them (the shell thread).
use super::Master;
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;
use std::cell::RefCell;
use std::time::Instant;

const CLSID_MMDEVICEENUMERATOR: GUID = guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const IID_IMMDEVICEENUMERATOR: GUID = guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const IID_IAUDIOENDPOINTVOLUME: GUID = guid(0x5CDF2C82, 0x841E, 0x4546, [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A]);
const IID_IAUDIOMETERINFORMATION: GUID = guid(0xC02216F6, 0x8C67, 0x4B5B, [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64]);
const IID_IAUDIOSESSIONMANAGER2: GUID = guid(0x77AA99A0, 0x1BD6, 0x484F, [0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F]);
const IID_IAUDIOSESSIONCONTROL2: GUID = guid(0xBFB7FF88, 0x7239, 0x4FC9, [0x8F, 0xA2, 0x07, 0xC9, 0x50, 0xBE, 0x9C, 0x6D]);
const IID_ISIMPLEAUDIOVOLUME: GUID = guid(0x87CE5498, 0x68D6, 0x44E5, [0x92, 0x15, 0x6D, 0xA4, 0x7E, 0xF8, 0x83, 0xD8]);
/// CLSID_PolicyConfigClient / IID_IPolicyConfig (Windows 7, 8 and 10 RS1+ / 11).
const CLSID_POLICYCONFIGCLIENT: GUID = guid(0x870AF99C, 0x171D, 0x4F9E, [0xAF, 0x0D, 0xE6, 0x3D, 0xF4, 0x0C, 0x2B, 0xC9]);
const IID_IPOLICYCONFIG: GUID = guid(0xF8679F50, 0x850A, 0x41CF, [0x9C, 0x72, 0x43, 0x0F, 0x29, 0x02, 0x90, 0xC8]);
/// IAudioPolicyConfigFactory: Windows 10 21H2+ / 11, then older Windows 10.
const IID_AUDIOPOLICYCONFIGFACTORY_21H2: GUID = guid(0xAB3D4648, 0xE242, 0x459F, [0xB0, 0x2F, 0x54, 0x1C, 0x70, 0x30, 0x63, 0x24]);
const IID_AUDIOPOLICYCONFIGFACTORY_DOWNLEVEL: GUID = guid(0x2A59116D, 0x6C4F, 0x45E0, [0xA7, 0x4F, 0x70, 0x7E, 0x3F, 0xEF, 0x92, 0x58]);

#[repr(C)]
struct PropertyKey {
    fmtid: GUID,
    pid: u32,
}
const PKEY_DEVICE_FRIENDLYNAME: PropertyKey = PropertyKey { fmtid: guid(0xA45C254E, 0xDF1C, 0x4EFD, [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0]), pid: 14 };

/// EDataFlow
pub const RENDER: i32 = 0;
pub const CAPTURE: i32 = 1;
const DEVICE_STATE_ACTIVE: u32 = 1;

type FnGetDef = unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> HRESULT;
type FnActivate = unsafe extern "system" fn(*mut c_void, *const GUID, u32, *mut c_void, *mut *mut c_void) -> HRESULT;
type FnGetStr = unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT;
type FnGetF32 = unsafe extern "system" fn(*mut c_void, *mut f32) -> HRESULT;
type FnGetBool = unsafe extern "system" fn(*mut c_void, *mut BOOL) -> HRESULT;
type FnSetF32 = unsafe extern "system" fn(*mut c_void, f32, *const GUID) -> HRESULT;
type FnSetBool = unsafe extern "system" fn(*mut c_void, BOOL, *const GUID) -> HRESULT;

fn addref(p: *mut c_void) -> Com {
    if !p.is_null() {
        unsafe {
            let f: unsafe extern "system" fn(*mut c_void) -> u32 = vfn(p, 1);
            f(p);
        }
    }
    Com(p)
}

thread_local! {
    static ENUM: RefCell<Option<Com>> = const { RefCell::new(None) };
    static MASTER: RefCell<Option<MasterCache>> = const { RefCell::new(None) };
}

/// The thread's IMMDeviceEnumerator (created once).
fn enumerator() -> Option<Com> {
    ENUM.with(|e| {
        let mut e = e.borrow_mut();
        if e.is_none() {
            let mut p: *mut c_void = std::ptr::null_mut();
            let hr = unsafe { CoCreateInstance(&CLSID_MMDEVICEENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMMDEVICEENUMERATOR, &mut p) };
            if hr != 0 || p.is_null() {
                return None;
            }
            *e = Some(Com(p));
        }
        e.as_ref().map(|c| addref(c.0))
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// MMDevice id ("{0.0.0.00000000}.{guid}").
    pub id: String,
    pub name: String,
    pub default: bool,
}

unsafe fn device_id(dev: &Com) -> String {
    let mut p: *mut u16 = std::ptr::null_mut();
    if dev.f::<FnGetStr>(5)(dev.0, &mut p) == 0 && !p.is_null() {
        take_cotask_str(p)
    } else {
        String::new()
    }
}

unsafe fn device_name(dev: &Com) -> String {
    let mut ps: *mut c_void = std::ptr::null_mut();
    type Open = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
    if dev.f::<Open>(4)(dev.0, 0 /*STGM_READ*/, &mut ps) != 0 || ps.is_null() {
        return String::new();
    }
    let ps = Com(ps);
    let mut pv = [0u64; 3];
    type GetValue = unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut c_void) -> HRESULT;
    if ps.f::<GetValue>(5)(ps.0, &PKEY_DEVICE_FRIENDLYNAME, pv.as_mut_ptr() as *mut c_void) != 0 {
        return String::new();
    }
    let vt = (pv[0] & 0xFFFF) as u16;
    let r = if vt == 31 && pv[1] != 0 { from_ptr(pv[1] as *const u16) } else { String::new() };
    PropVariantClear(pv.as_mut_ptr() as *mut c_void);
    r
}

unsafe fn default_device(en: &Com, flow: i32, role: i32) -> Option<Com> {
    let mut dev: *mut c_void = std::ptr::null_mut();
    if en.f::<FnGetDef>(4)(en.0, flow, role, &mut dev) != 0 || dev.is_null() {
        return None;
    }
    Some(Com(dev))
}

unsafe fn device_by_id(en: &Com, id: &str) -> Option<Com> {
    let mut dev: *mut c_void = std::ptr::null_mut();
    type GetDevice = unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT;
    if en.f::<GetDevice>(5)(en.0, wz(id).as_ptr(), &mut dev) != 0 || dev.is_null() {
        return None;
    }
    Some(Com(dev))
}

unsafe fn activate(dev: &Com, iid: &GUID) -> Option<Com> {
    let mut p: *mut c_void = std::ptr::null_mut();
    if dev.f::<FnActivate>(3)(dev.0, iid, CLSCTX_ALL, std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
        return None;
    }
    Some(Com(p))
}

/// Id of the default device (eMultimedia role) of `flow`.
pub fn default_id(flow: i32) -> Option<String> {
    let en = enumerator()?;
    unsafe { default_device(&en, flow, 1).map(|d| device_id(&d)) }
}

/// Active endpoints of `flow` (RENDER / CAPTURE) with their friendly names.
pub fn devices(flow: i32) -> Vec<Device> {
    let mut out = vec![];
    let Some(en) = enumerator() else { return out };
    let def = default_id(flow).unwrap_or_default();
    unsafe {
        let mut col: *mut c_void = std::ptr::null_mut();
        type EnumEp = unsafe extern "system" fn(*mut c_void, i32, u32, *mut *mut c_void) -> HRESULT;
        if en.f::<EnumEp>(3)(en.0, flow, DEVICE_STATE_ACTIVE, &mut col) != 0 || col.is_null() {
            return out;
        }
        let col = Com(col);
        let mut n = 0u32;
        type GetCount = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
        col.f::<GetCount>(3)(col.0, &mut n);
        type Item = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT;
        for i in 0..n {
            let mut d: *mut c_void = std::ptr::null_mut();
            if col.f::<Item>(4)(col.0, i, &mut d) != 0 || d.is_null() {
                continue;
            }
            let d = Com(d);
            let id = device_id(&d);
            let name = device_name(&d);
            out.push(Device { default: id == def, id, name });
        }
    }
    out
}

/// IAudioEndpointVolume (+ meter) of one endpoint.
pub struct Endpoint {
    pub id: String,
    pub name: String,
    vol: Com,
    meter: Com,
}

impl Endpoint {
    pub fn default(flow: i32) -> Option<Endpoint> {
        let en = enumerator()?;
        unsafe {
            let dev = default_device(&en, flow, 1)?;
            let vol = activate(&dev, &IID_IAUDIOENDPOINTVOLUME)?;
            let meter = activate(&dev, &IID_IAUDIOMETERINFORMATION).unwrap_or(Com::null());
            Some(Endpoint { id: device_id(&dev), name: device_name(&dev), vol, meter })
        }
    }
    /// (scalar 0..1, muted)
    pub fn get(&self) -> Option<(f32, bool)> {
        unsafe {
            let mut lvl = 0f32;
            let mut mute: BOOL = 0;
            if self.vol.f::<FnGetF32>(9)(self.vol.0, &mut lvl) != 0 {
                return None;
            }
            self.vol.f::<FnGetBool>(15)(self.vol.0, &mut mute);
            Some((lvl, mute != 0))
        }
    }
    /// IAudioEndpointVolume::SetMasterVolumeLevelScalar (7); unmutes above 0
    /// like the Windows flyout. Same slots as sysinfo::Volume.
    pub fn set_level(&self, v: f32) {
        unsafe { self.vol.f::<FnSetF32>(7)(self.vol.0, v.clamp(0.0, 1.0), std::ptr::null()) };
        if v > 0.0 {
            if let Some((_, true)) = self.get() {
                self.set_mute(false);
            }
        }
    }
    /// IAudioEndpointVolume::SetMute (14).
    pub fn set_mute(&self, m: bool) {
        unsafe { self.vol.f::<FnSetBool>(14)(self.vol.0, m as BOOL, std::ptr::null()) };
    }
    pub fn peak(&self) -> f32 {
        meter_peak(&self.meter)
    }
}

fn meter_peak(m: &Com) -> f32 {
    if m.is_null() {
        return 0.0;
    }
    let mut v = 0f32;
    unsafe {
        if m.f::<FnGetF32>(3)(m.0, &mut v) != 0 {
            return 0.0;
        }
    }
    v.clamp(0.0, 1.0)
}

// ------------------------------------------------------------------ master (Quick Settings)

struct MasterCache {
    ep: Endpoint,
    at: Instant,
}

fn with_master<R>(f: impl FnOnce(&Endpoint) -> R) -> Option<R> {
    MASTER.with(|m| {
        let mut m = m.borrow_mut();
        // Follow default device switches: re-check every two seconds.
        let stale = match &*m {
            Some(c) => c.at.elapsed().as_millis() >= 2000 && default_id(RENDER).as_deref() != Some(c.ep.id.as_str()),
            None => true,
        };
        if stale {
            *m = Endpoint::default(RENDER).map(|ep| MasterCache { ep, at: Instant::now() });
        } else if let Some(c) = m.as_mut() {
            if c.at.elapsed().as_millis() >= 2000 {
                c.at = Instant::now();
            }
        }
        m.as_ref().map(|c| f(&c.ep))
    })
}

pub fn master() -> Option<Master> {
    with_master(|ep| ep.get().map(|(v, m)| Master { volume: v, muted: m, label: ep.name.clone() })).flatten()
}
#[allow(dead_code)] // via audio::set_master_*
pub fn set_master_volume(v: f32) {
    with_master(|ep| ep.set_level(v));
}
#[allow(dead_code)] // via audio::set_master_*
pub fn set_master_mute(m: bool) {
    with_master(|ep| ep.set_mute(m));
}

// ------------------------------------------------------------------ default device (IPolicyConfig)

/// Make `id` the default endpoint for every role (console, multimedia,
/// communications). IPolicyConfig::SetDefaultEndpoint is vtable slot 13
/// (IUnknown 0-2, GetMixFormat 3, GetDeviceFormat 4, ResetDeviceFormat 5,
/// SetDeviceFormat 6, GetProcessingPeriod 7, SetProcessingPeriod 8,
/// GetShareMode 9, SetShareMode 10, GetPropertyValue 11, SetPropertyValue 12,
/// SetDefaultEndpoint 13, SetEndpointVisibility 14), as in EarTrumpet and
/// SoundSwitch. Not exercised by the tests (it changes the user's device).
pub fn set_default_device(id: &str) -> bool {
    unsafe {
        let mut p: *mut c_void = std::ptr::null_mut();
        if CoCreateInstance(&CLSID_POLICYCONFIGCLIENT, std::ptr::null_mut(), CLSCTX_ALL, &IID_IPOLICYCONFIG, &mut p) != 0 || p.is_null() {
            return false;
        }
        let pc = Com(p);
        type SetDef = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> HRESULT;
        let wid = wz(id);
        let mut ok = true;
        for role in 0..3 {
            ok &= pc.f::<SetDef>(13)(pc.0, wid.as_ptr(), role) == 0;
        }
        // The master cache follows the new default.
        MASTER.with(|m| *m.borrow_mut() = None);
        ok
    }
}

// ------------------------------------------------------------------ per-app device (IAudioPolicyConfigFactory)

type HSTRING = *mut c_void;

struct WinRt {
    create: unsafe extern "system" fn(*const u16, u32, *mut HSTRING) -> HRESULT,
    delete: unsafe extern "system" fn(HSTRING) -> HRESULT,
    raw: unsafe extern "system" fn(HSTRING, *mut u32) -> *const u16,
    factory: unsafe extern "system" fn(HSTRING, *const GUID, *mut *mut c_void) -> HRESULT,
}

fn winrt() -> Option<&'static WinRt> {
    static W: std::sync::OnceLock<Option<WinRt>> = std::sync::OnceLock::new();
    W.get_or_init(|| unsafe {
        Some(WinRt {
            create: std::mem::transmute::<*const c_void, _>(dynproc("combase.dll", b"WindowsCreateString\0")?),
            delete: std::mem::transmute::<*const c_void, _>(dynproc("combase.dll", b"WindowsDeleteString\0")?),
            raw: std::mem::transmute::<*const c_void, _>(dynproc("combase.dll", b"WindowsGetStringRawBuffer\0")?),
            factory: std::mem::transmute::<*const c_void, _>(dynproc("combase.dll", b"RoGetActivationFactory\0")?),
        })
    })
    .as_ref()
}

fn hstring(w: &WinRt, s: &str) -> HSTRING {
    let v: Vec<u16> = s.encode_utf16().collect();
    let mut h: HSTRING = std::ptr::null_mut();
    unsafe { (w.create)(v.as_ptr(), v.len() as u32, &mut h) };
    h
}

thread_local! {
    static POLICY: RefCell<Option<Option<Com>>> = const { RefCell::new(None) };
}

/// The Windows.Media.Internal.AudioPolicyConfig activation factory (an
/// IInspectable): IUnknown 0-2, IInspectable 3-5, 19 methods we don't use
/// (6-24), SetPersistedDefaultAudioEndpoint 25, GetPersistedDefaultAudioEndpoint
/// 26, ClearAllPersistedApplicationDefaultEndpoints 27. The layout is the same
/// for both IIDs (EarTrumpet's IAudioPolicyConfigFactoryVariantFor21H2 / Downlevel).
fn policy_factory() -> Option<Com> {
    POLICY.with(|p| {
        let mut p = p.borrow_mut();
        if p.is_none() {
            let made = (|| {
                let w = winrt()?;
                let cls = hstring(w, "Windows.Media.Internal.AudioPolicyConfig");
                let mut out = None;
                for iid in [&IID_AUDIOPOLICYCONFIGFACTORY_21H2, &IID_AUDIOPOLICYCONFIGFACTORY_DOWNLEVEL] {
                    let mut f: *mut c_void = std::ptr::null_mut();
                    if unsafe { (w.factory)(cls, iid, &mut f) } == 0 && !f.is_null() {
                        out = Some(Com(f));
                        break;
                    }
                }
                unsafe { (w.delete)(cls) };
                out
            })();
            *p = Some(made);
        }
        p.as_ref().and_then(|o| o.as_ref().map(|c| addref(c.0)))
    })
}

/// The device an app was sent to (MMDevice id), None = follows the default.
/// Read-only (GetPersistedDefaultAudioEndpoint, slot 26).
pub fn app_device(pid: u32, flow: i32) -> Option<String> {
    let f = policy_factory()?;
    let w = winrt()?;
    unsafe {
        let mut h: HSTRING = std::ptr::null_mut();
        type Get = unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut HSTRING) -> HRESULT;
        // Role eMultimedia | eConsole (= 1), as EarTrumpet does.
        if f.f::<Get>(26)(f.0, pid, flow, 1, &mut h) != 0 || h.is_null() {
            return None;
        }
        let mut n = 0u32;
        let p = (w.raw)(h, &mut n);
        let s = if p.is_null() { String::new() } else { String::from_utf16_lossy(std::slice::from_raw_parts(p, n as usize)) };
        (w.delete)(h);
        let id = super::unpack_policy_device_id(&s);
        if id.is_empty() {
            None
        } else {
            Some(id)
        }
    }
}

/// Send an app (process) to a device, or back to the default with None.
/// SetPersistedDefaultAudioEndpoint (slot 25) for eMultimedia and eConsole.
/// Not exercised by the tests (it changes the user's routing).
pub fn set_app_device(pid: u32, flow: i32, id: Option<&str>) -> bool {
    let (Some(f), Some(w)) = (policy_factory(), winrt()) else { return false };
    unsafe {
        let h = match id {
            Some(id) if !id.is_empty() => hstring(w, &super::policy_device_id(id, flow == CAPTURE)),
            _ => std::ptr::null_mut(),
        };
        type Set = unsafe extern "system" fn(*mut c_void, u32, i32, i32, HSTRING) -> HRESULT;
        let a = f.f::<Set>(25)(f.0, pid, flow, 1, h);
        let b = f.f::<Set>(25)(f.0, pid, flow, 0, h);
        if !h.is_null() {
            (w.delete)(h);
        }
        a == 0 && b == 0
    }
}

/// Send every app back to the default devices, as the "Reset" button of the
/// Windows volume mixer does: ClearAllPersistedApplicationDefaultEndpoints
/// (slot 27). Not exercised by the tests (it changes the user's routing).
pub fn clear_app_devices() -> bool {
    let Some(f) = policy_factory() else { return false };
    type Clear = unsafe extern "system" fn(*mut c_void) -> HRESULT;
    unsafe { f.f::<Clear>(27)(f.0) == 0 }
}

/// Whether the per-app device interface exists on this Windows.
pub fn per_app_supported() -> bool {
    policy_factory().is_some()
}

// ------------------------------------------------------------------ sessions

/// One audio session (an app stream on one device).
pub struct Session {
    pub pid: u32,
    pub system: bool,
    /// Display name set by the app (may be empty or an indirect "@dll,-id" string).
    pub display: String,
    /// Index into the device list the sessions were enumerated with.
    pub device: usize,
    pub active: bool,
    vol: Com,
    meter: Com,
}

impl Session {
    pub fn get(&self) -> Option<(f32, bool)> {
        unsafe {
            let mut v = 0f32;
            let mut m: BOOL = 0;
            if self.vol.f::<FnGetF32>(4)(self.vol.0, &mut v) != 0 {
                return None;
            }
            self.vol.f::<FnGetBool>(6)(self.vol.0, &mut m);
            Some((v, m != 0))
        }
    }
    /// ISimpleAudioVolume::SetMasterVolume (3).
    pub fn set_level(&self, v: f32) {
        unsafe { self.vol.f::<FnSetF32>(3)(self.vol.0, v.clamp(0.0, 1.0), std::ptr::null()) };
    }
    /// ISimpleAudioVolume::SetMute (5).
    pub fn set_mute(&self, m: bool) {
        unsafe { self.vol.f::<FnSetBool>(5)(self.vol.0, m as BOOL, std::ptr::null()) };
    }
    pub fn peak(&self) -> f32 {
        meter_peak(&self.meter)
    }
}

/// IAudioSessionManager2 of each device, by id (kept while the mixer is open).
pub struct SessionSource {
    mgrs: Vec<(String, Com)>,
}

impl SessionSource {
    pub fn new() -> SessionSource {
        SessionSource { mgrs: vec![] }
    }
    /// Every live session on the given devices.
    pub fn sessions(&mut self, devs: &[Device]) -> Vec<Session> {
        let mut out = vec![];
        let Some(en) = enumerator() else { return out };
        // Keep managers of devices still present; activate new ones.
        self.mgrs.retain(|(id, _)| devs.iter().any(|d| &d.id == id));
        for d in devs {
            if !self.mgrs.iter().any(|(id, _)| id == &d.id) {
                if let Some(m) = unsafe { device_by_id(&en, &d.id).and_then(|dev| activate(&dev, &IID_IAUDIOSESSIONMANAGER2)) } {
                    self.mgrs.push((d.id.clone(), m));
                }
            }
        }
        for (di, d) in devs.iter().enumerate() {
            let Some((_, mgr)) = self.mgrs.iter().find(|(id, _)| id == &d.id) else { continue };
            unsafe {
                let mut se: *mut c_void = std::ptr::null_mut();
                type GetEnum = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT;
                if mgr.f::<GetEnum>(5)(mgr.0, &mut se) != 0 || se.is_null() {
                    continue;
                }
                let se = Com(se);
                let mut n = 0i32;
                type Count = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;
                se.f::<Count>(3)(se.0, &mut n);
                type GetSession = unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT;
                for i in 0..n {
                    let mut c: *mut c_void = std::ptr::null_mut();
                    if se.f::<GetSession>(4)(se.0, i, &mut c) != 0 || c.is_null() {
                        continue;
                    }
                    let c = Com(c);
                    let Some(c2) = c.query(&IID_IAUDIOSESSIONCONTROL2) else { continue };
                    // IAudioSessionControl::GetState: 0 inactive, 1 active, 2 expired.
                    let mut state = 0i32;
                    type GetState = unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT;
                    c2.f::<GetState>(3)(c2.0, &mut state);
                    if state == 2 {
                        continue;
                    }
                    let mut pid = 0u32;
                    type GetPid = unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT;
                    c2.f::<GetPid>(14)(c2.0, &mut pid);
                    type IsSys = unsafe extern "system" fn(*mut c_void) -> HRESULT;
                    let system = c2.f::<IsSys>(15)(c2.0) == 0;
                    let mut p: *mut u16 = std::ptr::null_mut();
                    let display = if c2.f::<FnGetStr>(4)(c2.0, &mut p) == 0 && !p.is_null() { take_cotask_str(p) } else { String::new() };
                    let Some(vol) = c2.query(&IID_ISIMPLEAUDIOVOLUME) else { continue };
                    let meter = c2.query(&IID_IAUDIOMETERINFORMATION).unwrap_or(Com::null());
                    out.push(Session { pid, system, display, device: di, active: state == 1, vol, meter });
                }
            }
        }
        out
    }
}

// ------------------------------------------------------------------ names

/// Resolve "@%SystemRoot%\System32\AudioSrv.Dll,-202" style strings.
pub fn indirect_string(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let Some(p) = dynproc("shlwapi.dll", b"SHLoadIndirectString\0") else { return String::new() };
    unsafe {
        let f: unsafe extern "system" fn(*const u16, *mut u16, u32, *mut c_void) -> HRESULT = std::mem::transmute(p);
        let mut buf = [0u16; 512];
        if f(wz(s).as_ptr(), buf.as_mut_ptr(), 512, std::ptr::null_mut()) == 0 {
            from_wz(&buf)
        } else {
            String::new()
        }
    }
}

/// FileDescription of an executable's version resource ("Google Chrome").
pub fn file_description(path: &str) -> Option<String> {
    unsafe {
        let size_f: unsafe extern "system" fn(*const u16, *mut u32) -> u32 = std::mem::transmute(dynproc("version.dll", b"GetFileVersionInfoSizeW\0")?);
        let info_f: unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> BOOL = std::mem::transmute(dynproc("version.dll", b"GetFileVersionInfoW\0")?);
        let query_f: unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> BOOL = std::mem::transmute(dynproc("version.dll", b"VerQueryValueW\0")?);
        let wp = wz(path);
        let mut h = 0u32;
        let n = size_f(wp.as_ptr(), &mut h);
        if n == 0 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        if info_f(wp.as_ptr(), 0, n, buf.as_mut_ptr() as *mut c_void) == 0 {
            return None;
        }
        let mut p: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let mut langs: Vec<(u16, u16)> = vec![];
        if query_f(buf.as_ptr() as *const c_void, wz("\\VarFileInfo\\Translation").as_ptr(), &mut p, &mut len) != 0 && !p.is_null() {
            let pairs = std::slice::from_raw_parts(p as *const u16, (len / 2) as usize);
            for c in pairs.chunks(2) {
                if c.len() == 2 {
                    langs.push((c[0], c[1]));
                }
            }
        }
        langs.push((0x0409, 0x04B0));
        langs.push((0x0409, 0x04E4));
        for (l, cp) in langs {
            let key = format!("\\StringFileInfo\\{l:04x}{cp:04x}\\FileDescription");
            let mut p: *mut c_void = std::ptr::null_mut();
            let mut len = 0u32;
            if query_f(buf.as_ptr() as *const c_void, wz(&key).as_ptr(), &mut p, &mut len) != 0 && !p.is_null() && len > 1 {
                let s = from_ptr(p as *const u16).trim().to_string();
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        None
    }
}
