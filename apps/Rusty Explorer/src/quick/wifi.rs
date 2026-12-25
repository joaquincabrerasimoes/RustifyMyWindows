//! Wi-Fi through the Native Wifi API (wlanapi.dll): interface, radio state,
//! available networks, scan, connect with a saved profile, a new WPA2-Personal
//! or open profile, and disconnect. Worker thread only.
use crate::sys::*;
use core::ffi::c_void;

lazy_dll! {
    "wlanapi.dll";
    fn WlanOpenHandle(ver: u32, res: *mut c_void, neg: *mut u32, h: *mut HANDLE) -> u32 = 1;
    fn WlanCloseHandle(h: HANDLE, res: *mut c_void) -> u32 = 1;
    fn WlanEnumInterfaces(h: HANDLE, res: *mut c_void, list: *mut *mut c_void) -> u32 = 1;
    fn WlanGetAvailableNetworkList(h: HANDLE, guid: *const GUID, flags: u32, res: *mut c_void, list: *mut *mut c_void) -> u32 = 1;
    fn WlanScan(h: HANDLE, guid: *const GUID, ssid: *const c_void, ie: *const c_void, res: *mut c_void) -> u32 = 1;
    fn WlanFreeMemory(p: *mut c_void) -> () = ();
    fn WlanQueryInterface(h: HANDLE, guid: *const GUID, op: u32, res: *mut c_void, size: *mut u32, data: *mut *mut c_void, ty: *mut u32) -> u32 = 1;
    fn WlanSetInterface(h: HANDLE, guid: *const GUID, op: u32, size: u32, data: *const c_void, res: *mut c_void) -> u32 = 1;
    fn WlanConnect(h: HANDLE, guid: *const GUID, params: *const ConnParams, res: *mut c_void) -> u32 = 1;
    fn WlanDisconnect(h: HANDLE, guid: *const GUID, res: *mut c_void) -> u32 = 1;
    fn WlanSetProfile(h: HANDLE, guid: *const GUID, flags: u32, xml: *const u16, sec: *const u16, overwrite: BOOL, res: *mut c_void, reason: *mut u32) -> u32 = 1;
}

const OP_RADIO_STATE: u32 = 4;
const AVAILABLE_CONNECTED: u32 = 1;
const AVAILABLE_HAS_PROFILE: u32 = 2;

#[repr(C)]
struct ConnParams {
    mode: u32,
    profile: *const u16,
    ssid: *const c_void,
    bssids: *const c_void,
    bss_type: u32,
    flags: u32,
}

#[repr(C)]
struct PhyRadioState {
    phy: u32,
    software: u32,
    hardware: u32,
}

#[repr(C)]
struct RawNetwork {
    profile: [u16; 256],
    ssid_len: u32,
    ssid: [u8; 32],
    bss_type: u32,
    n_bssids: u32,
    connectable: BOOL,
    not_connectable_reason: u32,
    n_phy: u32,
    phy: [u32; 8],
    more_phy: BOOL,
    signal: u32,
    security: BOOL,
    auth: u32,
    cipher: u32,
    flags: u32,
    reserved: u32,
}

/// One row of the network list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    /// 0..=100
    pub signal: u32,
    pub secured: bool,
    pub connected: bool,
    /// Name of a saved profile for this network.
    pub profile: Option<String>,
    /// DOT11_AUTH_ALGORITHM: 1 open, 4 WPA-PSK, 7 RSNA-PSK (WPA2-Personal), 9 WPA3-SAE...
    pub auth: u32,
    pub connectable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct WifiInfo {
    /// There is a wireless interface.
    pub present: bool,
    /// Software radio on (None: unknown).
    pub radio_on: Option<bool>,
    /// Hardware switch off.
    pub hw_off: bool,
    pub networks: Vec<Network>,
    /// Win32 error of the network list (5 = access denied: location permission).
    pub error: u32,
}

impl WifiInfo {
    pub fn connected(&self) -> Option<&Network> {
        self.networks.iter().find(|n| n.connected)
    }
}

