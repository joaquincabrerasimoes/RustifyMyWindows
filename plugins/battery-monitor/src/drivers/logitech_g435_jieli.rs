// Logitech G435 on its Jieli LIGHTSPEED receiver (4C4A:4155), from PR #632.
// The receiver has no readable battery level. Windows' paired Bluetooth Hands-Free
// reading calibrates an estimate that falls with receiver use. Nothing is sent to
// the receiver or headset. State is kept in HKCU\Software\WirelessBattery\G435.
use crate::devices::PollContext;
use crate::devprops::{
    all_present_devices, DEVPKEY_BLUETOOTH_BATTERY, DEVPKEY_DEVICE_FRIENDLY_NAME,
    DEVPKEY_DEVICE_IS_CONNECTED,
};
use crate::model::{DeviceKind, DeviceStatus};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::time::{SystemTime, UNIX_EPOCH};

const VID: u16 = 0x4C4A;
const PID: u16 = 0x4155;
const MAX_STEP_SEC: u64 = 300;
const MIN_LEARN_SEC: u64 = 30 * 60;
const MIN_RATE_MILLI: i32 = 1000;
const MAX_RATE_MILLI: i32 = 50000;
const HKEY_CURRENT_USER: isize = 0x8000_0001_u32 as isize;
const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
const REG_DWORD: u32 = 4;
const DEVPROP_TYPE_BYTE: u32 = 0x0000_0003;
const DEVPROP_TYPE_BOOLEAN: u32 = 0x0000_0011;
const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;
const REG_KEY: &str = "Software\\WirelessBattery\\G435";

#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct PropertyKey {
    fmtid: Guid,
    pid: u32,
}

#[repr(C)]
struct PropVariant {
    vt: u16,
    reserved: [u16; 3],
    value: [usize; 2],
}

const CLSID_MM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xBCDE0395,
    data2: 0xE52F,
    data3: 0x467C,
    data4: [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
};
const IID_IMM_DEVICE_ENUMERATOR: Guid = Guid {
    data1: 0xA95664D2,
    data2: 0x9614,
    data3: 0x4F35,
    data4: [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
};
const IID_AUDIO_METER: Guid = Guid {
    data1: 0xC02216F6,
    data2: 0x8C67,
    data3: 0x4B5B,
    data4: [0x9D, 0x00, 0xD0, 0x08, 0xE7, 0x3E, 0x00, 0x64],
};
const IID_AUDIO_SESSION_MANAGER2: Guid = Guid {
    data1: 0x77AA99A0,
    data2: 0x1BD6,
    data3: 0x484F,
    data4: [0x8B, 0xC7, 0x2C, 0x65, 0x4C, 0x9A, 0x9B, 0x6F],
};
const FRIENDLY_NAME: PropertyKey = PropertyKey {
    fmtid: Guid {
        data1: 0xA45C254E,
        data2: 0xDF1C,
        data3: 0x4EFD,
        data4: [0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0],
    },
    pid: 14,
};

#[link(name = "advapi32", kind = "raw-dylib")]
unsafe extern "system" {
    fn RegGetValueW(
        hkey: isize,
        sub_key: *const u16,
        value: *const u16,
        flags: u32,
        value_type: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn RegSetKeyValueW(
        hkey: isize,
        sub_key: *const u16,
        value: *const u16,
        value_type: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
}

#[link(name = "ole32", kind = "raw-dylib")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, model: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        class: *const Guid,
        outer: *mut c_void,
        context: u32,
        iid: *const Guid,
        result: *mut *mut c_void,
    ) -> i32;
    fn PropVariantClear(value: *mut PropVariant) -> i32;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_dword(name: &str) -> Option<u32> {
    let mut value = 0u32;
    let mut size = 4u32;
    let key = wide(REG_KEY);
    let name = wide(name);
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut size,
        )
    };
    (result == 0 && size == 4).then_some(value)
}

fn write_dword(name: &str, value: u32) {
    let key = wide(REG_KEY);
    let name = wide(name);
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_DWORD,
            (&value as *const u32).cast(),
            4,
        );
    }
}

