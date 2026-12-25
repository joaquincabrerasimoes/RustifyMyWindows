//! Radios: Windows.Devices.Radios.Radio (Wi-Fi / Bluetooth on-off), the
//! system airplane mode (the RadioManagement COM server that the Settings app
//! uses, falling back to switching every radio off) and the mobile hotspot
//! (Windows.Networking.NetworkOperators.NetworkOperatorTetheringManager).
//! Worker thread only.
use super::winrt::{self, iid};
use crate::sys::*;
use crate::util::*;
use core::ffi::c_void;

const CLASS_RADIO: &str = "Windows.Devices.Radios.Radio";
const IID_RADIO_STATICS: GUID = iid("5fb6a12e-67cb-46ae-aae9-65919f86eff4");

const CLSID_RADIO_MANAGEMENT: GUID = iid("581333f6-28db-41be-bc7a-ff201f12f3f6");
const IID_IRADIOMANAGER: GUID = iid("db3afbfb-08e6-46c6-aa70-bf9a34c30ab7");

const CLASS_NETINFO: &str = "Windows.Networking.Connectivity.NetworkInformation";
const IID_NETINFO_STATICS: GUID = iid("5074f851-950d-4165-9c15-365619481eea");
const CLASS_TETHERING: &str = "Windows.Networking.NetworkOperators.NetworkOperatorTetheringManager";
const IID_TETHERING_STATICS2: GUID = iid("5b235412-35f0-49e7-9b08-16d278fbaa42");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RadioKind {
    WiFi,
    Bluetooth,
}

/// RadioKind values of Windows.Devices.Radios.
fn kind_value(k: RadioKind) -> i32 {
    match k {
        RadioKind::WiFi => 1,
        RadioKind::Bluetooth => 3,
    }
}

/// (kind, on) of every radio (RadioState: 1 = On, 2 = Off, 3 = Disabled).
pub fn list() -> Vec<(i32, bool)> {
    radios().iter().map(|r| (winrt::get_i32(r, 11).unwrap_or(0), winrt::get_i32(r, 9) == Some(1))).collect()
}

fn radios() -> Vec<Com> {
    let Some(st) = winrt::factory(CLASS_RADIO, &IID_RADIO_STATICS) else { return vec![] };
    // GetRadiosAsync -> IVectorView<Radio>
    match winrt::await_obj(winrt::get_obj(&st, 6), 3000) {
        Some(v) => winrt::vector_items(&v),
        None => vec![],
    }
}

/// State of the first radio of a kind: None when there is no such radio.
pub fn state(all: &[(i32, bool)], k: RadioKind) -> Option<bool> {
    all.iter().find(|(kind, _)| *kind == kind_value(k)).map(|(_, on)| *on)
}

/// Switch every radio of a kind on or off (Radio.SetStateAsync).
pub fn set(k: RadioKind, on: bool) -> bool {
    let mut ok = false;
    for r in radios() {
        if winrt::get_i32(&r, 11) != Some(kind_value(k)) {
            continue;
        }
        // SetStateAsync(RadioState) -> IAsyncOperation<RadioAccessStatus>; 1 = Allowed
        let f: unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT = unsafe { r.f(6) };
        let mut op: *mut c_void = std::ptr::null_mut();
        if unsafe { f(r.0, if on { 1 } else { 2 }, &mut op) } == 0 && !op.is_null() {
            ok |= winrt::await_i32(Some(Com(op)), 5000) == Some(1);
        }
    }
    ok
}

// ---------------------------------------------------------------- airplane mode

fn radio_manager() -> Option<Com> {
    let mut p: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { CoCreateInstance(&CLSID_RADIO_MANAGEMENT, std::ptr::null_mut(), CLSCTX_ALL, &IID_IRADIOMANAGER, &mut p) };
    (hr == 0 && !p.is_null()).then(|| Com(p))
}

/// Airplane mode from the system radio manager (true = airplane mode on).
pub fn airplane() -> Option<bool> {
    let m = radio_manager()?;
    // GetSystemRadioState(BOOL *pbEnabled, BOOL *pbUiEnabled?, int *pChangeReason): enabled = radios on.
    let f: unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32, *mut i32) -> HRESULT = unsafe { m.f(5) };
    let (mut en, mut b, mut c) = (0i32, 0i32, 0i32);
    if unsafe { f(m.0, &mut en, &mut b, &mut c) } != 0 {
        return None;
    }
    Some(en == 0)
}

/// Airplane mode recorded by the radio management service (registry, for cross-checking).
pub fn airplane_registry() -> Option<bool> {
    reg_get_dword(HKEY_LOCAL_MACHINE, "SYSTEM\\CurrentControlSet\\Control\\RadioManagement\\SystemRadioState", "").map(|v| v != 0)
}

/// Turn airplane mode on or off. Prefers the radio manager; without it all
/// radios are switched off (and back on) directly.
pub fn set_airplane(on: bool) -> bool {
    if let Some(m) = radio_manager() {
        let f: unsafe extern "system" fn(*mut c_void, i32) -> HRESULT = unsafe { m.f(6) };
        if unsafe { f(m.0, if on { 0 } else { 1 }) } == 0 {
            return true;
        }
    }
    let a = set(RadioKind::WiFi, !on);
    let b = set(RadioKind::Bluetooth, !on);
    a || b
}

// ---------------------------------------------------------------- mobile hotspot

fn tethering_manager() -> Option<(Com, i32)> {
    let ni = winrt::factory(CLASS_NETINFO, &IID_NETINFO_STATICS)?;
    // GetInternetConnectionProfile
    let profile = winrt::get_obj(&ni, 7)?;
    let st = winrt::factory(CLASS_TETHERING, &IID_TETHERING_STATICS2)?;
    // GetTetheringCapabilityFromConnectionProfile(profile) -> TetheringCapability (0 = Enabled)
    let f: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i32) -> HRESULT = unsafe { st.f(6) };
    let mut cap = -1i32;
    unsafe { f(st.0, profile.0, &mut cap) };
    // CreateFromConnectionProfile(profile)
    let m = winrt::get_obj_with(&st, 7, profile.0)?;
    Some((m, cap))
}

/// Mobile hotspot: Some(on) when tethering is possible from the current connection.
pub fn hotspot() -> Option<bool> {
    let (m, cap) = tethering_manager()?;
    if cap != 0 {
        return None;
    }
    // TetheringOperationalState: 1 = On, 2 = Off, 3 = InTransition
    winrt::get_i32(&m, 8).map(|s| s == 1 || s == 3)
}

pub fn set_hotspot(on: bool) -> bool {
    let Some((m, cap)) = tethering_manager() else { return false };
    if cap != 0 {
        return false;
    }
    // StartTetheringAsync / StopTetheringAsync -> IAsyncOperation<NetworkOperatorTetheringOperationResult>
    let op = winrt::get_obj(&m, if on { 11 } else { 12 });
    match winrt::await_obj(op, 15000) {
        // INetworkOperatorTetheringOperationResult::Status: 0 = Success
        Some(r) => winrt::get_i32(&r, 6) == Some(0),
        None => false,
    }
}