struct Client(HANDLE);
impl Client {
    fn open() -> Option<Client> {
        let mut neg = 0u32;
        let mut h: HANDLE = 0;
        (unsafe { WlanOpenHandle(2, std::ptr::null_mut(), &mut neg, &mut h) } == 0).then_some(Client(h))
    }
    fn first_interface(&self) -> Option<GUID> {
        let mut list: *mut c_void = std::ptr::null_mut();
        if unsafe { WlanEnumInterfaces(self.0, std::ptr::null_mut(), &mut list) } != 0 || list.is_null() {
            return None;
        }
        // WLAN_INTERFACE_INFO_LIST { n, index, WLAN_INTERFACE_INFO[n] { GUID, WCHAR[256], state } }
        let n = unsafe { *(list as *const u32) };
        let g = (n > 0).then(|| unsafe { *((list as *const u8).add(8) as *const GUID) });
        unsafe { WlanFreeMemory(list) };
        g
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        unsafe { WlanCloseHandle(self.0, std::ptr::null_mut()) };
    }
}

fn ssid_string(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(),
    }
}

/// Read the interface, the radio and the visible networks.
pub fn query() -> WifiInfo {
    let mut info = WifiInfo::default();
    let Some(c) = Client::open() else { return info };
    let Some(g) = c.first_interface() else { return info };
    info.present = true;
    let (sw, hw) = radio_state_of(&c, &g);
    info.radio_on = sw;
    info.hw_off = hw == Some(false);
    if info.radio_on == Some(false) || info.hw_off {
        return info;
    }
    let mut list: *mut c_void = std::ptr::null_mut();
    let e = unsafe { WlanGetAvailableNetworkList(c.0, &g, 0, std::ptr::null_mut(), &mut list) };
    if e != 0 || list.is_null() {
        info.error = e;
        return info;
    }
    let n = unsafe { *(list as *const u32) } as usize;
    let first = unsafe { (list as *const u8).add(8) as *const RawNetwork };
    let raw: Vec<Network> = (0..n.min(512))
        .map(|i| {
            let r = unsafe { &*first.add(i) };
            let prof = String::from_utf16_lossy(&r.profile[..r.profile.iter().position(|&c| c == 0).unwrap_or(256)]);
            Network {
                ssid: ssid_string(&r.ssid[..(r.ssid_len as usize).min(32)]),
                signal: r.signal.min(100),
                secured: r.security != 0,
                connected: r.flags & AVAILABLE_CONNECTED != 0,
                profile: (r.flags & AVAILABLE_HAS_PROFILE != 0 && !prof.is_empty()).then_some(prof),
                auth: r.auth,
                connectable: r.connectable != 0,
            }
        })
        .collect();
    unsafe { WlanFreeMemory(list) };
    info.networks = merge_networks(raw);
    info
}

/// (software, hardware) radio state of the interface.
fn radio_state_of(c: &Client, g: &GUID) -> (Option<bool>, Option<bool>) {
    let mut size = 0u32;
    let mut data: *mut c_void = std::ptr::null_mut();
    let mut ty = 0u32;
    if unsafe { WlanQueryInterface(c.0, g, OP_RADIO_STATE, std::ptr::null_mut(), &mut size, &mut data, &mut ty) } != 0 || data.is_null() {
        return (None, None);
    }
    // WLAN_RADIO_STATE { n, WLAN_PHY_RADIO_STATE[64] }; DOT11_RADIO_STATE: 1 on, 2 off
    let n = unsafe { *(data as *const u32) } as usize;
    let phys = unsafe { std::slice::from_raw_parts((data as *const u8).add(4) as *const PhyRadioState, n.min(64)) };
    let sw = if phys.is_empty() { None } else { Some(phys.iter().any(|p| p.software == 1)) };
    let hw = if phys.is_empty() { None } else { Some(phys.iter().any(|p| p.hardware == 1)) };
    unsafe { WlanFreeMemory(data) };
    (sw, hw)
}