#[derive(Default)]
struct State {
    last_real: Option<u8>,
    usage_sec: u64,
    last_tick: u64,
    rate_milli: i32,
}

fn load() -> State {
    State {
        last_real: read_dword("LastReal")
            .filter(|&v| v <= 100)
            .map(|v| v as u8),
        usage_sec: read_dword("UsageSec").unwrap_or(0) as u64,
        last_tick: 0,
        rate_milli: read_dword("RateMilli")
            .filter(|&v| (MIN_RATE_MILLI as u32..=MAX_RATE_MILLI as u32).contains(&v))
            .unwrap_or(0) as i32,
    }
}

fn save(st: &State) {
    write_dword("LastReal", st.last_real.map_or(u32::MAX, u32::from));
    write_dword("UsageSec", st.usage_sec.min(u32::MAX as u64) as u32);
    write_dword("RateMilli", st.rate_milli as u32);
}

fn record_reading(st: &mut State, pct: u8) -> bool {
    if st.last_real == Some(pct) {
        return false;
    }
    if let Some(last) = st.last_real {
        if pct < last && st.usage_sec >= MIN_LEARN_SEC {
            let rate =
                (f64::from(last - pct) * 1000.0 * 3600.0 / st.usage_sec as f64) as i32;
            let rate = rate.clamp(MIN_RATE_MILLI, MAX_RATE_MILLI);
            st.rate_milli = if st.rate_milli == 0 {
                rate
            } else {
                (st.rate_milli * 7 + rate * 3) / 10
            };
        }
    }
    st.last_real = Some(pct);
    st.usage_sec = 0;
    true
}

fn accumulate(st: &mut State, in_use: bool, now_sec: u64) -> bool {
    let mut changed = false;
    if in_use && st.last_tick != 0 && now_sec > st.last_tick {
        st.usage_sec += (now_sec - st.last_tick).min(MAX_STEP_SEC);
        changed = true;
    }
    if st.last_tick != now_sec {
        st.last_tick = now_sec;
        changed = true;
    }
    changed
}

fn estimate(st: &State) -> Option<u8> {
    let last = i32::from(st.last_real?);
    if st.rate_milli == 0 {
        return Some(last as u8);
    }
    let drop = (st.usage_sec as f64 / 3600.0 * f64::from(st.rate_milli) / 1000.0) as i32;
    Some((last - drop).clamp(1, 100) as u8)
}

fn is_g435_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    for (pos, _) in lower.match_indices("g435") {
        let left = lower[..pos]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let right = lower[pos + 4..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if left && right {
            return true;
        }
    }
    false
}

#[derive(Default)]
struct Bluetooth {
    connected: bool,
    percent: Option<u8>,
}

#[derive(Default)]
struct Container {
    g435: bool,
    connected: bool,
    hfp: Option<u8>,
    other: Option<u8>,
}

fn query_bluetooth() -> Bluetooth {
    let mut containers: BTreeMap<String, Container> = BTreeMap::new();
    for dev in all_present_devices() {
        let inst = dev.instance_id.to_lowercase();
        if !inst.starts_with("bthenum\\") {
            continue;
        }
        let Some(cid) = dev.container_id.as_ref() else {
            continue;
        };
        let c = containers.entry(cid.clone()).or_default();

        if let Some((kind, bytes)) = dev.property(&DEVPKEY_DEVICE_FRIENDLY_NAME) {
            if kind == DEVPROP_TYPE_STRING {
                let units: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .take_while(|&unit| unit != 0)
                    .collect();
                if is_g435_name(&String::from_utf16_lossy(&units)) {
                    c.g435 = true;
                }
            }
        }
        if inst.starts_with("bthenum\\dev_") {
            if let Some((kind, bytes)) = dev.property(&DEVPKEY_DEVICE_IS_CONNECTED) {
                if kind == DEVPROP_TYPE_BOOLEAN {
                    if let Some(&connected) = bytes.first() {
                        c.connected = connected != 0;
                    }
                }
            }
        }
        if let Some((kind, bytes)) = dev.property(&DEVPKEY_BLUETOOTH_BATTERY) {
            if kind == DEVPROP_TYPE_BYTE {
                if let Some(&pct) = bytes.first() {
                    if pct <= 100 {
                        // The Hands-Free Audio Gateway node carries the headset's own report.
                        if inst.contains("{0000111e-0000-1000-8000-00805f9b34fb}") {
                            c.hfp = Some(pct);
                        } else if c.other.is_none() {
                            c.other = Some(pct);
                        }
                    }
                }
            }
        }
    }

    let mut out = Bluetooth::default();
    for c in containers.values() {
        if !c.g435 {
            continue;
        }
        let b = Bluetooth {
            connected: c.connected,
            percent: c.hfp.or(c.other),
        };
        if b.connected || out.percent.is_none() {
            out = b;
        }
        if out.connected {
            break;
        }
    }
    out
}

