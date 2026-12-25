//! Paired Bluetooth devices (classic Bluetooth API, BluetoothApis.dll):
//! names and connection state. Connecting a device is left to the Settings
//! app: there is no reliable public API to connect an arbitrary paired device.
use crate::sys::*;

#[repr(C)]
struct SearchParams {
    size: u32,
    authenticated: BOOL,
    remembered: BOOL,
    unknown: BOOL,
    connected: BOOL,
    inquiry: BOOL,
    timeout: u8,
    radio: HANDLE,
}

#[repr(C)]
struct DeviceInfo {
    size: u32,
    address: u64,
    class: u32,
    connected: BOOL,
    remembered: BOOL,
    authenticated: BOOL,
    last_seen: SYSTEMTIME,
    last_used: SYSTEMTIME,
    name: [u16; 248],
}

lazy_dll! {
    "bluetoothapis.dll";
    fn BluetoothFindFirstDevice(p: *const SearchParams, info: *mut DeviceInfo) -> HANDLE = 0;
    fn BluetoothFindNextDevice(h: HANDLE, info: *mut DeviceInfo) -> BOOL = 0;
    fn BluetoothFindDeviceClose(h: HANDLE) -> BOOL = 0;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub name: String,
    pub connected: bool,
    /// Major device class (0x04 audio, 0x05 peripheral, 0x02 phone...).
    pub major: u32,
}

/// Remembered (paired) devices, connected ones first.
pub fn paired() -> Vec<Device> {
    let p = SearchParams { size: std::mem::size_of::<SearchParams>() as u32, authenticated: 1, remembered: 1, unknown: 0, connected: 1, inquiry: 0, timeout: 0, radio: 0 };
    let mut d: DeviceInfo = zeroed();
    d.size = std::mem::size_of::<DeviceInfo>() as u32;
    let h = unsafe { BluetoothFindFirstDevice(&p, &mut d) };
    if h == 0 {
        return vec![];
    }
    let mut v = vec![];
    loop {
        if d.remembered != 0 || d.authenticated != 0 {
            let n = d.name.iter().position(|&c| c == 0).unwrap_or(248);
            v.push(Device { name: String::from_utf16_lossy(&d.name[..n]), connected: d.connected != 0, major: (d.class >> 8) & 0x1F });
        }
        d = zeroed();
        d.size = std::mem::size_of::<DeviceInfo>() as u32;
        if unsafe { BluetoothFindNextDevice(h, &mut d) } == 0 {
            break;
        }
    }
    unsafe { BluetoothFindDeviceClose(h) };
    sort_devices(v)
}

/// Connected first, then by name; nameless and duplicate entries dropped.
pub fn sort_devices(mut v: Vec<Device>) -> Vec<Device> {
    v.retain(|d| !d.name.trim().is_empty());
    v.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v.dedup_by(|a, b| a.name == b.name && a.connected == b.connected);
    v
}

/// Glyph for a device class.
pub fn glyph(major: u32) -> char {
    match major {
        0x02 => '\u{E8EA}', // phone
        0x04 => '\u{E7F6}', // headphones / speakers
        0x05 => '\u{E765}', // keyboard / mouse (peripheral)
        0x01 => '\u{E7F8}', // computer
        _ => '\u{E702}',
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn struct_sizes_match_the_sdk() {
        assert_eq!(std::mem::size_of::<SearchParams>(), 40);
        assert_eq!(std::mem::size_of::<DeviceInfo>(), 560);
    }

    #[test]
    fn devices_sorted() {
        let d = |n: &str, c: bool| Device { name: n.into(), connected: c, major: 4 };
        let v = sort_devices(vec![d("zeta", false), d("Alpha", false), d("Buds", true), d(" ", false), d("Alpha", false)]);
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["Buds", "Alpha", "zeta"]);
    }
}