/// One entry per SSID (the list has one per profile plus one without):
/// prefer the connected entry, then one with a profile, keep the strongest
/// signal; hidden networks (empty SSID) are dropped. Sorted connected first,
/// then by signal, then by name.
pub fn merge_networks(raw: Vec<Network>) -> Vec<Network> {
    let mut out: Vec<Network> = vec![];
    for n in raw {
        if n.ssid.is_empty() {
            continue;
        }
        match out.iter_mut().find(|o| o.ssid == n.ssid) {
            Some(o) => {
                let signal = o.signal.max(n.signal);
                let better = (n.connected && !o.connected) || (n.connected == o.connected && n.profile.is_some() && o.profile.is_none());
                if better {
                    *o = n;
                }
                o.signal = signal;
            }
            None => out.push(n),
        }
    }
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)).then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase())));
    out
}

/// Ask the driver for a fresh scan (results show up a few seconds later).
pub fn scan() {
    if let Some(c) = Client::open() {
        if let Some(g) = c.first_interface() {
            unsafe { WlanScan(c.0, &g, std::ptr::null(), std::ptr::null(), std::ptr::null_mut()) };
        }
    }
}

/// Software radio on / off.
pub fn set_radio(on: bool) -> bool {
    let Some(c) = Client::open() else { return false };
    let Some(g) = c.first_interface() else { return false };
    let st = PhyRadioState { phy: 0, software: if on { 1 } else { 2 }, hardware: 0 };
    unsafe { WlanSetInterface(c.0, &g, OP_RADIO_STATE, std::mem::size_of::<PhyRadioState>() as u32, &st as *const _ as *const c_void, std::ptr::null_mut()) == 0 }
}

/// Connect with a saved profile.
pub fn connect(profile: &str) -> u32 {
    let Some(c) = Client::open() else { return 1 };
    let Some(g) = c.first_interface() else { return 1 };
    let p: Vec<u16> = profile.encode_utf16().chain(Some(0)).collect();
    let params = ConnParams { mode: 0, profile: p.as_ptr(), ssid: std::ptr::null(), bssids: std::ptr::null(), bss_type: 1, flags: 0 };
    unsafe { WlanConnect(c.0, &g, &params, std::ptr::null_mut()) }
}

/// Save a new profile (see `profile_xml`) and connect with it.
pub fn connect_new(ssid: &str, key: Option<&str>, auth: u32) -> u32 {
    let Some(xml) = profile_xml(ssid, key, auth) else { return 87 };
    let Some(c) = Client::open() else { return 1 };
    let Some(g) = c.first_interface() else { return 1 };
    let x: Vec<u16> = xml.encode_utf16().chain(Some(0)).collect();
    let mut reason = 0u32;
    let e = unsafe { WlanSetProfile(c.0, &g, 0, x.as_ptr(), std::ptr::null(), 1, std::ptr::null_mut(), &mut reason) };
    if e != 0 {
        return e;
    }
    drop(c);
    connect(ssid)
}

pub fn disconnect() -> u32 {
    let Some(c) = Client::open() else { return 1 };
    let Some(g) = c.first_interface() else { return 1 };
    unsafe { WlanDisconnect(c.0, &g, std::ptr::null_mut()) }
}

pub fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c => o.push(c),
        }
    }
    o
}

fn hex_upper(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

/// WLAN profile XML for a new network: open (no key) or WPA2-Personal / WPA3
/// transition (AES with a passphrase). Other security types are not created
/// here (None): those go through the Settings app.
pub fn profile_xml(ssid: &str, key: Option<&str>, auth: u32) -> Option<String> {
    if ssid.is_empty() || ssid.len() > 32 {
        return None;
    }
    let security = match (auth, key) {
        (1, None) => "<authEncryption><authentication>open</authentication><encryption>none</encryption><useOneX>false</useOneX></authEncryption>".to_string(),
        // WPA2-Personal, or WPA3-Personal networks that still accept WPA2 (transition mode).
        (4 | 7 | 8 | 9 | 10, Some(k)) if (8..=63).contains(&k.chars().count()) || (k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit())) => {
            let key_type = if k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()) { "networkKey" } else { "passPhrase" };
            format!(
                "<authEncryption><authentication>WPA2PSK</authentication><encryption>AES</encryption><useOneX>false</useOneX></authEncryption>\
<sharedKey><keyType>{key_type}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
                xml_escape(k)
            )
        }
        _ => return None,
    };
    let name = xml_escape(ssid);
    Some(format!(
        "<?xml version=\"1.0\"?>\
<WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">\
<name>{name}</name>\
<SSIDConfig><SSID><hex>{}</hex><name>{name}</name></SSID></SSIDConfig>\
<connectionType>ESS</connectionType><connectionMode>auto</connectionMode>\
<MSM><security>{security}</security></MSM>\
</WLANProfile>",
        hex_upper(ssid.as_bytes())
    ))
}