struct ComPtr(*mut c_void);

impl ComPtr {
    fn new(raw: *mut c_void) -> Option<Self> {
        (!raw.is_null()).then_some(Self(raw))
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        unsafe {
            let release: unsafe extern "system" fn(*mut c_void) -> u32 =
                std::mem::transmute(com_slot(self.0, 2));
            release(self.0);
        }
    }
}

unsafe fn com_slot(object: *mut c_void, index: usize) -> *const c_void {
    unsafe {
        let table = *(object as *const *const *const c_void);
        *table.add(index)
    }
}

unsafe fn endpoint_name(dev: &ComPtr) -> String {
    unsafe {
        let open: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32 =
            std::mem::transmute(com_slot(dev.0, 4));
        let mut raw = std::ptr::null_mut();
        if open(dev.0, 0, &mut raw) < 0 {
            return String::new();
        }
        let Some(props) = ComPtr::new(raw) else {
            return String::new();
        };
        let get: unsafe extern "system" fn(
            *mut c_void,
            *const PropertyKey,
            *mut PropVariant,
        ) -> i32 = std::mem::transmute(com_slot(props.0, 5));
        let mut value = PropVariant {
            vt: 0,
            reserved: [0; 3],
            value: [0; 2],
        };
        let mut name = String::new();
        if get(props.0, &FRIENDLY_NAME, &mut value) >= 0
            && value.vt == 31
            && value.value[0] != 0
        {
            let ptr = value.value[0] as *const u16;
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            name = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        }
        PropVariantClear(&mut value);
        name
    }
}

unsafe fn activate(dev: &ComPtr, iid: &Guid) -> Option<ComPtr> {
    unsafe {
        let call: unsafe extern "system" fn(
            *mut c_void,
            *const Guid,
            u32,
            *mut c_void,
            *mut *mut c_void,
        ) -> i32 = std::mem::transmute(com_slot(dev.0, 3));
        let mut raw = std::ptr::null_mut();
        if call(dev.0, iid, 1, std::ptr::null_mut(), &mut raw) < 0 {
            return None;
        }
        ComPtr::new(raw)
    }
}

unsafe fn endpoint_in_use(dev: &ComPtr) -> bool {
    unsafe {
        if let Some(meter) = activate(dev, &IID_AUDIO_METER) {
            let get_peak: unsafe extern "system" fn(*mut c_void, *mut f32) -> i32 =
                std::mem::transmute(com_slot(meter.0, 3));
            let mut peak = 0.0f32;
            if get_peak(meter.0, &mut peak) >= 0 && peak > 0.0001 {
                return true;
            }
        }
        let Some(manager) = activate(dev, &IID_AUDIO_SESSION_MANAGER2) else {
            return false;
        };
        let get_enumerator: unsafe extern "system" fn(
            *mut c_void,
            *mut *mut c_void,
        ) -> i32 = std::mem::transmute(com_slot(manager.0, 5));
        let mut raw = std::ptr::null_mut();
        if get_enumerator(manager.0, &mut raw) < 0 {
            return false;
        }
        let Some(sessions) = ComPtr::new(raw) else {
            return false;
        };
        let get_count: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
            std::mem::transmute(com_slot(sessions.0, 3));
        let get_session: unsafe extern "system" fn(
            *mut c_void,
            i32,
            *mut *mut c_void,
        ) -> i32 = std::mem::transmute(com_slot(sessions.0, 4));
        let mut count = 0i32;
        if get_count(sessions.0, &mut count) < 0 {
            return false;
        }
        for index in 0..count {
            let mut raw = std::ptr::null_mut();
            if get_session(sessions.0, index, &mut raw) < 0 {
                continue;
            }
            let Some(session) = ComPtr::new(raw) else {
                continue;
            };
            let get_state: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                std::mem::transmute(com_slot(session.0, 3));
            let mut state = 0i32;
            if get_state(session.0, &mut state) >= 0 && state == 1 {
                return true;
            }
        }
        false
    }
}

fn usb_audio_in_use() -> bool {
    unsafe {
        let init = CoInitializeEx(std::ptr::null_mut(), 0);
        let mut raw = std::ptr::null_mut();
        let created = CoCreateInstance(
            &CLSID_MM_DEVICE_ENUMERATOR,
            std::ptr::null_mut(),
            1,
            &IID_IMM_DEVICE_ENUMERATOR,
            &mut raw,
        );
        let mut in_use = false;
        if created >= 0 {
            if let Some(enumerator) = ComPtr::new(raw) {
                let enum_endpoints: unsafe extern "system" fn(
                    *mut c_void,
                    i32,
                    u32,
                    *mut *mut c_void,
                ) -> i32 = std::mem::transmute(com_slot(enumerator.0, 3));
                let mut raw_list = std::ptr::null_mut();
                if enum_endpoints(enumerator.0, 2, 1, &mut raw_list) >= 0 {
                    if let Some(list) = ComPtr::new(raw_list) {
                        let get_count: unsafe extern "system" fn(
                            *mut c_void,
                            *mut u32,
                        ) -> i32 = std::mem::transmute(com_slot(list.0, 3));
                        let item: unsafe extern "system" fn(
                            *mut c_void,
                            u32,
                            *mut *mut c_void,
                        ) -> i32 = std::mem::transmute(com_slot(list.0, 4));
                        let mut count = 0u32;
                        if get_count(list.0, &mut count) >= 0 {
                            for index in 0..count {
                                let mut raw_dev = std::ptr::null_mut();
                                if item(list.0, index, &mut raw_dev) < 0 {
                                    continue;
                                }
                                let Some(dev) = ComPtr::new(raw_dev) else {
                                    continue;
                                };
                                let name = endpoint_name(&dev);
                                let lower = name.to_lowercase();
                                let bluetooth = lower.contains("hands-free")
                                    || lower.contains("bluetooth");
                                if is_g435_name(&name) && !bluetooth && endpoint_in_use(&dev) {
                                    in_use = true;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        }
        if init >= 0 {
            CoUninitialize();
        }
        in_use
    }
}

pub fn poll_logitech_g435_jieli(ctx: &mut PollContext) {
    if ctx.is_claimed(VID, PID) {
        return;
    }
    if !ctx.colls.iter().any(|c| c.vid == VID && c.pid == PID) {
        return;
    }
    ctx.claim(VID, PID);

    let mut st = load();
    let bt = query_bluetooth();
    let mut dirty = false;
    if let Some(percent) = bt.percent {
        dirty |= record_reading(&mut st, percent);
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let in_use = !bt.connected && usb_audio_in_use();
    dirty |= accumulate(&mut st, in_use, now);
    if dirty {
        save(&st);
    }
    if bt.connected || !in_use {
        return;
    }

    let mut status = DeviceStatus::new(
        "g435:jieli",
        "Logitech G435",
        "LIGHTSPEED",
        DeviceKind::Headset,
    );
    status.vid = 0x046D;
    if let Some(percent) = estimate(&st) {
        // This is an estimate, kept out of history and low-battery alerts.
        status.level_text = tf!("~{0}%", percent);
        status.detail = if st.rate_milli != 0 {
            tf!(
                "Estimated from use since the last Bluetooth reading ({0}%)",
                st.last_real.unwrap_or(0)
            )
        } else {
            tr!("Last Bluetooth reading").to_string()
        };
    } else {
        status.note = tr!("Connect the headset over Bluetooth once to calibrate the estimate").to_string();
    }
    ctx.out.push(status);
}