/// Can a profile be created here for a network with this auth algorithm?
pub fn can_create_profile(auth: u32) -> bool {
    matches!(auth, 1 | 4 | 7 | 8 | 9 | 10)
}

/// Signal quality (0..=100) to bars (1..=4).
pub fn bars(signal: u32) -> u32 {
    match signal {
        0..=24 => 1,
        25..=49 => 2,
        50..=74 => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, signal: u32, connected: bool, profile: Option<&str>) -> Network {
        Network { ssid: ssid.into(), signal, secured: true, connected, profile: profile.map(|s| s.to_string()), auth: 7, connectable: true }
    }

    #[test]
    fn merge_dedupes_and_sorts() {
        let raw = vec![
            net("Cafe", 40, false, None),
            net("Home-5G", 70, false, None),
            net("Home-5G", 65, true, Some("Home-5G")),
            net("", 90, false, None),
            net("attic", 40, false, None),
            net("Cafe", 55, false, Some("Cafe")),
        ];
        let m = merge_networks(raw);
        let names: Vec<&str> = m.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home-5G", "Cafe", "attic"]);
        // connected entry kept, strongest signal of the duplicates
        assert!(m[0].connected);
        assert_eq!(m[0].signal, 70);
        assert_eq!(m[0].profile.as_deref(), Some("Home-5G"));
        // the entry with a profile wins over the bare one
        assert_eq!(m[1].profile.as_deref(), Some("Cafe"));
        assert_eq!(m[1].signal, 55);
        // equal signal: by name, case-insensitively
        let m = merge_networks(vec![net("beta", 50, false, None), net("Alpha", 50, false, None)]);
        assert_eq!(m[0].ssid, "Alpha");
    }

    #[test]
    fn profile_xml_escapes_and_validates() {
        let x = profile_xml("A&B <net>", Some("p\"ss&<word>"), 7).unwrap();
        assert!(x.contains("<name>A&amp;B &lt;net&gt;</name>"));
        assert!(x.contains("<hex>412642203C6E65743E</hex>"));
        assert!(x.contains("<keyMaterial>p&quot;ss&amp;&lt;word&gt;</keyMaterial>"));
        assert!(x.contains("<keyType>passPhrase</keyType>"));
        assert!(x.contains("<authentication>WPA2PSK</authentication>"));
        // open network: no key
        let o = profile_xml("Free", None, 1).unwrap();
        assert!(o.contains("<authentication>open</authentication>") && !o.contains("sharedKey"));
        // key too short, enterprise, open with a key, bad SSID
        assert!(profile_xml("X", Some("short"), 7).is_none());
        assert!(profile_xml("X", Some("longenough"), 6).is_none());
        assert!(profile_xml("X", Some("longenough"), 1).is_none());
        assert!(profile_xml("", None, 1).is_none());
        assert!(profile_xml(&"s".repeat(33), None, 1).is_none());
        // 64 hex digits = raw key
        let k = "a".repeat(64);
        assert!(profile_xml("X", Some(&k), 7).unwrap().contains("<keyType>networkKey</keyType>"));
        assert_eq!(xml_escape("'"), "&apos;");
    }

    #[test]
    fn signal_bars() {
        assert_eq!(bars(0), 1);
        assert_eq!(bars(30), 2);
        assert_eq!(bars(60), 3);
        assert_eq!(bars(100), 4);
    }

    #[test]
    fn raw_network_layout() {
        // WLAN_AVAILABLE_NETWORK is 628 bytes.
        assert_eq!(std::mem::size_of::<RawNetwork>(), 628);
        assert_eq!(std::mem::size_of::<ConnParams>(), 40);
    }
}
